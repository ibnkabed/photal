//! Two small uncompressed formats Photoshop opens and saves (IbnKabed build): Wireless Bitmap
//! (WBMP type 0, 1 bit a pixel, 1 = white) and Pixar (`.pxr`, 8-bit interleaved RGB after a
//! 1024-byte header).

use crate::error::CodecError;
use crate::fidelity::Plan;
use crate::format::Format;
use crate::image::{ChannelLayout, Image, SampleType};
use crate::options::Limits;

const WBMP: Format = Format::Wbmp;
const PIXAR: Format = Format::Pixar;

/// A multi-byte integer: 7 bits a byte, the high bit set on all but the last.
fn read_uint(b: &[u8], at: &mut usize) -> Option<u32> {
    let mut v = 0u32;
    for _ in 0..5 {
        let byte = *b.get(*at)?;
        *at += 1;
        v = v.checked_mul(128)?.checked_add(u32::from(byte & 0x7f))?;
        if byte & 0x80 == 0 {
            return Some(v);
        }
    }
    None
}

fn write_uint(out: &mut Vec<u8>, v: u32) {
    let groups = (1..5).rev().filter(|g| v >> (7 * g) != 0).map(|g| ((v >> (7 * g)) & 0x7f) as u8 | 0x80);
    out.extend(groups);
    out.push((v & 0x7f) as u8);
}

/// Width, height and where the rows start.
fn wbmp_header(b: &[u8]) -> Option<(u32, u32, usize)> {
    if b.first() != Some(&0) || b.get(1)? & 0x9f != 0 {
        return None;
    }
    let mut at = 2;
    let (w, h) = (read_uint(b, &mut at)?, read_uint(b, &mut at)?);
    (w > 0 && h > 0).then_some((w, h, at))
}

/// WBMP has no signature: the header must describe exactly the bytes that follow it.
pub(crate) fn looks_like_wbmp(b: &[u8]) -> bool {
    wbmp_header(b).is_some_and(|(w, h, at)| u64::from(w).div_ceil(8) * u64::from(h) == (b.len() - at) as u64)
}

pub(crate) fn decode_wbmp(b: &[u8], limits: &Limits) -> Result<Image, CodecError> {
    let (w, h, at) = wbmp_header(b).ok_or_else(|| CodecError::malformed(WBMP, "not a type 0 Wireless Bitmap header"))?;
    limits.check(w, h, ChannelLayout::Gray, SampleType::U8)?;
    let stride = (w as usize).div_ceil(8);
    let rows = b.get(at..).filter(|r| r.len() as u64 >= stride as u64 * u64::from(h)).ok_or_else(|| CodecError::malformed(WBMP, "truncated rows"))?;
    let mut out = Vec::with_capacity(w as usize * h as usize);
    for row in rows.chunks_exact(stride).take(h as usize) {
        out.extend((0..w as usize).map(|x| if row[x / 8] & (0x80 >> (x % 8)) == 0 { 0 } else { 255 }));
    }
    Image::from_u8(w, h, ChannelLayout::Gray, out)
}

pub(crate) fn encode_wbmp(image: &Image, plan: Plan) -> Result<Vec<u8>, CodecError> {
    let img = image.converted(plan.layout, SampleType::U8);
    let w = img.width() as usize;
    let mut out = vec![0, 0];
    write_uint(&mut out, img.width());
    write_uint(&mut out, img.height());
    for row in img.data().chunks_exact(w) {
        out.extend(row.chunks(8).map(|px| px.iter().enumerate().fold(0u8, |acc, (i, &v)| if v >= 128 { acc | (0x80 >> i) } else { acc })));
    }
    Ok(out)
}

const PIXAR_HEADER: usize = 1024;
const PIXAR_MAGIC: &[u8] = &[0x80, 0xE8, 0, 0];

pub(crate) fn looks_like_pixar(b: &[u8]) -> bool {
    b.len() > PIXAR_HEADER && b.starts_with(PIXAR_MAGIC)
}

