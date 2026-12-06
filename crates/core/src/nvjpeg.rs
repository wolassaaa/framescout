//! JPEG decoding on an NVIDIA card's hardware JPEG engine (nvJPEG), then
//! shrunk on the card so only a small image comes back. Leaves the CPU
//! nearly idle: on an RTX 5080 a 45-megapixel camera JPEG takes 32 ms of the
//! engine and under 2 ms of CPU, where the CPU decoders need 190 to 250 ms of
//! one core.
//!
//! Nothing is linked at build time. `cudart64_12.dll` and `nvjpeg64_12.dll`
//! are loaded at run time from the folder in `FRAMESCOUT_NVJPEG_DIR`, the
//! program's folder or its `nvjpeg` subfolder; the CUDA driver
//! (`nvcuda.dll`) comes with the graphics driver. Without them, without an
//! NVIDIA card with a JPEG engine, or for a file the engine cannot take
//! (progressive, grey, 4:1:1), `decode_scaled` returns `None` and the caller
//! decodes on the CPU as before.
//!
//! The engine is one per card, so decodes take turns behind a lock. Only
//! threads that asked for it (`set_gpu_decoding`) use the card: the
//! background jobs, not a preview the loupe is waiting for.
//!
//! The consumer cards' engine ignores nvJPEG's scale factor (it is a
//! data-centre feature), so the full-size image is halved one or more times
//! with a box filter in a small kernel (`SHRINK_PTX`), as far as the CPU
//! decoders' DCT scaling would go.

use std::cell::Cell;
use std::ffi::{c_char, c_void};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

use image::RgbImage;
use libloading::Library;

thread_local! {
    static WANTED: Cell<bool> = const { Cell::new(false) };
}

/// Lets JPEGs decoded on this thread use the graphics card, when there is
/// one. For worker threads of background jobs; off by default.
pub fn set_gpu_decoding(on: bool) {
    WANTED.with(|wanted| wanted.set(on));
}

/// Whether this thread asked to decode on the graphics card.
pub fn gpu_decoding_wanted() -> bool {
    WANTED.with(Cell::get)
}

/// What the card offers, when nvJPEG loaded: `None` when it did not.
pub fn describe() -> Option<String> {
    decoder().map(|gpu| {
        gpu.lock()
            .unwrap_or_else(|p| p.into_inner())
            .description
            .clone()
    })
}

/// Decodes `bytes` (a JPEG) on the card and shrinks it by the largest power
/// of two (up to 8) that keeps the long edge at least `long_edge`, without
/// orientation applied. `None` when the card cannot or the thread did not
/// ask for it (`set_gpu_decoding`).
pub fn decode_scaled(bytes: &[u8], long_edge: u32) -> Option<RgbImage> {
    if !gpu_decoding_wanted() {
        return None;
    }
    let gpu = decoder()?;
    let mut gpu = gpu.lock().unwrap_or_else(|p| p.into_inner());
    if gpu.broken {
        return None;
    }
    match gpu.decode(bytes, long_edge) {
        Ok(image) => image,
        Err(Failure::File) => None,
        Err(Failure::Card(what)) => {
            // The CUDA context may be gone; the CPU takes over for good.
            eprintln!("graphics card JPEG decoding switched off: {what}");
            gpu.broken = true;
            None
        }
    }
}

fn decoder() -> Option<&'static Mutex<Gpu>> {
    static GPU: OnceLock<Option<Mutex<Gpu>>> = OnceLock::new();
    GPU.get_or_init(|| Gpu::open().map(Mutex::new)).as_ref()
}

fn library_folders() -> Vec<PathBuf> {
    let mut folders = Vec::new();
    if let Some(folder) = std::env::var_os("FRAMESCOUT_NVJPEG_DIR") {
        folders.push(PathBuf::from(folder));
    }
    if let Some(folder) = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(Path::to_path_buf))
    {
        folders.push(folder.join("nvjpeg"));
        folders.push(folder);
    }
    folders
}

