//! IbnKabed build: the pixel work the AI tools and `design` share. Masks are one byte a pixel (0 keep, 255 subject or fill),
//! row by row.

use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use image::{DynamicImage, ImageFormat, RgbaImage};

use crate::error::{CliError, Result};

pub(crate) fn open_rgba(path: &Path) -> Result<RgbaImage> {
    image::open(path).map(|i| i.to_rgba8()).map_err(|e| CliError::Other(format!("could not read {}: {e}", path.display())))
}

pub(crate) fn decode_rgba(bytes: &[u8]) -> Result<RgbaImage> {
    image::load_from_memory(bytes).map(|i| i.to_rgba8()).map_err(|e| CliError::Other(format!("the picture could not be read: {e}")))
}

pub(crate) fn png_bytes(img: &DynamicImage) -> Result<Vec<u8>> {
    let mut buf = Cursor::new(Vec::new());
    img.write_to(&mut buf, ImageFormat::Png).map_err(|e| CliError::Other(format!("could not encode a PNG: {e}")))?;
    Ok(buf.into_inner())
}

/// Writes the picture in the format its extension names (PNG, JPEG or WebP; anything else as PNG).
pub(crate) fn save(img: &RgbaImage, path: &Path) -> Result {
    if let Some(dir) = path.parent()
        && !dir.as_os_str().is_empty()
    {
        std::fs::create_dir_all(dir)?;
    }
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    let dynamic = DynamicImage::ImageRgba8(img.clone());
    let result = match ext.as_str() {
        "jpg" | "jpeg" => DynamicImage::ImageRgb8(dynamic.to_rgb8()).save_with_format(path, ImageFormat::Jpeg),
        "webp" => dynamic.save_with_format(path, ImageFormat::WebP),
        _ => dynamic.save_with_format(path, ImageFormat::Png),
    };
    result.map_err(|e| CliError::Other(format!("could not write {}: {e}", path.display())))
}

/// Running max (`grow`) or min along rows then columns: a square dilation or erosion by `r` pixels.
fn morph(mask: &[u8], w: usize, h: usize, r: usize, grow: bool) -> Vec<u8> {
    if r == 0 || w == 0 || h == 0 {
        return mask.to_vec();
    }
    let pick = |a: u8, b: u8| if grow { a.max(b) } else { a.min(b) };
    let mut rows = vec![0u8; mask.len()];
    for y in 0..h {
        let line = &mask[y * w..(y + 1) * w];
        for x in 0..w {
            let (lo, hi) = (x.saturating_sub(r), (x + r).min(w - 1));
            rows[y * w + x] = line[lo..=hi].iter().copied().fold(if grow { 0 } else { 255 }, pick);
        }
    }
    let mut out = vec![0u8; mask.len()];
    for x in 0..w {
        for y in 0..h {
            let (lo, hi) = (y.saturating_sub(r), (y + r).min(h - 1));
            out[y * w + x] = (lo..=hi).map(|yy| rows[yy * w + x]).fold(if grow { 0 } else { 255 }, pick);
        }
    }
    out
}

pub(crate) fn dilate(mask: &[u8], w: usize, h: usize, r: usize) -> Vec<u8> {
    morph(mask, w, h, r, true)
}

#[cfg(test)]
pub(crate) fn erode(mask: &[u8], w: usize, h: usize, r: usize) -> Vec<u8> {
    morph(mask, w, h, r, false)
}

