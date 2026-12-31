//! Photoshop-style raster EPS (IbnKabed build): one 8-bit gray, RGB or CMYK image in PostScript
//! Level 2, described by the `%ImageData:` comment Photoshop writes and reads back.
//!
//! `%ImageData: columns rows depth mode pad-channels block-size encoding "start"` names the line
//! after which the samples begin: `mode` 1 gray (or bitmap), 2 Lab, 3 RGB, 4 CMYK; `block-size` 1
//! is interleaved, otherwise the bytes a row of one channel takes; `encoding` 1 binary, 2 hex.
//! An EPS without the comment is a PostScript program this crate can't run, and is refused.

use crate::error::CodecError;
use crate::fidelity::Plan;
use crate::format::Format;
use crate::image::{ChannelLayout, Image, SampleType};
use crate::options::Limits;

const F: Format = Format::Eps;
/// The line that starts the samples, as Photoshop's own files have it.
const START: &str = "beginimage";
/// `C5 D0 D3 C6`: a DOS EPS, its PostScript and preview found by the header's offsets.
const DOS_MAGIC: &[u8] = &[0xC5, 0xD0, 0xD3, 0xC6];
/// The comments are at the top; samples are never searched for them.
const COMMENTS: usize = 64 << 10;

fn bad(msg: impl std::fmt::Display) -> CodecError {
    CodecError::malformed(F, msg)
}

pub(crate) fn looks_like_eps(b: &[u8]) -> bool {
    b.starts_with(DOS_MAGIC) || (b.starts_with(b"%!PS-Adobe-") && b[..b.len().min(64)].windows(5).any(|w| w == b"EPSF-"))
}

/// The PostScript of a file, without a DOS header and preview.
fn postscript(b: &[u8]) -> Result<&[u8], CodecError> {
    if !b.starts_with(DOS_MAGIC) {
        return Ok(b);
    }
    let le = |at: usize| b.get(at..at + 4).and_then(|s| <[u8; 4]>::try_from(s).ok()).map(|s| u32::from_le_bytes(s) as usize);
    let (start, len) = le(4).zip(le(8)).ok_or_else(|| bad("truncated DOS header"))?;
    start.checked_add(len).and_then(|end| b.get(start..end)).ok_or_else(|| bad("the DOS header points outside the file"))
}

/// Lines of the file's top, ended by CR, LF or both.
fn comment<'a>(ps: &'a [u8], key: &str) -> Option<&'a str> {
    let top = &ps[..ps.len().min(COMMENTS)];
    top.split(|&c| c == b'\r' || c == b'\n').find_map(|l| std::str::from_utf8(l).ok()?.strip_prefix(key)).map(str::trim)
}

struct Header<'a> {
    width: u32,
    height: u32,
    depth: u32,
    mode: u32,
    pad: usize,
    interleaved: bool,
    hex: bool,
    start: &'a str,
}

fn header(ps: &[u8]) -> Result<Header<'_>, CodecError> {
    let line = comment(ps, "%ImageData:")
        .ok_or_else(|| CodecError::unsupported(F, "this EPS holds PostScript drawing, not a Photoshop image: place it as a smart object instead"))?;
    let (numbers, start) = line.split_once('"').ok_or_else(|| bad("%ImageData names no start line"))?;
    let start = start.split_once('"').map_or(start, |(s, _)| s);
    let n: Vec<u32> = numbers.split_whitespace().map_while(|v| v.parse().ok()).collect();
    let [width, height, depth, mode, pad, block, encoding] = n[..] else { return Err(bad("%ImageData has missing fields")) };
    if start.is_empty() || pad > 4 {
        return Err(bad("%ImageData has impossible fields"));
    }
    let hex = match encoding {
        1 => false,
        2 => true,
        _ => return Err(CodecError::unsupported(F, "JPEG or ASCII85 samples; save the EPS with binary or ASCII encoding")),
    };
    Ok(Header { width, height, depth, mode, pad: pad as usize, interleaved: block == 1 && width > 1, hex, start })
}

/// The bytes after the line that says exactly `start`.
fn samples<'a>(ps: &'a [u8], start: &str) -> Option<&'a [u8]> {
    let key = start.as_bytes();
    let mut from = 0;
    while let Some(i) = ps.get(from..)?.windows(key.len()).position(|w| w == key) {
        let (at, end) = (from + i, from + i + key.len());
        let line_start = at == 0 || matches!(ps[at - 1], b'\r' | b'\n');
        let eol = match ps.get(end..)? {
            [b'\r', b'\n', ..] => 2,
            [b'\r' | b'\n', ..] => 1,
            _ => 0,
        };
        if line_start && eol > 0 {
            return ps.get(end + eol..);
        }
        from = end;
    }
    None
}

