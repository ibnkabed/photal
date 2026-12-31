//! IbnKabed build: `photal-cli look`, one picture that shows a whole piece of work, to judge it by eye. A model
//! sees a picture scaled to about 1500 px, so this makes that one picture itself: a file as it is, a part of it at full
//! size, several files side by side with their names' order, or the frames of a video at even times or asked ones.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use clap::Args;
use image::imageops::{self, FilterType};
use image::{Rgba, RgbaImage};
use photal_automation::files;
use serde_json::{Value, json};

use crate::error::{CliError, Result};
use crate::{ibnkabed_cinema as cinema, ibnkabed_motion as motion, ibnkabed_pixels as px};

const VIDEO: [&str; 7] = ["mp4", "mov", "mkv", "webm", "avi", "m4v", "gif"];
const GAP: u32 = 12;
const MAX_CELLS: usize = 36;

/// One small picture of what a window should see: a file's preview, several side by side, or a video's frames (IbnKabed build)
///
/// Cells run left to right, then down, in the order of the JSON line's `cells`.
#[derive(Args)]
pub(crate) struct LookArgs {
    /// Pictures, documents (PSD, .pcraft, PDF, …) or one video
    #[arg(required = true)]
    pub(crate) files: Vec<PathBuf>,
    /// The picture to write (.png or .jpg)
    #[arg(long)]
    pub(crate) out: PathBuf,
    /// The result's longest side
    #[arg(long, default_value_t = 1500, value_parser = clap::value_parser!(u32).range(200..=6000))]
    pub(crate) max: u32,
    /// Only this part, `x,y,w,h` in the file's pixels (one picture), never scaled up
    #[arg(long, value_name = "X,Y,W,H")]
    pub(crate) region: Option<String>,
    /// A video's frames, spread evenly
    #[arg(long, default_value_t = 9, value_parser = clap::value_parser!(u32).range(1..=36))]
    pub(crate) frames: u32,
    /// The seconds to show instead, separated by commas (0.5,3,7.25)
    #[arg(long, value_name = "SECONDS")]
    pub(crate) at: Option<String>,
}

fn other(msg: impl Into<String>) -> CliError {
    CliError::Other(msg.into())
}

fn is_video(path: &Path) -> bool {
    path.extension().is_some_and(|e| VIDEO.iter().any(|v| e.eq_ignore_ascii_case(v)))
}

/// Transparency shown as a checkerboard, as an editor shows it, so a cut-out's edge can be judged.
fn on_checks(img: &RgbaImage) -> RgbaImage {
    let mut out = img.clone();
    for (x, y, p) in out.enumerate_pixels_mut() {
        let a = u32::from(p.0[3]);
        if a < 255 {
            let ground = if (x / 12 + y / 12) % 2 == 0 { 255 } else { 204 };
            for c in &mut p.0[..3] {
                *c = ((u32::from(*c) * a + ground * (255 - a) + 127) / 255) as u8;
            }
            p.0[3] = 255;
        }
    }
    out
}

fn open(path: &Path) -> Result<RgbaImage> {
    if let Ok(img) = px::open_rgba(path) {
        return Ok(img);
    }
    // Anything the program itself opens: flattened by it to a picture first.
    let opened = files::open_with_options(path, &photal_io::ImportOptions::default())?;
    let flat = std::env::temp_dir().join(format!("photal-look-{}.png", std::process::id()));
    let saved = files::save(&opened.document, &flat, Some("png"), &photal_io::ExportOptions::default(), None);
    let img = saved.map_err(CliError::from).and_then(|_| px::open_rgba(&flat));
    let _ = std::fs::remove_file(&flat);
    img
}

fn frame(path: &Path, at: f64) -> Result<RgbaImage> {
    let exe = std::env::var_os("PHOTAL_FFMPEG").unwrap_or_else(|| "ffmpeg".into());
    let got = Command::new(exe)
        .args(["-hide_banner", "-loglevel", "error", "-ss", &format!("{at:.3}"), "-i"])
        .arg(path)
        .args(["-frames:v", "1", "-f", "image2pipe", "-c:v", "png", "-"])
        .stdin(Stdio::null())
        .output()
        .map_err(|e| crate::ibnkabed_cinema::not_started("FFmpeg", &e))?;
    if got.stdout.is_empty() {
        return Err(other(format!("{} has no frame at {at:.2} s {}", path.display(), String::from_utf8_lossy(&got.stderr).trim())));
    }
    px::decode_rgba(&got.stdout)
}

/// Even times inside a clip, never its very ends (a fade's black).
fn spread(seconds: f64, n: u32) -> Vec<f64> {
    (0..n).map(|i| seconds * (f64::from(i) + 0.5) / f64::from(n)).collect()
}

/// Columns for `n` cells of the shape `aspect` that keep them largest on a sheet no longer than wide by much.
fn columns(n: u32, aspect: f64) -> u32 {
    (1..=n)
        .max_by(|&a, &b| {
            let cell = |c: u32| (1.0 / f64::from(c)).min(aspect / f64::from(n.div_ceil(c)));
            cell(a).total_cmp(&cell(b)).then(b.cmp(&a))
        })
        .unwrap_or(1)
}

