//! The quick-pass measures on the graphics card (the `gpu` feature,
//! experimental). `gpu.wgsl` does the per-pixel work — Laplacian, Sobel
//! structure tensor, luminance histogram — and sums it per tile, with the
//! CPU's tile edges, so the figures match the CPU's.

use anyhow::{anyhow, Context, Result};
use image::RgbImage;
use wgpu::util::DeviceExt;

const TILE: u32 = 200;

/// What the card measures for one image.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GpuMeasures {
    /// Laplacian variance of the whole frame and of the sharpest tile
    /// (as `quality::Frame`).
    pub whole: f64,
    pub peak: f64,
    /// Best tile's gradient energy in its weakest direction (as `profile::Profile::crisp`).
    pub crisp: f64,
    /// Coherence of the sharpest tile's gradients (as `profile::Profile::peak_streak`).
    pub peak_streak: f64,
    /// Share of pixels at 5 or below and 250 or above (Rec. 709 luminance).
    pub shadow_clip: f64,
    pub highlight_clip: f64,
    pub histogram: [u32; 256],
}

pub struct GpuMeasurer {
    device: wgpu::Device,
    queue: wgpu::Queue,
    pipeline: wgpu::ComputePipeline,
    layout: wgpu::BindGroupLayout,
    /// The adapter's name and backend, for reports.
    pub adapter: String,
}

impl GpuMeasurer {
    /// Opens the most capable graphics card. Fails when there is none.
    pub fn new() -> Result<Self> {
        let instance = wgpu::Instance::default();
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            ..Default::default()
        }))
        .map_err(|error| anyhow!("no graphics adapter: {error}"))?;
        let info = adapter.get_info();
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("framescout measures"),
            ..Default::default()
        }))
        .map_err(|error| anyhow!("graphics device: {error}"))?;
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("measures"),
            source: wgpu::ShaderSource::Wgsl(include_str!("gpu.wgsl").into()),
        });
        let storage = |binding, read_only| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::COMPUTE,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Storage { read_only },
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("measures"),
            entries: &[
                storage(0, true),
                storage(1, false),
                storage(2, false),
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("measures"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("measures"),
            layout: Some(&pipeline_layout),
            module: &module,
            entry_point: Some("main"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            cache: None,
        });
        Ok(Self {
            device,
            queue,
            pipeline,
            layout,
            adapter: format!("{} ({:?})", info.name, info.backend),
        })
    }

    /// Measures a batch of images in one submission.
    pub fn measure(&self, images: &[&RgbImage]) -> Result<Vec<GpuMeasures>> {
        struct Job {
            groups: (u32, u32),
            partials: wgpu::Buffer,
            histogram: wgpu::Buffer,
            read_partials: wgpu::Buffer,
            read_histogram: wgpu::Buffer,
            bind: wgpu::BindGroup,
        }
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor { label: None });
        let mut jobs = Vec::with_capacity(images.len());
        for image in images {
            let (width, height) = image.dimensions();
            let groups = tile_grid(width, height);
            let mut bytes = image.as_raw().clone();
            bytes.resize(bytes.len().div_ceil(4) * 4, 0);
            let rgb = self
                .device
                .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some("rgb"),
                    contents: &bytes,
                    usage: wgpu::BufferUsages::STORAGE,
                });
            let params: [u32; 4] = [width, height, groups.0, groups.1];
            let uniform = self
                .device
                .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some("params"),
                    contents: bytemuck::cast_slice(&params),
                    usage: wgpu::BufferUsages::UNIFORM,
                });
            let partial_size = u64::from(groups.0 * groups.1 * 6 * 4);
            let buffer = |label, size, usage| {
                self.device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some(label),
                    size,
                    usage,
                    mapped_at_creation: false,
                })
            };
            let partials = buffer(
                "partials",
                partial_size,
                wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
            );
            let histogram = buffer(
                "histogram",
                256 * 4,
                wgpu::BufferUsages::STORAGE
                    | wgpu::BufferUsages::COPY_SRC
                    | wgpu::BufferUsages::COPY_DST,
            );
            let read_partials = buffer(
                "read partials",
                partial_size,
                wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            );
            let read_histogram = buffer(
                "read histogram",
                256 * 4,
                wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            );
            let bind = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: None,
                layout: &self.layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: rgb.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: partials.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: histogram.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 3,
                        resource: uniform.as_entire_binding(),
                    },
                ],
            });
            encoder.clear_buffer(&histogram, 0, None);
            jobs.push(Job {
                groups,
                partials,
                histogram,
                read_partials,
                read_histogram,
                bind,
            });
        }
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor::default());
            pass.set_pipeline(&self.pipeline);
            for job in &jobs {
                pass.set_bind_group(0, &job.bind, &[]);
                pass.dispatch_workgroups(job.groups.0, job.groups.1, 1);
            }
        }
        for job in &jobs {
            encoder.copy_buffer_to_buffer(&job.partials, 0, &job.read_partials, 0, None);
            encoder.copy_buffer_to_buffer(&job.histogram, 0, &job.read_histogram, 0, None);
        }
        self.queue.submit([encoder.finish()]);
        for job in &jobs {
            job.read_partials.map_async(wgpu::MapMode::Read, .., |_| {});
            job.read_histogram
                .map_async(wgpu::MapMode::Read, .., |_| {});
        }
        self.device
            .poll(wgpu::PollType::wait_indefinitely())
            .map_err(|error| anyhow!("graphics device: {error}"))?;

        jobs.iter()
            .map(|job| {
                let partials: Vec<f32> = bytemuck::cast_slice(
                    &job.read_partials
                        .get_mapped_range(..)
                        .context("read partials")?,
                )
                .to_vec();
                let mut histogram = [0u32; 256];
                histogram.copy_from_slice(bytemuck::cast_slice(
                    &job.read_histogram
                        .get_mapped_range(..)
                        .context("read histogram")?,
                ));
                Ok(reduce(&partials, histogram))
            })
            .collect()
    }
}