const CUDA_MEMCPY_DEVICE_TO_HOST: i32 = 2;
const CUDA_DEVICE_SCHEDULE_BLOCKING_SYNC: u32 = 4;
const NVJPEG_BACKEND_HARDWARE: i32 = 3;
const NVJPEG_OUTPUT_RGBI: i32 = 5;
const NVJPEG_STATUS_SUCCESS: i32 = 0;
/// Chroma subsampling the engine takes: 4:4:4, 4:2:2, 4:2:0, 4:4:0.
const NVJPEG_CSS_SUPPORTED: [i32; 4] = [0, 1, 2, 3];
/// Never shrink by more, as the CPU decoders (1/8 at most).
const MOST_SHRINK: u32 = 8;

#[repr(C)]
struct NvImage {
    channel: [*mut u8; 4],
    pitch: [usize; 4],
}

type Handle = *mut c_void;

/// Box-filter shrink by a whole number `k`, RGB interleaved: each output
/// pixel is the rounded mean of its k-by-k block (cut at the edges).
/// Hand-written PTX, compiled for the card by the driver when loaded.
const SHRINK_PTX: &str = r#"
.version 7.0
.target sm_52
.address_size 64

.visible .entry shrink(
    .param .u64 p_src, .param .u64 p_dst,
    .param .u32 p_spitch, .param .u32 p_dpitch,
    .param .u32 p_sw, .param .u32 p_sh,
    .param .u32 p_dw, .param .u32 p_dh, .param .u32 p_k)
{
    .reg .pred %p<4>;
    .reg .b32 %r<32>;
    .reg .b64 %rd<8>;

    ld.param.u64 %rd1, [p_src];
    ld.param.u64 %rd2, [p_dst];
    ld.param.u32 %r1, [p_spitch];
    ld.param.u32 %r2, [p_dpitch];
    ld.param.u32 %r3, [p_sw];
    ld.param.u32 %r4, [p_sh];
    ld.param.u32 %r5, [p_dw];
    ld.param.u32 %r6, [p_dh];
    ld.param.u32 %r7, [p_k];
    cvta.to.global.u64 %rd1, %rd1;
    cvta.to.global.u64 %rd2, %rd2;

    mov.u32 %r8, %ctaid.x;
    mov.u32 %r9, %ntid.x;
    mov.u32 %r10, %tid.x;
    mad.lo.u32 %r11, %r8, %r9, %r10;
    mov.u32 %r8, %ctaid.y;
    mov.u32 %r9, %ntid.y;
    mov.u32 %r10, %tid.y;
    mad.lo.u32 %r12, %r8, %r9, %r10;
    setp.ge.u32 %p1, %r11, %r5;
    setp.ge.u32 %p2, %r12, %r6;
    or.pred %p3, %p1, %p2;
    @%p3 bra DONE;

    mul.lo.u32 %r13, %r11, %r7;
    add.u32 %r14, %r13, %r7;
    min.u32 %r14, %r14, %r3;
    mul.lo.u32 %r15, %r12, %r7;
    add.u32 %r16, %r15, %r7;
    min.u32 %r16, %r16, %r4;
    mov.u32 %r17, 0;
    mov.u32 %r18, 0;
    mov.u32 %r19, 0;
    mov.u32 %r20, %r15;
ROW:
    setp.ge.u32 %p1, %r20, %r16;
    @%p1 bra ROWS_DONE;
    mul.wide.u32 %rd3, %r20, %r1;
    add.u64 %rd3, %rd1, %rd3;
    mul.lo.u32 %r21, %r13, 3;
    cvt.u64.u32 %rd4, %r21;
    add.u64 %rd4, %rd3, %rd4;
    mov.u32 %r22, %r13;
COL:
    setp.ge.u32 %p2, %r22, %r14;
    @%p2 bra COLS_DONE;
    ld.global.u8 %r23, [%rd4];
    ld.global.u8 %r24, [%rd4+1];
    ld.global.u8 %r25, [%rd4+2];
    add.u32 %r17, %r17, %r23;
    add.u32 %r18, %r18, %r24;
    add.u32 %r19, %r19, %r25;
    add.u64 %rd4, %rd4, 3;
    add.u32 %r22, %r22, 1;
    bra COL;
COLS_DONE:
    add.u32 %r20, %r20, 1;
    bra ROW;
ROWS_DONE:
    sub.u32 %r26, %r14, %r13;
    sub.u32 %r27, %r16, %r15;
    mul.lo.u32 %r28, %r26, %r27;
    shr.u32 %r29, %r28, 1;
    add.u32 %r17, %r17, %r29;
    div.u32 %r17, %r17, %r28;
    add.u32 %r18, %r18, %r29;
    div.u32 %r18, %r18, %r28;
    add.u32 %r19, %r19, %r29;
    div.u32 %r19, %r19, %r28;
    mul.wide.u32 %rd5, %r12, %r2;
    add.u64 %rd5, %rd2, %rd5;
    mul.lo.u32 %r30, %r11, 3;
    cvt.u64.u32 %rd6, %r30;
    add.u64 %rd5, %rd5, %rd6;
    st.global.u8 [%rd5], %r17;
    st.global.u8 [%rd5+1], %r18;
    st.global.u8 [%rd5+2], %r19;
DONE:
    ret;
}
"#;

