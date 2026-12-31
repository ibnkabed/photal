//! IbnKabed build: the AI tools as commands of their own: `cutout`, `erase`, `select` and `upscale`.

use std::io::Write;
use std::path::PathBuf;

use clap::Args;
use image::imageops::{self, FilterType};
use image::{GrayImage, RgbaImage};
use serde_json::json;

use crate::error::{CliError, Result};
use crate::{ibnkabed_local as local, ibnkabed_motion as motion, ibnkabed_pixels as px};

fn err(m: impl Into<String>) -> CliError {
    CliError::Other(m.into())
}

/// A rectangle inside a picture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Part {
    x: u32,
    y: u32,
    w: u32,
    h: u32,
}

impl Part {
    /// `x,y,w,h`, cut to the picture.
    fn read(text: &str, flag: &str, (w, h): (u32, u32)) -> Result<Part> {
        let v = motion::numbers(text, 4, flag)?;
        let (x0, y0) = (v[0].max(0.0), v[1].max(0.0));
        let (x1, y1) = ((v[0] + v[2]).min(f64::from(w)), (v[1] + v[3]).min(f64::from(h)));
        if !(x1 - x0 >= 1.0 && y1 - y0 >= 1.0) {
            return Err(err(format!("{flag} {text} is outside the picture ({w}x{h})")));
        }
        Ok(Part { x: x0 as u32, y: y0 as u32, w: (x1 - x0) as u32, h: (y1 - y0) as u32 })
    }

    /// What `mask` holds above `least`.
    fn of(mask: impl Iterator<Item = u8>, width: u32, least: u8) -> Option<Part> {
        let (mut x0, mut y0, mut x1, mut y1) = (u32::MAX, u32::MAX, 0, 0);
        for (i, _) in mask.enumerate().filter(|(_, v)| *v > least) {
            let (x, y) = (i as u32 % width, i as u32 / width);
            (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x), y1.max(y));
        }
        (x0 != u32::MAX).then(|| Part { x: x0, y: y0, w: x1 - x0 + 1, h: y1 - y0 + 1 })
    }

    fn cut(self, img: &RgbaImage) -> RgbaImage {
        imageops::crop_imm(img, self.x, self.y, self.w, self.h).to_image()
    }
}

/// The subject on transparency, trimmed to what it holds (BiRefNet, on this machine)
#[derive(Args)]
pub(crate) struct CutoutArgs {
    /// The picture
    pub(crate) image: PathBuf,
    /// The cut-out (PNG)
    #[arg(long)]
    pub(crate) out: PathBuf,
    /// Cut only inside this box: x,y,w,h
    #[arg(long = "box")]
    pub(crate) within: Option<String>,
    /// Keep the picture's own size
    #[arg(long)]
    pub(crate) no_trim: bool,
}

pub(crate) fn cutout(a: &CutoutArgs, out: &mut dyn Write) -> Result {
    let img = px::open_rgba(&a.image)?;
    let within = match &a.within {
        Some(b) => Part::read(b, "--box", img.dimensions())?,
        None => Part { x: 0, y: 0, w: img.width(), h: img.height() },
    };
    let cut = local::cut_out(&within.cut(&img))?;
    let held = Part::of(cut.pixels().map(|p| p.0[3]), cut.width(), 20).ok_or_else(|| err("no subject was found"))?;
    let held = if a.no_trim { Part { x: 0, y: 0, w: cut.width(), h: cut.height() } } else { held };
    px::save(&held.cut(&cut), &a.out)?;
    writeln!(out, "{}", json!({"ok": true, "out": a.out, "x": within.x + held.x, "y": within.y + held.y, "w": held.w, "h": held.h}))?;
    Ok(())
}

/// Removes what is in a place and continues the surroundings over it (LaMa, on this machine)
#[derive(Args)]
pub(crate) struct EraseArgs {
    /// The picture
    pub(crate) image: PathBuf,
    /// Where to write the result
    #[arg(long)]
    pub(crate) out: PathBuf,
    /// What to erase: x,y,w,h, or a mask picture of the same size (white is erased); repeat for more
    #[arg(long = "region", required = true)]
    pub(crate) regions: Vec<String>,
    /// Grow the place by this many pixels, so no edge of the old thing stays
    #[arg(long, default_value_t = 4)]
    pub(crate) grow: u32,
}

/// The places as one mask (0 or 255).
fn places(regions: &[String], size: (u32, u32)) -> Result<Vec<u8>> {
    let mut hole = vec![0u8; (size.0 * size.1) as usize];
    for r in regions {
        let path = PathBuf::from(r);
        if path.is_file() {
            let mask = px::open_rgba(&path)?;
            if mask.dimensions() != size {
                return Err(err(format!("the mask {r} is {}x{}, the picture {}x{}", mask.width(), mask.height(), size.0, size.1)));
            }
            for (v, p) in hole.iter_mut().zip(mask.pixels()) {
                if p.0[0] >= 128 && p.0[3] >= 128 {
                    *v = 255;
                }
            }
        } else {
            let p = Part::read(r, "--region", size)?;
            for row in hole.chunks_exact_mut(size.0 as usize).skip(p.y as usize).take(p.h as usize) {
                row.iter_mut().skip(p.x as usize).take(p.w as usize).for_each(|v| *v = 255);
            }
        }
    }
    Ok(hole)
}