pub(crate) fn decode_pixar(b: &[u8], limits: &Limits) -> Result<Image, CodecError> {
    let le = |at: usize| Some(u16::from_le_bytes(b.get(at..at + 2)?.try_into().ok()?));
    let bad = |m: &str| CodecError::malformed(PIXAR, m);
    if !b.starts_with(PIXAR_MAGIC) {
        return Err(bad("not a Pixar file"));
    }
    let field = |at| le(at).ok_or_else(|| bad("truncated header"));
    let (h, w) = (u32::from(field(416)?), u32::from(field(418)?));
    // 14 = red, green and blue in the channel mask; 2 = 8 bits a channel.
    if (field(424)?, field(426)?) != (14, 2) {
        return Err(CodecError::unsupported(PIXAR, "only 8-bit RGB Pixar files"));
    }
    limits.check(w, h, ChannelLayout::Rgb, SampleType::U8)?;
    let len = w as usize * h as usize * 3;
    let data = b.get(PIXAR_HEADER..PIXAR_HEADER + len).ok_or_else(|| bad("truncated pixels"))?;
    Image::from_u8(w, h, ChannelLayout::Rgb, data.to_vec())
}

pub(crate) fn encode_pixar(image: &Image) -> Result<Vec<u8>, CodecError> {
    let img = image.converted(ChannelLayout::Rgb, SampleType::U8);
    let side = |v: u32| u16::try_from(v).map_err(|_| CodecError::encode(PIXAR, "a side is over 65535 pixels"));
    let (w, h) = (side(img.width())?, side(img.height())?);
    let mut out = vec![0; PIXAR_HEADER];
    out[..4].copy_from_slice(PIXAR_MAGIC);
    // The picture, then its tile: one tile holds it all.
    for (at, v) in [(416, h), (418, w), (420, h), (422, w), (424, 14), (426, 2)] {
        out[at..at + 2].copy_from_slice(&v.to_le_bytes());
    }
    out.extend_from_slice(img.data());
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{EncodeOptions, decode, detect, encode};

    #[test]
    fn wbmp_reads_a_known_file_and_round_trips() {
        // 10×2: the first row white-black alternating, the second all white.
        let file = [0, 0, 10, 2, 0b1010_1010, 0b1000_0000, 0xFF, 0b1100_0000];
        assert_eq!(detect(&file), Some(WBMP));
        let img = decode(&file).unwrap();
        assert_eq!((img.dimensions(), img.layout()), ((10, 2), ChannelLayout::Gray));
        assert_eq!(&img.data()[..10], &[255, 0, 255, 0, 255, 0, 255, 0, 255, 0]);
        assert_eq!(encode(&img, WBMP, &EncodeOptions::default()).unwrap(), file);
        let wide = Image::from_u8(300, 3, ChannelLayout::Gray, vec![255; 900]).unwrap();
        let bytes = encode(&wide, WBMP, &EncodeOptions::default()).unwrap();
        assert_eq!(&bytes[..5], &[0, 0, 0x82, 0x2C, 3], "300 takes two bytes");
        assert_eq!(decode(&bytes).unwrap().data(), wide.data());
        assert_eq!(detect(&file[..7]), None, "a short file is not a WBMP");
        assert!(decode_wbmp(&file[..7], &Limits::default()).is_err());
        assert!(decode_wbmp(&[0, 0, 0xFF, 0xFF, 0xFF, 0xFF, 0x7F, 1], &Limits::default()).is_err());
    }

    #[test]
    fn pixar_round_trips_and_refuses_damage() {
        let img = Image::from_u8(5, 3, ChannelLayout::Rgb, (0..45).collect()).unwrap();
        let bytes = encode(&img, PIXAR, &EncodeOptions::default()).unwrap();
        assert_eq!((detect(&bytes), bytes.len()), (Some(PIXAR), 1024 + 45));
        let back = decode(&bytes).unwrap();
        assert_eq!((back.dimensions(), back.data()), ((5, 3), img.data()));
        assert!(decode_pixar(&bytes[..1060], &Limits::default()).is_err());
        assert!(decode_pixar(&bytes[..420], &Limits::default()).is_err());
    }
}