enum Failure {
    /// This file: the next may still work.
    File,
    /// The card or its context: stop using it.
    Card(String),
}

/// The loaded libraries and the card state, used by one thread at a time.
struct Gpu {
    description: String,
    broken: bool,
    // Function pointers stay valid while the libraries are loaded; the
    // libraries are kept for the life of the process.
    cuda_malloc: unsafe extern "C" fn(*mut *mut c_void, usize) -> i32,
    cuda_free: unsafe extern "C" fn(*mut c_void) -> i32,
    cuda_memcpy: unsafe extern "C" fn(*mut c_void, *const c_void, usize, i32) -> i32,
    cuda_stream_synchronize: unsafe extern "C" fn(Handle) -> i32,
    cu_ctx_set_current: unsafe extern "C" fn(Handle) -> i32,
    cu_launch_kernel: unsafe extern "C" fn(
        Handle,
        u32,
        u32,
        u32,
        u32,
        u32,
        u32,
        u32,
        Handle,
        *mut *mut c_void,
        *mut *mut c_void,
    ) -> i32,
    get_image_info: unsafe extern "C" fn(
        Handle,
        *const u8,
        usize,
        *mut i32,
        *mut i32,
        *mut i32,
        *mut i32,
    ) -> i32,
    stream_parse_header: unsafe extern "C" fn(Handle, *const u8, usize, Handle) -> i32,
    batched_supported: unsafe extern "C" fn(Handle, Handle, *mut i32) -> i32,
    decode_batched: unsafe extern "C" fn(
        Handle,
        Handle,
        *const *const u8,
        *const usize,
        *mut NvImage,
        Handle,
    ) -> i32,
    context: Handle,
    function: Handle,
    handle: Handle,
    state: Handle,
    jpeg_stream: Handle,
    stream: Handle,
    full: (*mut c_void, usize),
    small: (*mut c_void, usize),
    _libraries: [Library; 3],
}

// SAFETY: the raw handles belong to one CUDA context and are only used
// under the `Mutex` that wraps `Gpu`, by one thread at a time, each of which
// makes the context current first.
unsafe impl Send for Gpu {}