pub(crate) fn erase(a: &EraseArgs, out: &mut dyn Write) -> Result {
    let img = px::open_rgba(&a.image)?;
    let (w, h) = img.dimensions();
    let hole = px::dilate(&places(&a.regions, (w, h))?, w as usize, h as usize, a.grow.min(200) as usize);
    let b = Part::of(hole.iter().copied(), w, 127).ok_or_else(|| err("the region is empty"))?;
    // The place with as much around it as LaMa needs to see, so it works near the picture's own scale.
    let pad = (b.w.max(b.h) / 2).max(96);
    let (x, y) = (b.x.saturating_sub(pad), b.y.saturating_sub(pad));
    let around = Part { x, y, w: (b.x + b.w + pad).min(w) - x, h: (b.y + b.h + pad).min(h) - y };
    let piece = around.cut(&img);
    let own: Vec<u8> = (0..around.h).flat_map(|j| (0..around.w).map(move |i| ((y + j) * w + x + i) as usize)).filter_map(|i| hole.get(i).copied()).collect();
    let filled = local::fill(&piece, &own)?;
    let laid = px::blend(&piece, &filled, &px::soften(&own, around.w as usize, around.h as usize, 2));
    let mut result = img.clone();
    imageops::replace(&mut result, &laid, i64::from(x), i64::from(y));
    px::save(&result, &a.out)?;
    writeln!(out, "{}", json!({"ok": true, "out": a.out, "box": [b.x, b.y, b.w, b.h]}))?;
    Ok(())
}

/// Outlines a thing from a point on it or a box around it, as a mask (SAM 2.1, on this machine)
#[derive(Args)]
pub(crate) struct SelectArgs {
    /// The picture
    pub(crate) image: PathBuf,
    /// The mask to write (white is selected)
    #[arg(long)]
    pub(crate) out: PathBuf,
    /// A point on the thing, x,y in pixels; repeat for more
    #[arg(long = "point")]
    pub(crate) points: Vec<String>,
    /// A point that is not on the thing; repeat for more
    #[arg(long = "not")]
    pub(crate) nots: Vec<String>,
    /// A box around the thing, x,y,w,h
    #[arg(long = "box", required_unless_present = "points")]
    pub(crate) within: Option<String>,
}

pub(crate) fn select(a: &SelectArgs, out: &mut dyn Write) -> Result {
    let img = px::open_rgba(&a.image)?;
    let mut points = Vec::new();
    for (list, on) in [(&a.points, 1i64), (&a.nots, 0)] {
        for p in list {
            let v = motion::numbers(p, 2, if on == 1 { "--point" } else { "--not" })?;
            points.push(((v[0] as f32, v[1] as f32), on));
        }
    }
    let within = a.within.as_ref().map(|b| Part::read(b, "--box", img.dimensions())).transpose()?;
    let rect = within.map(|p| (p.x as f32, p.y as f32, (p.x + p.w) as f32, (p.y + p.h) as f32));
    let mask = local::outline(&img, &points, rect)?;
    let b = Part::of(mask.iter().copied(), img.width(), 127).ok_or_else(|| err("nothing was found there"))?;
    let pixels = mask.iter().filter(|v| **v > 127).count();
    let picture = GrayImage::from_raw(img.width(), img.height(), mask).ok_or_else(|| err("the mask is not the picture's size"))?;
    px::save(&image::DynamicImage::ImageLuma8(picture).to_rgba8(), &a.out)?;
    writeln!(out, "{}", json!({"ok": true, "out": a.out, "pixels": pixels, "box": [b.x, b.y, b.w, b.h]}))?;
    Ok(())
}

/// Enlarges a picture two or four times (Real-ESRGAN, on this machine)
#[derive(Args)]
pub(crate) struct UpscaleArgs {
    /// The picture
    pub(crate) image: PathBuf,
    /// Where to write the result
    #[arg(long)]
    pub(crate) out: PathBuf,
    /// 2 or 4
    #[arg(long, default_value_t = 2)]
    pub(crate) scale: u32,
    /// The exact size wanted, like 2560x1440
    #[arg(long)]
    pub(crate) to: Option<String>,
}

pub(crate) fn upscale(a: &UpscaleArgs, out: &mut dyn Write) -> Result {
    if ![2, 4].contains(&a.scale) {
        return Err(err("--scale is 2 or 4"));
    }
    let img = px::open_rgba(&a.image)?;
    let mut big = local::upscale_image(&img, a.scale)?;
    if let Some(to) = &a.to {
        let (w, h) = to
            .split_once(['x', 'X'])
            .and_then(|(w, h)| Some((w.trim().parse::<u32>().ok()?, h.trim().parse::<u32>().ok()?)))
            .filter(|(w, h)| (1..=30_000).contains(w) && (1..=30_000).contains(h))
            .ok_or_else(|| err(format!("--to {to}: a size like 2560x1440")))?;
        big = imageops::resize(&big, w, h, FilterType::Lanczos3);
    }
    px::save(&big, &a.out)?;
    writeln!(out, "{}", json!({"ok": true, "out": a.out, "size": [big.width(), big.height()]}))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_box_is_cut_to_the_picture() {
        assert_eq!(Part::read("-5,10,20,500", "--box", (100, 80)).unwrap(), Part { x: 0, y: 10, w: 15, h: 70 });
        assert!(Part::read("200,0,10,10", "--box", (100, 80)).is_err());
        assert!(Part::read("1,2,3", "--box", (100, 80)).is_err());
    }

    #[test]
    fn regions_become_one_mask() {
        let m = places(&["1,1,2,1".into(), "4,0,1,2".into()], (5, 2)).unwrap();
        assert_eq!(m, [0, 0, 0, 0, 255, 0, 255, 255, 0, 255]);
        assert_eq!(Part::of(m.iter().copied(), 5, 127), Some(Part { x: 1, y: 0, w: 4, h: 2 }));
        assert_eq!(Part::of([0u8; 4].into_iter(), 2, 0), None);
    }
}
