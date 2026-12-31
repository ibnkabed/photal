//! JPEG XL reading through the pure-Rust `jxl-oxide` (IbnKabed build), the decoder JPEG XL DNG
//! tiles already use (`photal-raw`), under the same guards: a memory budget, no splines (their
//! sampling is unbounded), no Brotli metadata boxes, and a panic on a damaged file is an error.
//!
//! The browser build leaves the decoder out, as it does for DNG.

use crate::error::CodecError;
use crate::format::Format;
use crate::image::Image;
use crate::options::Limits;

const F: Format = Format::Jxl;

#[cfg(target_arch = "wasm32")]
pub(crate) fn decode(_b: &[u8], _limits: &Limits) -> Result<Image, CodecError> {
    Err(CodecError::unsupported(F, "JPEG XL can't be opened in the browser version; open it in the desktop app"))
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn decode(b: &[u8], limits: &Limits) -> Result<Image, CodecError> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| decode_inner(b, limits)))
        .unwrap_or_else(|_| Err(CodecError::malformed(F, "the JPEG XL decoder failed on this file")))
}

const SIGNATURE: &[u8] = b"\0\0\0\x0cJXL \r\n\x87\n";

/// The file without its Brotli-compressed boxes (EXIF, XMP), which the decoder would inflate
/// into memory its budget doesn't count.
#[cfg(not(target_arch = "wasm32"))]
fn without_compressed_boxes(b: &[u8]) -> std::borrow::Cow<'_, [u8]> {
    if !b.starts_with(SIGNATURE) {
        return b.into();
    }
    let (mut out, mut at) = (Vec::with_capacity(b.len()), 0usize);
    while let Some(head) = b.get(at..at.saturating_add(8)) {
        let size = match u32::from_be_bytes([head[0], head[1], head[2], head[3]]) {
            0 => (b.len() - at) as u64, // the last box, running to the end
            1 => b.get(at + 8..at + 16).and_then(|s| <[u8; 8]>::try_from(s).ok()).map_or(0, u64::from_be_bytes),
            n => u64::from(n),
        };
        // A damaged size leaves the rest to the decoder, which refuses it, unless a box hides there.
        let end = usize::try_from(size).ok().filter(|&s| s >= 8).and_then(|s| at.checked_add(s)).map_or(b.len(), |e| e.min(b.len()));
        if &head[4..] != b"brob" {
            out.extend_from_slice(&b[at..end]);
        }
        at = end;
    }
    out.into()
}

#[cfg(not(target_arch = "wasm32"))]
fn decode_inner(b: &[u8], limits: &Limits) -> Result<Image, CodecError> {
    use crate::image::{ChannelLayout, SampleType};
    use jxl_oxide::{AllocTracker, JxlImage, PixelFormat, image::BitDepth};

    let b = without_compressed_boxes(b);
    let budget = limits.alloc_usize();
    let jxl = JxlImage::builder().alloc_tracker(AllocTracker::with_limit(budget)).read(&b[..]).map_err(|e| CodecError::malformed(F, e))?;
    let layout = match jxl.pixel_format() {
        PixelFormat::Gray => ChannelLayout::Gray,
        PixelFormat::Graya => ChannelLayout::GrayA,
        PixelFormat::Rgb => ChannelLayout::Rgb,
        PixelFormat::Rgba => ChannelLayout::Rgba,
        PixelFormat::Cmyk | PixelFormat::Cmyka => return Err(CodecError::unsupported(F, "CMYK JPEG XL")),
    };
    let sample = match jxl.image_header().metadata.bit_depth {
        BitDepth::IntegerSample { bits_per_sample: ..=8 } => SampleType::U8,
        BitDepth::IntegerSample { bits_per_sample: ..=16 } => SampleType::U16,
        _ => SampleType::F32,
    };
    if (0..jxl.num_loaded_frames()).filter_map(|i| jxl.frame(i)).any(|f| f.header().flags.splines()) {
        return Err(CodecError::unsupported(F, "JPEG XL with splines"));
    }
    limits.check(jxl.width(), jxl.height(), layout, sample)?;
    let render = jxl.render_frame(0).map_err(|e| CodecError::malformed(F, e))?;
    // The stream turns the image upright, so its size is the one to keep.
    let mut stream = render.stream();
    let (w, h) = (stream.width(), stream.height());
    if stream.channels() as usize != layout.channels() {
        return Err(CodecError::malformed(F, "unexpected channel count"));
    }
    let n = w as usize * h as usize * layout.channels();
    let short = || CodecError::malformed(F, "truncated image");
    let img = match sample {
        SampleType::U8 => {
            let mut out = vec![0u8; n];
            (stream.write_to_buffer(&mut out) == n).then_some(()).ok_or_else(short)?;
            Image::from_u8(w, h, layout, out)?
        }
        SampleType::U16 => {
            let mut out = vec![0u16; n];
            (stream.write_to_buffer(&mut out) == n).then_some(()).ok_or_else(short)?;
            Image::from_u16(w, h, layout, &out)?
        }
        _ => {
            let mut out = vec![0f32; n];
            (stream.write_to_buffer(&mut out) == n).then_some(()).ok_or_else(short)?;
            Image::from_f32(w, h, layout, &out)?
        }
    };
    Ok(img.with_icc(Some(jxl.rendered_icc()).filter(|p| !p.is_empty())))
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::*;
    use crate::{ChannelLayout, EncodeOptions, SampleType, decode as open, encode};

    #[test]
    fn our_own_files_read_back_exactly() {
        for layout in [ChannelLayout::Gray, ChannelLayout::Rgb, ChannelLayout::Rgba] {
            let n = 40 * 9 * layout.channels();
            let small = Image::from_u8(40, 9, layout, (0..n).map(|i| (i * 13 % 256) as u8).collect()).unwrap();
            let deep = Image::from_u16(40, 9, layout, &(0..n).map(|i| (i * 977 % 65536) as u16).collect::<Vec<_>>()).unwrap();
            for img in [small, deep] {
                let back = open(&encode(&img, F, &EncodeOptions::default()).unwrap()).unwrap();
                assert_eq!((back.layout(), back.sample_type(), back.dimensions()), (layout, img.sample_type(), (40, 9)));
                assert_eq!(back.data(), img.data(), "{layout:?} {:?}", img.sample_type());
            }
        }
    }

    #[test]
    fn a_container_opens_without_its_compressed_metadata_and_damage_is_refused() {
        let img = Image::from_u8(3, 2, ChannelLayout::Rgb, (0..18).collect()).unwrap();
        let code = encode(&img, F, &EncodeOptions::default()).unwrap();
        let mut file = SIGNATURE.to_vec();
        for (kind, body) in [(b"ftyp", &b"jxl \0\0\0\0jxl "[..]), (b"brob", b"Exif\x8b\x02\x80"), (b"jxlc", &code)] {
            file.extend_from_slice(&(body.len() as u32 + 8).to_be_bytes());
            file.extend_from_slice(kind);
            file.extend_from_slice(body);
        }
        assert!(!without_compressed_boxes(&file).windows(4).any(|w| w == b"brob"));
        let back = open(&file).unwrap();
        assert_eq!((back.data(), back.sample_type()), (img.data(), SampleType::U8));
        for n in [2, 6, code.len() / 2] {
            assert!(decode(&code[..n], &Limits::default()).is_err(), "cut at {n}");
        }
        let small = Limits { max_width: 2, ..Limits::default() };
        assert!(decode(&code, &small).is_err());
    }
}
