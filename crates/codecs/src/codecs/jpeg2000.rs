//! JPEG 2000 (`.jp2`, `.j2k`) reading through the pure-Rust `hayro-jpeg2000` (IbnKabed build), the
//! decoder PDF pages already use. It gives 8 bits a channel whatever the file holds.
//!
//! As with JPEG XL, a decoder panic on a damaged file becomes an error.

use std::panic::{AssertUnwindSafe, catch_unwind};

use hayro_jpeg2000::{ColorSpace, DecodeSettings, Image as Jp2};

use crate::error::CodecError;
use crate::format::Format;
use crate::image::{ChannelLayout, Image, SampleType};
use crate::options::Limits;

const F: Format = Format::Jpeg2000;

pub(crate) fn looks_like_jpeg2000(b: &[u8]) -> bool {
    b.starts_with(b"\0\0\0\x0cjP  ") || b.starts_with(b"\xFF\x4F\xFF\x51")
}

pub(crate) fn decode(b: &[u8], limits: &Limits) -> Result<Image, CodecError> {
    catch_unwind(AssertUnwindSafe(|| decode_inner(b, limits))).unwrap_or_else(|_| Err(CodecError::malformed(F, "the JPEG 2000 decoder failed on this file")))
}

fn decode_inner(b: &[u8], limits: &Limits) -> Result<Image, CodecError> {
    let bad = |e: hayro_jpeg2000::DecodeError| CodecError::malformed(F, e);
    let jp2 = Jp2::new(b, &DecodeSettings::default()).map_err(bad)?;
    let (w, h) = (jp2.width(), jp2.height());
    let layout = match (jp2.color_space().num_channels(), jp2.has_alpha()) {
        (1, false) => ChannelLayout::Gray,
        (1, true) => ChannelLayout::GrayA,
        (3, false) => ChannelLayout::Rgb,
        (3, true) => ChannelLayout::Rgba,
        (4, false) => ChannelLayout::Cmyk,
        (4, true) => ChannelLayout::CmykA,
        (n, _) => return Err(CodecError::unsupported(F, format!("{n} colour channels"))),
    };
    limits.check(w, h, layout, SampleType::U8)?;
    // The decoder works in 32-bit planes; a header alone must not reserve them.
    Limits::check_plausible(u64::from(w) * u64::from(h) * layout.channels() as u64, b.len(), 4096)?;
    let icc = match jp2.color_space() {
        ColorSpace::Icc { profile, .. } => Some(profile.clone()),
        _ => None,
    };
    let data = jp2.decode().map_err(bad)?;
    Ok(Image::from_u8(w, h, layout, data)?.with_icc(icc))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{decode as open, detect};

    /// A 16×16 gray codestream, one tile, no decomposition, whose only packet is empty: every
    /// coefficient is zero, which the level shift turns into middle gray.
    fn flat_gray() -> Vec<u8> {
        let mut b = b"\xFF\x4F\xFF\x51\x00\x29\x00\x00".to_vec();
        for v in [16u32, 16, 0, 0, 16, 16, 0, 0] {
            b.extend(v.to_be_bytes());
        }
        b.extend([0, 1, 7, 1, 1]); // one 8-bit component
        b.extend(b"\xFF\x52\x00\x0C\x00\x00\x00\x01\x00\x00\x04\x04\x00\x01"); // COD: 64×64 blocks, 5/3
        b.extend(b"\xFF\x5C\x00\x04\x40\x40"); // QCD: none, exponent 8
        b.extend(b"\xFF\x90\x00\x0A\x00\x00\x00\x00\x00\x0F\x00\x01\xFF\x93\x00"); // one empty packet
        b.extend(b"\xFF\xD9");
        b
    }

    #[test]
    fn reads_a_codestream_and_refuses_damage() {
        let b = flat_gray();
        assert_eq!(detect(&b), Some(F));
        let img = open(&b).unwrap();
        assert_eq!((img.dimensions(), img.layout()), ((16, 16), ChannelLayout::Gray));
        assert!(img.data().iter().all(|&v| v == 128), "{:?}", &img.data()[..4]);
        for n in 0..b.len() - 15 {
            assert!(decode(&b[..n], &Limits::default()).is_err(), "cut at {n}");
        }
        let small = Limits { max_width: 8, ..Limits::default() };
        assert!(matches!(decode(&b, &small), Err(CodecError::LimitExceeded(_))));
    }
}