/// Box blur by `r` pixels along rows then columns (twice, close to a Gaussian): a soft edge.
pub(crate) fn soften(mask: &[u8], w: usize, h: usize, r: usize) -> Vec<u8> {
    if r == 0 || w == 0 || h == 0 {
        return mask.to_vec();
    }
    let mut cur: Vec<u32> = mask.iter().map(|&v| u32::from(v)).collect();
    for _ in 0..2 {
        let mut rows = vec![0u32; cur.len()];
        for y in 0..h {
            for x in 0..w {
                let (lo, hi) = (x.saturating_sub(r), (x + r).min(w - 1));
                let sum: u32 = cur[y * w + lo..=y * w + hi].iter().sum();
                rows[y * w + x] = sum / u32::try_from(hi - lo + 1).unwrap_or(1);
            }
        }
        for x in 0..w {
            for y in 0..h {
                let (lo, hi) = (y.saturating_sub(r), (y + r).min(h - 1));
                let sum: u32 = (lo..=hi).map(|yy| rows[yy * w + x]).sum();
                cur[y * w + x] = sum / u32::try_from(hi - lo + 1).unwrap_or(1);
            }
        }
    }
    cur.into_iter().map(|v| u8::try_from(v.min(255)).unwrap_or(255)).collect()
}

/// A folder for one run in the system's temporary folder, removed when it ends.
pub(crate) struct Folder(PathBuf);

impl Folder {
    pub(crate) fn new() -> Result<Folder> {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let dir = std::env::temp_dir().join(format!("photal-run-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
        std::fs::create_dir_all(&dir)?;
        Ok(Folder(dir))
    }

    pub(crate) fn path(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A 0/255 mask resized: any covered pixel in the source area keeps the target pixel covered (no part of the hole is lost).
pub(crate) fn resize_mask(mask: &[u8], from: (u32, u32), to: (u32, u32)) -> Vec<u8> {
    let img = image::GrayImage::from_raw(from.0, from.1, mask.to_vec()).unwrap_or_else(|| image::GrayImage::new(from.0, from.1));
    image::imageops::resize(&img, to.0, to.1, image::imageops::FilterType::Triangle).into_raw().into_iter().map(|v| if v > 0 { 255 } else { 0 }).collect()
}

/// `base` where `weight` is 0, `over` where it is 255, mixed between.
pub(crate) fn blend(base: &RgbaImage, over: &RgbaImage, weight: &[u8]) -> RgbaImage {
    let mut out = base.clone();
    for (i, (px, top)) in out.pixels_mut().zip(over.pixels()).enumerate() {
        let a = u32::from(weight.get(i).copied().unwrap_or(0));
        for c in 0..4 {
            let v = (u32::from(px.0[c]) * (255 - a) + u32::from(top.0[c]) * a + 127) / 255;
            px.0[c] = u8::try_from(v).unwrap_or(255);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::{blend, dilate, erode, soften};
    use image::{Rgba, RgbaImage};

    fn dot(w: usize, h: usize, at: (usize, usize)) -> Vec<u8> {
        let mut m = vec![0u8; w * h];
        m[at.1 * w + at.0] = 255;
        m
    }

    #[test]
    fn dilate_grows_a_square_and_erode_takes_it_back() {
        let m = dot(9, 9, (4, 4));
        let d = dilate(&m, 9, 9, 2);
        assert_eq!(d.iter().filter(|&&v| v == 255).count(), 25);
        assert_eq!(d[2 * 9 + 2], 255);
        assert_eq!(d[9 + 4], 0);
        assert_eq!(erode(&d, 9, 9, 2), m);
    }

    #[test]
    fn soften_keeps_the_middle_and_fades_the_edge() {
        let mut m = vec![0u8; 21 * 21];
        for y in 5..16 {
            for x in 5..16 {
                m[y * 21 + x] = 255;
            }
        }
        let s = soften(&m, 21, 21, 2);
        assert_eq!(s[10 * 21 + 10], 255);
        assert_eq!(s[0], 0);
        let edge = s[10 * 21 + 5];
        assert!(edge > 0 && edge < 255, "edge {edge}");
    }

    #[test]
    fn blend_takes_the_weight() {
        let a = RgbaImage::from_pixel(2, 1, Rgba([0, 0, 0, 255]));
        let b = RgbaImage::from_pixel(2, 1, Rgba([200, 100, 50, 255]));
        let out = blend(&a, &b, &[0, 255]);
        assert_eq!(out.get_pixel(0, 0).0, [0, 0, 0, 255]);
        assert_eq!(out.get_pixel(1, 0).0, [200, 100, 50, 255]);
    }
}