impl Gpu {
    fn open() -> Option<Self> {
        let folder = library_folders().into_iter().find(|folder| {
            folder.join("cudart64_12.dll").is_file() && folder.join("nvjpeg64_12.dll").is_file()
        })?;
        // SAFETY: loading NVIDIA's own libraries, whose initialisers are
        // safe to run; every symbol below is looked up with the signature
        // from cuda_runtime_api.h, cuda.h and nvjpeg.h.
        let result = unsafe { Self::load(&folder) };
        match result {
            Ok(gpu) => Some(gpu),
            Err(error) => {
                eprintln!("graphics card JPEG decoding unavailable: {error}");
                None
            }
        }
    }

    unsafe fn load(folder: &Path) -> Result<Self, String> {
        let text = |error: libloading::Error| error.to_string();
        let driver = unsafe { Library::new("nvcuda.dll") }.map_err(text)?;
        let cudart = unsafe { Library::new(folder.join("cudart64_12.dll")) }.map_err(text)?;
        let nvjpeg = unsafe { Library::new(folder.join("nvjpeg64_12.dll")) }.map_err(text)?;
        macro_rules! symbol {
            ($library:expr, $name:literal) => {
                *unsafe { $library.get($name) }.map_err(text)?
            };
        }
        let check = |status: i32, what: &str| {
            if status == 0 {
                Ok(())
            } else {
                Err(format!("{what} failed ({status})"))
            }
        };

        let cuda_set_device_flags: unsafe extern "C" fn(u32) -> i32 =
            symbol!(cudart, b"cudaSetDeviceFlags\0");
        let cuda_stream_create: unsafe extern "C" fn(*mut Handle) -> i32 =
            symbol!(cudart, b"cudaStreamCreate\0");
        let cu_ctx_get_current: unsafe extern "C" fn(*mut Handle) -> i32 =
            symbol!(driver, b"cuCtxGetCurrent\0");
        let cu_module_load_data: unsafe extern "C" fn(*mut Handle, *const c_void) -> i32 =
            symbol!(driver, b"cuModuleLoadData\0");
        let cu_module_get_function: unsafe extern "C" fn(
            *mut Handle,
            Handle,
            *const c_char,
        ) -> i32 = symbol!(driver, b"cuModuleGetFunction\0");
        let create_ex: unsafe extern "C" fn(i32, Handle, Handle, u32, *mut Handle) -> i32 =
            symbol!(nvjpeg, b"nvjpegCreateEx\0");
        let hardware_info: unsafe extern "C" fn(Handle, *mut u32, *mut u32) -> i32 =
            symbol!(nvjpeg, b"nvjpegGetHardwareDecoderInfo\0");
        let state_create: unsafe extern "C" fn(Handle, *mut Handle) -> i32 =
            symbol!(nvjpeg, b"nvjpegJpegStateCreate\0");
        let stream_create: unsafe extern "C" fn(Handle, *mut Handle) -> i32 =
            symbol!(nvjpeg, b"nvjpegJpegStreamCreate\0");
        let batched_initialize: unsafe extern "C" fn(Handle, Handle, i32, i32, i32) -> i32 =
            symbol!(nvjpeg, b"nvjpegDecodeBatchedInitialize\0");

        // Sleep, not spin, while waiting for the card: the point is a free CPU.
        check(
            unsafe { cuda_set_device_flags(CUDA_DEVICE_SCHEDULE_BLOCKING_SYNC) },
            "cudaSetDeviceFlags",
        )?;
        let mut stream = std::ptr::null_mut();
        check(
            unsafe { cuda_stream_create(&mut stream) },
            "cudaStreamCreate",
        )?;
        // The runtime made the primary context current on this thread.
        let mut context = std::ptr::null_mut();
        check(
            unsafe { cu_ctx_get_current(&mut context) },
            "cuCtxGetCurrent",
        )?;
        if context.is_null() {
            return Err("no CUDA context".into());
        }
        let ptx = format!("{SHRINK_PTX}\0");
        let mut module = std::ptr::null_mut();
        check(
            unsafe { cu_module_load_data(&mut module, ptx.as_ptr().cast()) },
            "load the shrink kernel",
        )?;
        let mut function = std::ptr::null_mut();
        check(
            unsafe { cu_module_get_function(&mut function, module, c"shrink".as_ptr()) },
            "find the shrink kernel",
        )?;

        let mut handle = std::ptr::null_mut();
        check(
            unsafe {
                create_ex(
                    NVJPEG_BACKEND_HARDWARE,
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    0,
                    &mut handle,
                )
            },
            "no hardware JPEG engine: nvjpegCreateEx",
        )?;
        let (mut engines, mut cores) = (0u32, 0u32);
        check(
            unsafe { hardware_info(handle, &mut engines, &mut cores) },
            "nvjpegGetHardwareDecoderInfo",
        )?;
        if engines == 0 {
            return Err("the card has no JPEG engine".into());
        }
        let mut state = std::ptr::null_mut();
        check(
            unsafe { state_create(handle, &mut state) },
            "nvjpegJpegStateCreate",
        )?;
        check(
            unsafe { batched_initialize(handle, state, 1, 1, NVJPEG_OUTPUT_RGBI) },
            "nvjpegDecodeBatchedInitialize",
        )?;
        let mut jpeg_stream = std::ptr::null_mut();
        check(
            unsafe { stream_create(handle, &mut jpeg_stream) },
            "nvjpegJpegStreamCreate",
        )?;

        Ok(Self {
            description: format!(
                "nvJPEG hardware decoder: {engines} engine(s), {cores} core(s) each, from {}",
                folder.display()
            ),
            broken: false,
            cuda_malloc: symbol!(cudart, b"cudaMalloc\0"),
            cuda_free: symbol!(cudart, b"cudaFree\0"),
            cuda_memcpy: symbol!(cudart, b"cudaMemcpy\0"),
            cuda_stream_synchronize: symbol!(cudart, b"cudaStreamSynchronize\0"),
            cu_ctx_set_current: symbol!(driver, b"cuCtxSetCurrent\0"),
            cu_launch_kernel: symbol!(driver, b"cuLaunchKernel\0"),
            get_image_info: symbol!(nvjpeg, b"nvjpegGetImageInfo\0"),
            stream_parse_header: symbol!(nvjpeg, b"nvjpegJpegStreamParseHeader\0"),
            batched_supported: symbol!(nvjpeg, b"nvjpegDecodeBatchedSupported\0"),
            decode_batched: symbol!(nvjpeg, b"nvjpegDecodeBatched\0"),
            context,
            function,
            handle,
            state,
            jpeg_stream,
            stream,
            full: (std::ptr::null_mut(), 0),
            small: (std::ptr::null_mut(), 0),
            _libraries: [driver, cudart, nvjpeg],
        })
    }

