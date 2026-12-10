//! JPEG decoding through Windows Imaging Component, which ships with
//! Windows. Its decoder shrinks in the DCT domain while decoding (1/2, 1/4,
//! 1/8) and is about a third faster than `jpeg-decoder` on camera JPEGs
//! (`examples/wic_probe.rs`). Anything it does not hand back as plain 8-bit
//! colour (grey, CMYK) or fails on returns `None`, and the caller decodes
//! with `jpeg-decoder` as before. The file is read into memory first: WIC
//! never opens the source.

use std::cell::RefCell;

use image::RgbImage;
use windows::core::w;
use windows::Win32::Foundation::RPC_E_CHANGED_MODE;
use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_ContainerFormatJpeg, GUID_WICPixelFormat24bppBGR,
    IWICBitmapSourceTransform, IWICImagingFactory, WICBitmapEncoderNoCache,
    WICBitmapTransformRotate0, WICDecodeMetadataCacheOnDemand,
};
use windows::Win32::System::Com::StructuredStorage::PROPBAG2;
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED,
    STREAM_SEEK_END, STREAM_SEEK_SET,
};
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::Shell::SHCreateMemStream;
use windows_core::Interface;

/// One factory per thread, and the thread's COM initialisation, undone when
/// the thread ends.
struct Thread {
    factory: Option<IWICImagingFactory>,
    initialised: bool,
}

impl Thread {
    fn new() -> Self {
        // SAFETY: plain COM initialisation for this thread. A thread that is
        // already in a single-threaded apartment says so and stays in it;
        // WIC works there too, and that initialisation is not ours to undo.
        let result = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        let initialised = result.is_ok();
        let usable = initialised || result == RPC_E_CHANGED_MODE;
        let factory = usable
            .then(|| {
                // SAFETY: COM is initialised on this thread.
                unsafe { CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER) }
                    .ok()
            })
            .flatten();
        Self {
            factory,
            initialised,
        }
    }
}

impl Drop for Thread {
    fn drop(&mut self) {
        self.factory = None;
        if self.initialised {
            // SAFETY: balances the successful CoInitializeEx in `new`, on the
            // same thread, after the last COM object is released.
            unsafe { CoUninitialize() };
        }
    }
}

thread_local! {
    static THREAD: RefCell<Option<Thread>> = const { RefCell::new(None) };
}

/// Decodes `bytes` (a JPEG) at the smallest DCT scale whose long edge is
/// still at least `long_edge`, without orientation applied. `None` when WIC
/// is unavailable, the file is not plain 8-bit colour, or decoding fails.
pub fn decode_scaled(bytes: &[u8], long_edge: u32) -> Option<RgbImage> {
    THREAD.with(|thread| {
        let mut thread = thread.borrow_mut();
        let factory = thread.get_or_insert_with(Thread::new).factory.as_ref()?;
        // SAFETY: COM calls on this thread's factory, on a buffer that
        // outlives the stream and the decoder.
        unsafe { decode(factory, bytes, long_edge) }.ok().flatten()
    })
}

/// Encodes `image` as a baseline JPEG at `quality` (0 to 100, as for
/// `image`'s encoder). `None` when WIC is unavailable or encoding fails.
pub fn encode_jpeg(image: &RgbImage, quality: u8) -> Option<Vec<u8>> {
    THREAD.with(|thread| {
        let mut thread = thread.borrow_mut();
        let factory = thread.get_or_insert_with(Thread::new).factory.as_ref()?;
        // SAFETY: COM calls on this thread's factory, on buffers that outlive
        // the encoder and the stream.
        unsafe { encode(factory, image, quality) }.ok()
    })
}

unsafe fn encode(
    factory: &IWICImagingFactory,
    image: &RgbImage,
    quality: u8,
) -> windows_core::Result<Vec<u8>> {
    let (width, height) = image.dimensions();
    let stream = unsafe { SHCreateMemStream(None) }.ok_or_else(windows_core::Error::empty)?;
    let encoder = unsafe { factory.CreateEncoder(&GUID_ContainerFormatJpeg, std::ptr::null())? };
    unsafe { encoder.Initialize(&stream, WICBitmapEncoderNoCache)? };
    let (mut frame, mut options) = (None, None);
    unsafe { encoder.CreateNewFrame(&mut frame, &mut options)? };
    let frame = frame.ok_or_else(windows_core::Error::empty)?;
    let options = options.ok_or_else(windows_core::Error::empty)?;
    let name = PROPBAG2 {
        pstrName: windows_core::PWSTR(w!("ImageQuality").as_ptr().cast_mut()),
        ..Default::default()
    };
    let value = VARIANT::from(f32::from(quality.min(100)) / 100.0);
    unsafe { options.Write(1, &name, &value)? };
    unsafe { frame.Initialize(&options)? };
    unsafe { frame.SetSize(width, height)? };
    let mut format = GUID_WICPixelFormat24bppBGR;
    unsafe { frame.SetPixelFormat(&mut format)? };
    if format != GUID_WICPixelFormat24bppBGR {
        return Err(windows_core::Error::empty());
    }
    let mut pixels = image.as_raw().clone();
    for pixel in pixels.as_chunks_mut::<3>().0 {
        pixel.swap(0, 2);
    }
    unsafe { frame.WritePixels(height, width * 3, &pixels)? };
    unsafe { frame.Commit()? };
    unsafe { encoder.Commit()? };
    let mut size = 0u64;
    unsafe { stream.Seek(0, STREAM_SEEK_END, Some(&raw mut size))? };
    unsafe { stream.Seek(0, STREAM_SEEK_SET, None)? };
    let mut bytes = vec![0u8; usize::try_from(size).map_err(|_| windows_core::Error::empty())?];
    let mut read = 0u32;
    unsafe {
        stream.Read(
            bytes.as_mut_ptr().cast(),
            bytes.len() as u32,
            Some(&raw mut read),
        )
    }
    .ok()?;
    bytes.truncate(read as usize);
    Ok(bytes)
}