/// Tiles across and down, as `quality::measure_frame` cuts them.
fn tile_grid(width: u32, height: u32) -> (u32, u32) {
    (
        (width as f32 / TILE as f32).round().max(1.0) as u32,
        (height as f32 / TILE as f32).round().max(1.0) as u32,
    )
}

/// Works out the measures from the per-tile sums.
fn reduce(partials: &[f32], histogram: [u32; 256]) -> GpuMeasures {
    let tiles: Vec<[f64; 6]> = partials
        .as_chunks::<6>()
        .0
        .iter()
        .map(|chunk| chunk.map(f64::from))
        .collect();
    let mut total = [0.0f64; 6];
    for tile in &tiles {
        for k in 0..6 {
            total[k] += tile[k];
        }
    }
    let variance = |sums: &[f64; 6]| {
        let n = sums[0].max(1.0);
        let mean = sums[1] / n;
        (sums[2] / n - mean * mean).max(0.0)
    };
    let tensor = |sums: &[f64; 6]| {
        let (xx, yy, xy) = (sums[3], sums[4], sums[5]);
        let difference = xx - yy;
        let spread = (difference * difference + 4.0 * xy * xy).sqrt();
        let trace = xx + yy;
        let coherence = if trace > f64::EPSILON {
            spread / trace
        } else {
            0.0
        };
        let weakest = ((trace - spread) / 2.0).max(0.0) / sums[0].max(1.0);
        (coherence, weakest)
    };
    let (peak_tile, peak) = tiles
        .iter()
        .enumerate()
        .map(|(index, sums)| (index, variance(sums)))
        .max_by(|a, b| a.1.total_cmp(&b.1))
        .unwrap_or((0, 0.0));
    let crisp = tiles.iter().map(|sums| tensor(sums).1).fold(0.0, f64::max);
    let pixels = f64::from(histogram.iter().sum::<u32>().max(1));
    GpuMeasures {
        whole: variance(&total),
        peak,
        crisp,
        peak_streak: tensor(&tiles[peak_tile]).0,
        shadow_clip: f64::from(histogram[..=5].iter().sum::<u32>()) / pixels,
        highlight_clip: f64::from(histogram[250..].iter().sum::<u32>()) / pixels,
        histogram,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::analyze::{profile::profile, quality::measure_frame};

    /// Needs a graphics card; skipped (with a note) where there is none.
    #[test]
    fn the_card_agrees_with_the_cpu() {
        let measurer = match GpuMeasurer::new() {
            Ok(measurer) => measurer,
            Err(error) => {
                eprintln!("no graphics card, skipped: {error:#}");
                return;
            }
        };
        let image = RgbImage::from_fn(800, 533, |x, y| {
            let v = if (x / 7 + y / 5) % 2 == 0 { 40 } else { 200 };
            let sharp = (300..500).contains(&x) && (200..400).contains(&y);
            let v = if sharp {
                v
            } else {
                (x * 3 % 256) as u8 / 2 + 60
            };
            image::Rgb([v, (v / 2).saturating_add(30), 255 - v])
        });
        let gpu = measurer.measure(&[&image]).unwrap()[0];
        let frame = measure_frame(&image).unwrap();
        let profile = profile(&image).unwrap();
        let close = |a: f64, b: f64| (a - b).abs() <= b.abs() * 0.02 + 1e-6;
        assert!(
            close(gpu.whole, frame.whole),
            "{} vs {}",
            gpu.whole,
            frame.whole
        );
        assert!(
            close(gpu.peak, frame.peak),
            "{} vs {}",
            gpu.peak,
            frame.peak
        );
        assert!(
            close(gpu.crisp, profile.crisp),
            "{} vs {}",
            gpu.crisp,
            profile.crisp
        );
        assert_eq!(gpu.histogram.iter().sum::<u32>(), 800 * 533);
        assert!(close(gpu.highlight_clip, profile.highlight_clip));
    }
}