    /// Device memory of at least `size` bytes in `slot`, grown as needed.
    fn ensure(&mut self, which: Slot, size: usize) -> Result<*mut c_void, Failure> {
        let slot = match which {
            Slot::Full => &mut self.full,
            Slot::Small => &mut self.small,
        };
        if slot.1 < size {
            if !slot.0.is_null() {
                // SAFETY: a pointer from cudaMalloc, no longer in use (the
                // stream is synchronised after every decode).
                unsafe { (self.cuda_free)(slot.0) };
                *slot = (std::ptr::null_mut(), 0);
            }
            let mut pointer = std::ptr::null_mut();
            // SAFETY: cudaMalloc writes one device pointer.
            let status = unsafe { (self.cuda_malloc)(&mut pointer, size) };
            if status != 0 {
                return Err(Failure::Card(format!("cudaMalloc {size} bytes ({status})")));
            }
            *slot = (pointer, size);
        }
        Ok(slot.0)
    }

    fn decode(&mut self, bytes: &[u8], long_edge: u32) -> Result<Option<RgbImage>, Failure> {
        // SAFETY: all calls below go to the functions loaded in `load`, with
        // the context made current on this thread first, buffers sized from
        // the image's own header, and the stream synchronised before any
        // buffer is reused or read.
        unsafe {
            if (self.cu_ctx_set_current)(self.context) != 0 {
                return Err(Failure::Card("cuCtxSetCurrent".into()));
            }
            let (mut components, mut subsampling) = (0i32, 0i32);
            let (mut widths, mut heights) = ([0i32; 4], [0i32; 4]);
            if (self.get_image_info)(
                self.handle,
                bytes.as_ptr(),
                bytes.len(),
                &mut components,
                &mut subsampling,
                widths.as_mut_ptr(),
                heights.as_mut_ptr(),
            ) != NVJPEG_STATUS_SUCCESS
                || components != 3
                || !NVJPEG_CSS_SUPPORTED.contains(&subsampling)
            {
                return Ok(None);
            }
            // Progressive and other streams the engine cannot take.
            let mut supported = -1;
            if (self.stream_parse_header)(
                self.handle,
                bytes.as_ptr(),
                bytes.len(),
                self.jpeg_stream,
            ) != NVJPEG_STATUS_SUCCESS
                || (self.batched_supported)(self.handle, self.jpeg_stream, &mut supported)
                    != NVJPEG_STATUS_SUCCESS
                || supported != 0
            {
                return Ok(None);
            }
            let (Ok(width), Ok(height)) = (u32::try_from(widths[0]), u32::try_from(heights[0]))
            else {
                return Ok(None);
            };
            if width == 0 || height == 0 {
                return Ok(None);
            }
            let long = width.max(height);
            // Halve while the long edge stays long enough, as the CPU
            // decoders' DCT scaling does: a coarser box would soften the
            // image and move the sharpness figures the thresholds were set on.
            let mut k = 1;
            while k < MOST_SHRINK && long.div_ceil(k * 2) >= long_edge {
                k *= 2;
            }
            let (out_width, out_height) = (width.div_ceil(k), height.div_ceil(k));
            let full_pitch = width as usize * 3;
            let full = self.ensure(Slot::Full, full_pitch * height as usize)?;
            let small_pitch = out_width as usize * 3;
            let small_size = small_pitch * out_height as usize;
            let small = self.ensure(Slot::Small, small_size)?;

            let mut image = NvImage {
                channel: [
                    full.cast(),
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                ],
                pitch: [full_pitch, 0, 0, 0],
            };
            let data = [bytes.as_ptr()];
            let lengths = [bytes.len()];
            if (self.decode_batched)(
                self.handle,
                self.state,
                data.as_ptr(),
                lengths.as_ptr(),
                &mut image,
                self.stream,
            ) != NVJPEG_STATUS_SUCCESS
            {
                // A stream the header check let through; the CUDA work may
                // not have run, so make sure the card is still well.
                if (self.cuda_stream_synchronize)(self.stream) != 0 {
                    return Err(Failure::Card("decode left the card in error".into()));
                }
                return Err(Failure::File);
            }

            let (mut source, mut target) = (full, small);
            let (mut source_pitch, mut target_pitch) = (full_pitch as u32, small_pitch as u32);
            let (mut source_width, mut source_height) = (width, height);
            let (mut target_width, mut target_height) = (out_width, out_height);
            let mut factor = k;
            let mut parameters: [*mut c_void; 9] = [
                (&raw mut source).cast(),
                (&raw mut target).cast(),
                (&raw mut source_pitch).cast(),
                (&raw mut target_pitch).cast(),
                (&raw mut source_width).cast(),
                (&raw mut source_height).cast(),
                (&raw mut target_width).cast(),
                (&raw mut target_height).cast(),
                (&raw mut factor).cast(),
            ];
            let block = 16;
            if (self.cu_launch_kernel)(
                self.function,
                out_width.div_ceil(block),
                out_height.div_ceil(block),
                1,
                block,
                block,
                1,
                0,
                self.stream,
                parameters.as_mut_ptr(),
                std::ptr::null_mut(),
            ) != 0
            {
                return Err(Failure::Card("launch the shrink kernel".into()));
            }
            if (self.cuda_stream_synchronize)(self.stream) != 0 {
                return Err(Failure::Card("decode or shrink failed on the card".into()));
            }
            let mut pixels = vec![0u8; small_size];
            if (self.cuda_memcpy)(
                pixels.as_mut_ptr().cast(),
                small,
                small_size,
                CUDA_MEMCPY_DEVICE_TO_HOST,
            ) != 0
            {
                return Err(Failure::Card("copy the image back".into()));
            }
            Ok(RgbImage::from_raw(out_width, out_height, pixels))
        }
    }
}