unsafe fn decode(
    factory: &IWICImagingFactory,
    bytes: &[u8],
    long_edge: u32,
) -> windows_core::Result<Option<RgbImage>> {
    let stream = unsafe { factory.CreateStream()? };
    unsafe { stream.InitializeFromMemory(bytes)? };
    let decoder = unsafe {
        factory.CreateDecoderFromStream(
            &stream,
            std::ptr::null(),
            WICDecodeMetadataCacheOnDemand,
        )?
    };
    let frame = unsafe { decoder.GetFrame(0)? };
    let transform: IWICBitmapSourceTransform = frame.cast()?;
    let mut format = GUID_WICPixelFormat24bppBGR;
    unsafe { transform.GetClosestPixelFormat(&mut format)? };
    if format != GUID_WICPixelFormat24bppBGR {
        return Ok(None);
    }
    let (mut width, mut height) = (0u32, 0u32);
    unsafe { frame.GetSize(&mut width, &mut height)? };
    if width == 0 || height == 0 {
        return Ok(None);
    }
    let long = width.max(height);
    let mut divisor = 1;
    while divisor < 8 && long.div_ceil(divisor * 2) >= long_edge {
        divisor *= 2;
    }
    let (mut w, mut h) = (width.div_ceil(divisor), height.div_ceil(divisor));
    unsafe { transform.GetClosestSize(&mut w, &mut h)? };
    let stride = w.checked_mul(3).filter(|_| w > 0 && h > 0);
    let Some(stride) = stride else {
        return Ok(None);
    };
    let mut pixels = vec![0u8; stride as usize * h as usize];
    unsafe {
        transform.CopyPixels(
            std::ptr::null(),
            w,
            h,
            &format,
            WICBitmapTransformRotate0,
            stride,
            &mut pixels,
        )?
    };
    for pixel in pixels.as_chunks_mut::<3>().0 {
        pixel.swap(0, 2);
    }
    Ok(RgbImage::from_raw(w, h, pixels))
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::codecs::jpeg::JpegEncoder;

    fn jpeg(width: u32, height: u32) -> Vec<u8> {
        let image = RgbImage::from_fn(width, height, |x, y| {
            image::Rgb([(x % 256) as u8, (y % 256) as u8, ((x + y) % 256) as u8])
        });
        let mut bytes = Vec::new();
        JpegEncoder::new_with_quality(&mut bytes, 95)
            .encode_image(&image)
            .unwrap();
        bytes
    }

    #[test]
    fn it_shrinks_while_decoding_but_never_below_the_long_edge() {
        let bytes = jpeg(1600, 1000);
        let full = decode_scaled(&bytes, 1600).unwrap();
        assert_eq!(full.dimensions(), (1600, 1000));
        let half = decode_scaled(&bytes, 800).unwrap();
        assert_eq!(half.dimensions(), (800, 500));
        let quarter = decode_scaled(&bytes, 401).unwrap();
        assert_eq!(
            quarter.dimensions(),
            (800, 500),
            "1/4 would be 400, under 401"
        );
        // Colours come back in RGB order.
        let pixel = full.get_pixel(200, 10).0;
        assert!(
            pixel[0].abs_diff(200) < 12 && pixel[1].abs_diff(10) < 12,
            "{pixel:?}"
        );
    }

    #[test]
    fn it_encodes_a_jpeg_that_reads_back_as_the_same_picture() {
        let image = RgbImage::from_fn(640, 400, |x, y| {
            image::Rgb([(x / 3 % 256) as u8, (y / 2 % 256) as u8, 120])
        });
        let bytes = encode_jpeg(&image, 88).unwrap();
        assert_eq!(&bytes[..2], &[0xFF, 0xD8]);
        let back = image::load_from_memory(&bytes).unwrap().to_rgb8();
        assert_eq!(back.dimensions(), (640, 400));
        let worst = image
            .pixels()
            .zip(back.pixels())
            .flat_map(|(a, b)| (0..3).map(move |c| a[c].abs_diff(b[c])))
            .max()
            .unwrap();
        assert!(worst < 24, "worst channel difference {worst}");
        // Lower quality makes a smaller file.
        assert!(encode_jpeg(&image, 50).unwrap().len() < bytes.len());
    }

    #[test]
    fn it_declines_what_it_cannot_read() {
        assert!(decode_scaled(b"not a jpeg", 100).is_none());
        let bytes = jpeg(64, 64);
        assert!(decode_scaled(&bytes[..bytes.len() / 3], 64).is_none());
    }
}