fn unhex(src: &[u8], len: usize) -> Option<Vec<u8>> {
    let mut digits = src.iter().filter(|c| !c.is_ascii_whitespace()).map(|&c| (c as char).to_digit(16).map(|d| d as u8));
    (0..len).map(|_| Some(digits.next()?? << 4 | digits.next()??)).collect()
}

pub(crate) fn decode(b: &[u8], limits: &Limits) -> Result<Image, CodecError> {
    let ps = postscript(b)?;
    let h = header(ps)?;
    let layout = match (h.mode, h.depth) {
        (1, 1 | 8) => ChannelLayout::Gray,
        (2, 8) => ChannelLayout::Lab,
        (3, 8) => ChannelLayout::Rgb,
        (4, 8) => ChannelLayout::Cmyk,
        (m, d) => return Err(CodecError::unsupported(F, format!("mode {m} at {d} bits"))),
    };
    limits.check(h.width, h.height, layout, SampleType::U8)?;
    let (w, rows) = (h.width as usize, h.height as usize);
    let (colors, all) = (layout.channels(), layout.channels() + h.pad);
    let plane = (w * h.depth as usize).div_ceil(8);
    let len = plane.checked_mul(all).and_then(|r| r.checked_mul(rows)).ok_or_else(|| bad("too large"))?;
    let raw = samples(ps, h.start).ok_or_else(|| bad("the line that starts the image is missing"))?;
    if raw.len() < len {
        return Err(bad("truncated samples"));
    }
    let bytes = if h.hex { std::borrow::Cow::Owned(unhex(raw, len).ok_or_else(|| bad("damaged hexadecimal samples"))?) } else { raw[..len].into() };
    let mut out = Vec::with_capacity(w * rows * colors);
    for row in bytes.chunks_exact(plane * all) {
        for x in 0..w {
            for c in 0..colors {
                out.push(match (h.depth, h.interleaved) {
                    (1, _) => u8::from(row[x / 8] & (0x80 >> (x % 8)) != 0) * 255,
                    (_, true) => row[x * all + c],
                    (_, false) => row[c * plane + x],
                });
            }
        }
    }
    let mut img = Image::from_u8(h.width, h.height, layout, out)?;
    img.meta.dpi = resolution(ps, h.width, h.height);
    Ok(img)
}

/// Pixels per inch from the bounding box, which is in points.
fn resolution(ps: &[u8], w: u32, h: u32) -> Option<(f32, f32)> {
    let line = comment(ps, "%%HiResBoundingBox:").or_else(|| comment(ps, "%%BoundingBox:"))?;
    let v: Vec<f32> = line.split_whitespace().map_while(|v| v.parse().ok()).collect();
    let [x0, y0, x1, y1] = v[..] else { return None };
    let dpi = (w as f32 * 72.0 / (x1 - x0), h as f32 * 72.0 / (y1 - y0));
    [dpi.0, dpi.1].iter().all(|d| d.is_finite() && (1.0..=100_000.0).contains(d)).then_some(dpi)
}