fn within(img: &RgbaImage, w: u32, h: u32) -> RgbaImage {
    let k = (f64::from(w) / f64::from(img.width())).min(f64::from(h) / f64::from(img.height())).min(1.0);
    if k >= 1.0 {
        return img.clone();
    }
    let side = |v: u32| ((f64::from(v) * k).round() as u32).max(1);
    imageops::resize(img, side(img.width()), side(img.height()), FilterType::Lanczos3)
}

fn sheet(cells: &[RgbaImage], max: u32) -> RgbaImage {
    if let [one] = cells {
        return on_checks(&within(one, max, max));
    }
    let n = cells.len() as u32;
    let aspect = cells.iter().map(|c| f64::from(c.width()) / f64::from(c.height())).sum::<f64>() / f64::from(n.max(1));
    let cols = columns(n, aspect);
    let rows = n.div_ceil(cols);
    let cw = ((max - GAP * (cols - 1)) / cols).min(((f64::from((max - GAP * (rows - 1)) / rows)) * aspect) as u32).max(1);
    let ch = ((f64::from(cw) / aspect).round() as u32).max(1);
    let mut out = RgbaImage::from_pixel(cols * cw + GAP * (cols - 1), rows * ch + GAP * (rows - 1), Rgba([60, 60, 60, 255]));
    for (i, cell) in cells.iter().enumerate() {
        let i = i as u32;
        let small = on_checks(&within(cell, cw, ch));
        let (x, y) = ((i % cols) * (cw + GAP) + (cw - small.width()) / 2, (i / cols) * (ch + GAP) + (ch - small.height()) / 2);
        imageops::replace(&mut out, &small, i64::from(x), i64::from(y));
    }
    out
}

pub(crate) fn look(a: &LookArgs, out: &mut dyn Write) -> Result {
    if a.files.len() > MAX_CELLS {
        return Err(other(format!("{MAX_CELLS} files at most in one look")));
    }
    if let Some(same) = a.files.iter().find(|f| photal_engine::file_cmds::same_file(f, &a.out)) {
        return Err(other(format!("--out is {} itself", same.display())));
    }
    let mut cells = Vec::new();
    let mut named: Vec<Value> = Vec::new();
    for file in &a.files {
        if is_video(file) {
            let clip = cinema::probe(file)?;
            let times = match &a.at {
                Some(list) => motion::numbers(list, list.split(',').count(), "--at")?,
                None => spread(clip.seconds, a.frames),
            };
            for t in times {
                if cells.len() >= MAX_CELLS {
                    return Err(other(format!("{MAX_CELLS} frames at most in one look")));
                }
                cells.push(frame(file, t)?);
                named.push(json!({"file": file.display().to_string(), "second": (t * 1000.0).round() / 1000.0, "size": [clip.width, clip.height]}));
            }
        } else {
            let img = open(file)?;
            named.push(json!({"file": file.display().to_string(), "size": [img.width(), img.height()]}));
            cells.push(img);
        }
    }
    if let Some(r) = &a.region {
        let v = motion::numbers(r, 4, "--region")?;
        let [img] = cells.as_mut_slice() else { return Err(other("--region looks into one picture")) };
        let (x, y) = (v[0].max(0.0) as u32, v[1].max(0.0) as u32);
        if x >= img.width() || y >= img.height() || v[2] < 1.0 || v[3] < 1.0 {
            return Err(other(format!("--region {r} is outside the picture ({}x{})", img.width(), img.height())));
        }
        let (w, h) = ((v[2] as u32).min(img.width() - x), (v[3] as u32).min(img.height() - y));
        *img = imageops::crop_imm(img, x, y, w, h).to_image();
    }
    let made = sheet(&cells, a.max);
    if let Some(dir) = a.out.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(dir)?;
    }
    px::save(&made, &a.out)?;
    writeln!(out, "{}", json!({"ok": true, "out": a.out.display().to_string(), "size": [made.width(), made.height()], "cells": named}))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sheet_keeps_its_cells_large_and_its_size_bounded() {
        // Two columns by five rows give a cell 0.356 of the sheet wide, three by three only 0.333.
        assert_eq!(columns(9, 16.0 / 9.0), 2);
        assert_eq!(columns(2, 16.0 / 9.0), 1);
        assert_eq!(columns(3, 9.0 / 16.0), 3);
        let cells = vec![RgbaImage::from_pixel(1920, 1080, Rgba([1, 2, 3, 255])); 9];
        let s = sheet(&cells, 1500);
        assert!(s.width() <= 1500 && s.height() <= 1500 && s.height() > 1450, "{:?}", s.dimensions());
    }

    #[test]
    fn one_small_picture_stays_as_it_is_and_transparency_shows() {
        let s = sheet(&[RgbaImage::from_pixel(40, 30, Rgba([0, 0, 0, 0]))], 1500);
        assert_eq!(s.dimensions(), (40, 30));
        assert_eq!(s.get_pixel(0, 0).0, [255, 255, 255, 255]);
        assert_eq!(s.get_pixel(12, 0).0, [204, 204, 204, 255]);
    }

    #[test]
    fn times_are_even_and_inside_the_clip() {
        assert_eq!(spread(9.0, 3), [1.5, 4.5, 7.5]);
        assert!(is_video(Path::new("a.MP4")) && !is_video(Path::new("a.png")));
    }
}
