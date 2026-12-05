// Quick-pass measures on the graphics card. One 16 × 16 workgroup per tile
// (the same ~200-pixel tiles as `quality::measure_frame`, with the same
// edges); each invocation walks its share of the tile. Sums per tile: the
// 4-neighbour Laplacian (count, sum, sum of squares) and the Sobel structure
// tensor (gx², gy², gx·gy). A 256-bin luminance histogram is built alongside.

struct Params {
    width: u32,
    height: u32,
    columns: u32,
    rows: u32,
}

// Packed RGB bytes, three per pixel, four to a word.
@group(0) @binding(0) var<storage, read> rgb: array<u32>;
@group(0) @binding(1) var<storage, read_write> partials: array<f32>;
@group(0) @binding(2) var<storage, read_write> histogram: array<atomic<u32>, 256>;
@group(0) @binding(3) var<uniform> params: Params;

var<workgroup> sums: array<array<f32, 6>, 256>;
var<workgroup> local_histogram: array<atomic<u32>, 256>;

fn channel(index: u32) -> f32 {
    let word = rgb[index >> 2u];
    return f32((word >> ((index & 3u) * 8u)) & 0xffu);
}

// Same weights as `quality::luminance` (used for sharpness).
fn luma(x: i32, y: i32) -> f32 {
    let base = (u32(y) * params.width + u32(x)) * 3u;
    return 0.299 * channel(base) + 0.587 * channel(base + 1u) + 0.114 * channel(base + 2u);
}

// Rec. 709 weights, as `profile` uses for tone.
fn luma709(x: i32, y: i32) -> f32 {
    let base = (u32(y) * params.width + u32(x)) * 3u;
    return 0.2126 * channel(base) + 0.7152 * channel(base + 1u) + 0.0722 * channel(base + 2u);
}

// First pixel of tile `index` along an axis of `size` pixels cut into
// `count` tiles: the CPU puts pixel p in tile floor(p * count / size).
fn tile_start(index: u32, size: u32, count: u32) -> u32 {
    return (index * size + count - 1u) / count;
}

@compute @workgroup_size(16, 16)
fn main(
    @builtin(local_invocation_id) lid: vec3<u32>,
    @builtin(local_invocation_index) local: u32,
    @builtin(workgroup_id) group: vec3<u32>,
) {
    atomicStore(&local_histogram[local], 0u);
    workgroupBarrier();

    let x0 = tile_start(group.x, params.width, params.columns);
    let x1 = tile_start(group.x + 1u, params.width, params.columns);
    let y0 = tile_start(group.y, params.height, params.rows);
    let y1 = tile_start(group.y + 1u, params.height, params.rows);
    let w = i32(params.width);
    let h = i32(params.height);
    var values = array<f32, 6>(0.0, 0.0, 0.0, 0.0, 0.0, 0.0);
    for (var py = y0 + lid.y; py < y1; py = py + 16u) {
        for (var px = x0 + lid.x; px < x1; px = px + 16u) {
            let x = i32(px);
            let y = i32(py);
            let level = u32(clamp(round(luma709(x, y)), 0.0, 255.0));
            atomicAdd(&local_histogram[level], 1u);
            if (x >= 1 && y >= 1 && x < w - 1 && y < h - 1) {
                let n = luma(x, y - 1);
                let s = luma(x, y + 1);
                let we = luma(x - 1, y);
                let e = luma(x + 1, y);
                let c = luma(x, y);
                let laplacian = n + s + we + e - 4.0 * c;
                // `profile` takes gradients on Rec. 709 luminance.
                let gx = (luma709(x + 1, y - 1) + 2.0 * luma709(x + 1, y) + luma709(x + 1, y + 1))
                    - (luma709(x - 1, y - 1) + 2.0 * luma709(x - 1, y) + luma709(x - 1, y + 1));
                let gy = (luma709(x - 1, y + 1) + 2.0 * luma709(x, y + 1) + luma709(x + 1, y + 1))
                    - (luma709(x - 1, y - 1) + 2.0 * luma709(x, y - 1) + luma709(x + 1, y - 1));
                values[0] = values[0] + 1.0;
                values[1] = values[1] + laplacian;
                values[2] = values[2] + laplacian * laplacian;
                values[3] = values[3] + gx * gx;
                values[4] = values[4] + gy * gy;
                values[5] = values[5] + gx * gy;
            }
        }
    }
    sums[local] = values;
    workgroupBarrier();

    for (var stride = 128u; stride > 0u; stride = stride >> 1u) {
        if (local < stride) {
            for (var k = 0u; k < 6u; k = k + 1u) {
                sums[local][k] = sums[local][k] + sums[local + stride][k];
            }
        }
        workgroupBarrier();
    }
    if (local == 0u) {
        let index = (group.y * params.columns + group.x) * 6u;
        for (var k = 0u; k < 6u; k = k + 1u) {
            partials[index + k] = sums[0][k];
        }
    }
    let count = atomicLoad(&local_histogram[local]);
    if (count > 0u) {
        atomicAdd(&histogram[local], count);
    }
}