pub(crate) fn encode(image: &Image, plan: Plan) -> Result<Vec<u8>, CodecError> {
    use std::fmt::Write;
    let img = image.converted(plan.layout, SampleType::U8);
    let (w, h, n) = (img.width(), img.height(), plan.layout.channels());
    let mode = match plan.layout {
        ChannelLayout::Gray => 1,
        ChannelLayout::Rgb => 3,
        ChannelLayout::Cmyk => 4,
        other => return Err(CodecError::encode(F, format!("{other:?} samples"))),
    };
    let (dx, dy) = image.meta.dpi.filter(|d| d.0 > 0.0 && d.1 > 0.0).unwrap_or((72.0, 72.0));
    let (pw, ph) = (w as f32 * 72.0 / dx, h as f32 * 72.0 / dy);
    let row = w as usize * n;
    let operator = if n == 1 { "image".to_string() } else { format!("false {n} colorimage") };
    let mut out = String::with_capacity(row * h as usize * 2 + 1024);
    let head = write!(
        out,
        "%!PS-Adobe-3.0 EPSF-3.0\n%%Creator: Photal\n%%BoundingBox: 0 0 {} {}\n%%HiResBoundingBox: 0 0 {pw:.4} {ph:.4}\n\
         %%LanguageLevel: 2\n%%DocumentData: Clean7Bit\n%%EndComments\n%ImageData: {w} {h} 8 {mode} 0 1 2 \"{START}\"\n\
         gsave\n{pw:.4} {ph:.4} scale\n/line {row} string def\n\
         /{START} {{ {w} {h} 8 [{w} 0 0 -{h} 0 {h}] {{ currentfile line readhexstring pop }} bind {operator} }} bind def\n{START}\n",
        pw.ceil(),
        ph.ceil(),
    );
    head.map_err(|e| CodecError::encode(F, e.to_string()))?;
    for r in img.data().chunks_exact(row) {
        // DSC lines are at most 255 characters.
        for part in r.chunks(39) {
            for v in part {
                out.push(char::from(b"0123456789abcdef"[usize::from(v >> 4)]));
                out.push(char::from(b"0123456789abcdef"[usize::from(v & 15)]));
            }
            out.push('\n');
        }
    }
    out.push_str("grestore\nshowpage\n%%EOF\n");
    Ok(out.into_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{EncodeOptions, decode as open, detect, encode as save};

    #[test]
    fn gray_rgb_and_cmyk_round_trip_with_their_resolution() {
        for layout in [ChannelLayout::Gray, ChannelLayout::Rgb, ChannelLayout::Cmyk] {
            let n = layout.channels();
            let mut img = Image::from_u8(50, 4, layout, (0..200 * n).map(|i| (i * 7 % 256) as u8).collect()).unwrap();
            img.meta.dpi = Some((300.0, 300.0));
            let bytes = save(&img, F, &EncodeOptions::default()).unwrap();
            assert_eq!(detect(&bytes), Some(F));
            assert!(bytes.split(|&c| c == b'\n').all(|l| l.len() <= 255));
            let back = open(&bytes).unwrap();
            assert_eq!((back.layout(), back.dimensions()), (layout, (50, 4)));
            assert_eq!(back.data(), img.data());
            let dpi = back.meta.dpi.unwrap();
            assert!((dpi.0 - 300.0).abs() < 0.1 && (dpi.1 - 300.0).abs() < 0.1, "{dpi:?}");
        }
    }

    /// Photoshop's default: binary, one row of each channel after another, a gray copy as a pad
    /// channel, carriage returns, inside a DOS header.
    #[test]
    fn reads_binary_rows_by_channel_behind_a_dos_header() {
        let mut ps = b"%!PS-Adobe-3.0 EPSF-3.0\r%%BoundingBox: 0 0 2 2\r%ImageData: 2 2 8 3 1 2 1 \"beginimage\"\r% beginimage \rbeginimage\r".to_vec();
        ps.extend([1, 2, 10, 20, 100, 200, 9, 9, 3, 4, 30, 40, 110, 210, 9, 9]);
        ps.extend(b"\rgrestore\r%%EOF\r");
        let want = [1, 10, 100, 2, 20, 200, 3, 30, 110, 4, 40, 210];
        assert_eq!(open(&ps).unwrap().data(), want);
        let mut dos = DOS_MAGIC.to_vec();
        dos.extend(30u32.to_le_bytes());
        dos.extend((ps.len() as u32).to_le_bytes());
        dos.resize(30, 0);
        dos.extend(&ps);
        assert_eq!(detect(&dos), Some(F));
        assert_eq!(open(&dos).unwrap().data(), want);
        assert!(open(&dos[..60]).is_err());
    }

    #[test]
    fn a_drawing_or_a_damaged_image_is_refused() {
        let drawing = b"%!PS-Adobe-3.0 EPSF-3.0\n%%BoundingBox: 0 0 9 9\n0 0 moveto 9 9 lineto stroke\n";
        assert!(matches!(open(drawing), Err(CodecError::Unsupported { .. })));
        for data in [
            "9 9 8 3 0 1 2 \"go\"\ngo\n00",
            "9 9 8 3 0 1 2 \"nowhere\"\n",
            "9 9 8 3 0\n",
            "4000000000 9 8 3 0 1 2 \"go\"\ngo\n00",
            "1 1 8 1 0 1 2 \"go\"\ngo\nzz",
        ] {
            assert!(open(format!("%!PS-Adobe-3.0 EPSF-3.0\n%ImageData: {data}").as_bytes()).is_err(), "{data}");
        }
    }
}