#[derive(Clone, Copy)]
enum Slot {
    Full,
    Small,
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::codecs::jpeg::JpegEncoder;

    fn jpeg(width: u32, height: u32) -> Vec<u8> {
        let image = RgbImage::from_fn(width, height, |x, y| {
            image::Rgb([
                (x % 256) as u8,
                (y % 256) as u8,
                ((x / 7 + y / 5) % 256) as u8,
            ])
        });
        let mut bytes = Vec::new();
        JpegEncoder::new_with_quality(&mut bytes, 95)
            .encode_image(&image)
            .unwrap();
        bytes
    }

    #[test]
    fn only_threads_that_ask_use_the_card() {
        let bytes = jpeg(64, 48);
        set_gpu_decoding(false);
        assert!(decode_scaled(&bytes, 64).is_none());
    }

    /// Runs only where nvJPEG and a card with a JPEG engine are present
    /// (`FRAMESCOUT_NVJPEG_DIR`); elsewhere there is nothing to check.
    #[test]
    fn the_card_halves_while_the_edge_allows_and_matches_the_cpu() {
        if decoder().is_none() {
            return;
        }
        set_gpu_decoding(true);
        let bytes = jpeg(1600, 1000);
        let full = decode_scaled(&bytes, 1600).expect("full size");
        assert_eq!(full.dimensions(), (1600, 1000));
        let half = decode_scaled(&bytes, 520).expect("shrunk");
        assert_eq!(half.dimensions(), (800, 500), "a quarter would be 400");
        let eighth = decode_scaled(&bytes, 150).expect("shrunk");
        assert_eq!(eighth.dimensions(), (200, 125));
        let reference = image::load_from_memory(&bytes).unwrap().to_rgb8();
        let difference: f64 = full
            .as_raw()
            .iter()
            .zip(reference.as_raw())
            .map(|(a, b)| f64::from(a.abs_diff(*b)))
            .sum::<f64>()
            / full.as_raw().len() as f64;
        assert!(difference < 1.0, "mean difference {difference}");
        // A box of 2 by 2 from the full image.
        let pixel = half.get_pixel(100, 50).0;
        let mean = |channel: usize| {
            let mut sum = 0u32;
            for y in 100..102 {
                for x in 200..202 {
                    sum += u32::from(full.get_pixel(x, y).0[channel]);
                }
            }
            (sum + 2) / 4
        };
        for (channel, value) in pixel.iter().enumerate() {
            assert!(
                u32::from(*value).abs_diff(mean(channel)) <= 1,
                "channel {channel}: {value} against {}",
                mean(channel)
            );
        }
        // Grey JPEGs are left to the CPU decoders, and the card keeps working.
        let grey = image::GrayImage::from_fn(64, 48, |x, y| image::Luma([((x + y) * 2) as u8]));
        let mut grey_bytes = Vec::new();
        JpegEncoder::new_with_quality(&mut grey_bytes, 90)
            .encode_image(&grey)
            .unwrap();
        assert!(decode_scaled(&grey_bytes, 64).is_none());
        assert!(decode_scaled(b"not a jpeg", 64).is_none());
        assert!(decode_scaled(&bytes, 1600).is_some());
        set_gpu_decoding(false);
    }
}
