//! IbnKabed build: `photal-cli move`, a smooth camera move over a still,
//! replacing FFmpeg's zoompan (which steps by whole pixels and shimmers on slow moves). Also the camera and the H.264
//! writer that `animate` (living stills) shares.
//!
//! The still is fitted once (Lanczos) to the output size grown by the move's margin, then every frame is sampled from it
//! with Catmull-Rom weights at sub-pixel positions, so the view glides with no jitter and the picture is never scaled down
//! by more than the margin. A push or pull zooms geometrically (even speed to the eye), eased in and out by default. The
//! frames go to FFmpeg as raw RGB and come out 1920×1080 H.264 (BT.709, tagged), the source's colours untouched.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};

use clap::{Args, ValueEnum};
use image::RgbaImage;
use image::imageops::{self, FilterType};
use rayon::prelude::{IndexedParallelIterator, ParallelIterator, ParallelSliceMut};
use serde_json::json;

use crate::error::{CliError, Result};
use crate::ibnkabed_pixels as px;

/// A camera move over the still.
#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
pub(crate) enum MoveKind {
    /// No move: the still as it is
    None,
    /// Slowly closer
    Push,
    /// Slowly farther
    Pull,
    /// The view travels left
    Left,
    /// The view travels right
    Right,
}

impl MoveKind {
    pub(crate) fn name(self) -> &'static str {
        match self {
            MoveKind::None => "none",
            MoveKind::Push => "push",
            MoveKind::Pull => "pull",
            MoveKind::Left => "left",
            MoveKind::Right => "right",
        }
    }
}

/// How the move starts and ends.
#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
pub(crate) enum Ease {
    /// Even speed
    Linear,
    /// Starts and ends gently
    InOut,
    /// Starts gently
    In,
    /// Ends gently
    Out,
}

impl Ease {
    pub(crate) fn at(self, t: f64) -> f64 {
        let t = t.clamp(0.0, 1.0);
        match self {
            Ease::Linear => t,
            Ease::InOut => (1.0 - (std::f64::consts::PI * t).cos()) / 2.0,
            Ease::In => 1.0 - (std::f64::consts::FRAC_PI_2 * t).cos(),
            Ease::Out => (std::f64::consts::FRAC_PI_2 * t).sin(),
        }
    }
}

/// The clip's size, length and camera, shared by `move` and `animate`.
#[derive(Args, Clone)]
pub(crate) struct ClipArgs {
    #[arg(long, default_value_t = 6.0)]
    pub(crate) seconds: f64,
    #[arg(long, default_value_t = 30)]
    pub(crate) fps: u32,
    #[arg(long, default_value_t = 1920)]
    pub(crate) width: u32,
    #[arg(long, default_value_t = 1080)]
    pub(crate) height: u32,
    /// How far the camera travels: a push or pull ends this much closer (0.08 = 8%), a pan crosses this share of the width
    #[arg(long, default_value_t = 0.08)]
    pub(crate) amount: f64,
    #[arg(long, value_enum, default_value_t = Ease::InOut)]
    pub(crate) ease: Ease,
    /// Where a push aims and how a picture of another shape is cropped: x,y as shares of the picture (0.5,0.5 = the middle)
    #[arg(long, default_value = "0.5,0.5")]
    pub(crate) focus: String,
    /// H.264 quality (lower is better; 16 is near lossless to the eye)
    #[arg(long, default_value_t = 16)]
    pub(crate) crf: u32,
}

impl ClipArgs {
    pub(crate) fn frames(&self) -> u32 {
        ((self.seconds.max(0.2) * f64::from(self.fps.max(1))).round() as u32).max(2)
    }

    pub(crate) fn focus(&self) -> Result<(f64, f64)> {
        let v = numbers(&self.focus, 2, "--focus")?;
        Ok((v[0].clamp(0.0, 1.0), v[1].clamp(0.0, 1.0)))
    }

    pub(crate) fn size(&self) -> Result<(u32, u32)> {
        if self.width < 16 || self.height < 16 || self.width % 2 == 1 || self.height % 2 == 1 {
            return Err(CliError::Other("--width and --height must be even and at least 16 (H.264)".into()));
        }
        Ok((self.width, self.height))
    }
}

/// A smooth camera move over a still, written as H.264
#[derive(Args)]
pub(crate) struct MoveArgs {
    /// The still
    #[arg(long = "in")]
    pub(crate) input: PathBuf,
    /// The clip (.mp4)
    #[arg(long)]
    pub(crate) out: PathBuf,
    #[arg(long, value_enum)]
    pub(crate) kind: MoveKind,
    #[command(flatten)]
    pub(crate) clip: ClipArgs,
}

pub(crate) fn numbers(s: &str, n: usize, flag: &str) -> Result<Vec<f64>> {
    let v: Vec<f64> = s.split(',').map(|p| p.trim().parse::<f64>()).collect::<std::result::Result<_, _>>().map_err(|_| bad(flag, s, n))?;
    if v.len() != n || v.iter().any(|x| !x.is_finite()) {
        return Err(bad(flag, s, n));
    }
    Ok(v)
}

fn bad(flag: &str, s: &str, n: usize) -> CliError {
    CliError::Other(format!("{flag} takes {n} numbers separated by commas, not `{s}`"))
}

/// `img` scaled to cover `w`×`h` and cropped around `focus`.
pub(crate) fn cover(img: &RgbaImage, w: u32, h: u32, focus: (f64, f64), filter: FilterType) -> RgbaImage {
    let (iw, ih) = (f64::from(img.width().max(1)), f64::from(img.height().max(1)));
    let s = (f64::from(w) / iw).max(f64::from(h) / ih);
    let (sw, sh) = (((iw * s).round() as u32).max(w), ((ih * s).round() as u32).max(h));
    let big = if (sw, sh) == img.dimensions() { img.clone() } else { imageops::resize(img, sw, sh, filter) };
    let (ox, oy) = ((f64::from(sw - w) * focus.0).round() as u32, (f64::from(sh - h) * focus.1).round() as u32);
    imageops::crop_imm(&big, ox, oy, w, h).to_image()
}

/// The camera: which part of the work picture each frame shows.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Camera {
    pub(crate) kind: MoveKind,
    pub(crate) amount: f64,
    pub(crate) ease: Ease,
    pub(crate) focus: (f64, f64),
}

impl Camera {
    /// The margin the work picture needs beyond the output.
    pub(crate) fn margin(&self) -> f64 {
        if self.kind == MoveKind::None { 1.0 } else { 1.0 + self.amount.clamp(0.0, 1.0) }
    }

    /// The work picture's size for an output of `w`×`h`, even so the view of a pan is whole pixels wide.
    pub(crate) fn work_size(&self, w: u32, h: u32) -> (u32, u32) {
        let m = self.margin();
        ((f64::from(w) * m).round() as u32, (f64::from(h) * m).round() as u32)
    }

    /// The view at `t` (0..1) as (left, top, width, height) in the work picture's pixels.
    pub(crate) fn view(&self, work: (u32, u32), t: f64) -> (f64, f64, f64, f64) {
        let (ww, wh) = (f64::from(work.0), f64::from(work.1));
        let m = self.margin();
        let e = self.ease.at(t);
        let z = match self.kind {
            MoveKind::None => 1.0,
            MoveKind::Push => m.powf(e),
            MoveKind::Pull => m.powf(1.0 - e),
            MoveKind::Left | MoveKind::Right => m,
        };
        let (vw, vh) = (ww / z, wh / z);
        let centred = |f: f64, full: f64, v: f64| (f * full - v / 2.0).clamp(0.0, full - v);
        let x0 = match self.kind {
            MoveKind::Left => (ww - vw) * (1.0 - e),
            MoveKind::Right => (ww - vw) * e,
            _ => centred(self.focus.0, ww, vw),
        };
        (x0, centred(self.focus.1, wh, vh), vw, vh)
    }
}

/// Catmull-Rom weights for the four pixels around `p` (pixel centres at whole numbers).
fn taps(p: f64, len: u32) -> ([usize; 4], [f32; 4]) {
    let i = p.floor();
    let f = p - i;
    let w = [((-0.5 * f + 1.0) * f - 0.5) * f, (1.5 * f - 2.5) * f * f + 1.0, ((-1.5 * f + 2.0) * f + 0.5) * f, (0.5 * f - 0.5) * f * f];
    let last = i64::from(len.max(1)) - 1;
    let at = |k: i64| (i as i64 + k).clamp(0, last) as usize;
    ([at(-1), at(0), at(1), at(2)], [w[0] as f32, w[1] as f32, w[2] as f32, w[3] as f32])
}

/// The view of `work` at `t`, sampled to `w`×`h` RGB.
pub(crate) fn shoot(work: &RgbaImage, cam: &Camera, t: f64, w: u32, h: u32) -> Vec<u8> {
    sample(work, cam.view(work.dimensions(), t), w, h)
}

/// Any `view` (left, top, width, height) of `work`, sampled to `w`×`h` RGB.
pub(crate) fn sample(work: &RgbaImage, view: (f64, f64, f64, f64), w: u32, h: u32) -> Vec<u8> {
    let (x0, y0, vw, vh) = view;
    let (kx, ky) = (vw / f64::from(w), vh / f64::from(h));
    let cols: Vec<_> = (0..w).map(|x| taps(x0 + (f64::from(x) + 0.5) * kx - 0.5, work.width())).collect();
    let rows: Vec<_> = (0..h).map(|y| taps(y0 + (f64::from(y) + 0.5) * ky - 0.5, work.height())).collect();
    let (sw, src) = (work.width() as usize, work.as_raw());
    let mut out = vec![0u8; (w * h * 3) as usize];
    out.par_chunks_mut((w * 3) as usize).enumerate().for_each(|(y, line)| {
        let (ri, rw) = rows[y];
        for (x, o) in line.as_chunks_mut::<3>().0.iter_mut().enumerate() {
            let (ci, cw) = cols[x];
            let mut acc = [0.0f32; 3];
            for (r, &wr) in ri.iter().zip(&rw) {
                for (c, &wc) in ci.iter().zip(&cw) {
                    let k = (r * sw + c) * 4;
                    let wt = wr * wc;
                    acc[0] += f32::from(src[k]) * wt;
                    acc[1] += f32::from(src[k + 1]) * wt;
                    acc[2] += f32::from(src[k + 2]) * wt;
                }
            }
            for (o, a) in o.iter_mut().zip(acc) {
                *o = a.round().clamp(0.0, 255.0) as u8;
            }
        }
    });
    out
}

/// Whether FFmpeg can encode H.264 on the Intel card here (Quick Sync), tried once per run on a tiny picture.
/// `PHOTAL_VIDEO_ENCODER=cpu` keeps libx264; `qsv` insists on the card.
pub(crate) fn gpu_encoder(exe: &std::ffi::OsStr) -> bool {
    static GPU: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *GPU.get_or_init(|| match std::env::var("PHOTAL_VIDEO_ENCODER").ok().as_deref() {
        Some("cpu") => false,
        Some("qsv") => true,
        _ => Command::new(exe)
            .args(["-hide_banner", "-loglevel", "error", "-f", "lavfi", "-i", "color=black:s=256x256:d=0.1", "-frames:v", "2"])
            .args(["-vf", "format=nv12", "-c:v", "h264_qsv", "-f", "null", "-"])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .map(|s| s.success())
            .unwrap_or(false),
    })
}

pub(crate) fn rgb(img: &RgbaImage) -> Vec<u8> {
    img.pixels().flat_map(|p| [p.0[0], p.0[1], p.0[2]]).collect()
}

/// FFmpeg reading raw RGB frames on its input and writing H.264 (`PHOTAL_FFMPEG`, else `ffmpeg` on the path).
pub(crate) struct Encoder {
    child: Child,
    stdin: Option<ChildStdin>,
}

impl Encoder {
    pub(crate) fn start(out: &Path, size: (u32, u32), fps: u32, crf: u32) -> Result<Encoder> {
        Self::start_at(out, size, &fps.to_string(), crf, &[])
    }

    /// `fps` as FFmpeg reads it, so a rate like 23.976 is kept; `more` goes before the output.
    pub(crate) fn start_at(out: &Path, size: (u32, u32), fps: &str, crf: u32, more: &[&str]) -> Result<Encoder> {
        if let Some(dir) = out.parent()
            && !dir.as_os_str().is_empty()
        {
            std::fs::create_dir_all(dir)?;
        }
        let exe = std::env::var_os("PHOTAL_FFMPEG").unwrap_or_else(|| "ffmpeg".into());
        let gpu = gpu_encoder(&exe);
        // The Intel card's Quick Sync encoder by default: measured on
        // an 8.2 s Sunrise shot, 2.4 s against libx264 slow's 5.1 s, SSIM 0.986 between the two. libx264 only when the
        // card cannot encode, or when PHOTAL_VIDEO_ENCODER=cpu asks for it.
        let (codec, quality, format): (&[&str], [String; 2], &str) = if gpu {
            (&["-c:v", "h264_qsv", "-preset", "veryslow"], ["-global_quality".into(), crf.to_string()], "nv12")
        } else {
            (&["-c:v", "libx264", "-preset", "slow"], ["-crf".into(), crf.to_string()], "yuv420p")
        };
        let mut child = Command::new(&exe)
            .args(["-hide_banner", "-loglevel", "error", "-y", "-f", "rawvideo", "-pix_fmt", "rgb24", "-s"])
            .arg(format!("{}x{}", size.0, size.1))
            .args(["-r", fps, "-i", "-", "-an"])
            .args(codec)
            .args(&quality)
            .args(["-vf", &format!("scale=out_color_matrix=bt709:out_range=tv:flags=accurate_rnd+full_chroma_int,format={format},setparams=color_primaries=bt709:color_trc=bt709:colorspace=bt709:range=tv")])
            .args(["-colorspace", "bt709", "-color_primaries", "bt709", "-color_trc", "bt709", "-color_range", "tv", "-movflags", "+faststart"])
            .args(more)
            .arg(out)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| crate::ibnkabed_cinema::not_started("FFmpeg", &e))?;
        let stdin = child.stdin.take();
        Ok(Encoder { child, stdin })
    }

    pub(crate) fn frame(&mut self, rgb: &[u8]) -> Result {
        let pipe = self.stdin.as_mut().ok_or_else(|| CliError::Other("FFmpeg's input is closed".into()))?;
        pipe.write_all(rgb).map_err(|e| CliError::Other(format!("FFmpeg stopped reading frames: {e}")))
    }

    pub(crate) fn finish(mut self) -> Result {
        drop(self.stdin.take());
        let out = self.child.wait_with_output()?;
        if out.status.success() { Ok(()) } else { Err(CliError::Other(format!("FFmpeg failed: {}", String::from_utf8_lossy(&out.stderr).trim()))) }
    }
}

pub(crate) fn camera(kind: MoveKind, clip: &ClipArgs) -> Result<Camera> {
    if !(0.0..=0.5).contains(&clip.amount) {
        return Err(CliError::Other("--amount is a share between 0 and 0.5".into()));
    }
    Ok(Camera { kind, amount: clip.amount, ease: clip.ease, focus: clip.focus()? })
}

pub(crate) fn run_move(a: &MoveArgs, out: &mut dyn Write) -> Result {
    let (w, h) = a.clip.size()?;
    let cam = camera(a.kind, &a.clip)?;
    let src = px::open_rgba(&a.input)?;
    let (ww, wh) = cam.work_size(w, h);
    let work = cover(&src, ww, wh, cam.focus, FilterType::Lanczos3);
    let n = a.clip.frames();
    let mut enc = Encoder::start(&a.out, (w, h), a.clip.fps, a.clip.crf)?;
    for i in 0..n {
        let t = f64::from(i) / f64::from(n - 1);
        let frame = if cam.kind == MoveKind::None { rgb(&work) } else { shoot(&work, &cam, t, w, h) };
        enc.frame(&frame)?;
    }
    enc.finish()?;
    writeln!(
        out,
        "{}",
        json!({"ok": true, "out": a.out, "kind": a.kind.name(), "frames": n, "fps": a.clip.fps, "seconds": f64::from(n) / f64::from(a.clip.fps.max(1)),
               "width": w, "height": h, "amount": a.clip.amount, "ease": format!("{:?}", a.clip.ease).to_lowercase()})
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use image::{Rgba, RgbaImage};

    use super::{Camera, Ease, MoveKind, cover, rgb, shoot, taps};

    fn cam(kind: MoveKind) -> Camera {
        Camera { kind, amount: 0.1, ease: Ease::InOut, focus: (0.5, 0.5) }
    }

    fn noise(w: u32, h: u32) -> RgbaImage {
        RgbaImage::from_fn(w, h, |x, y| {
            let v = (x.wrapping_mul(2_654_435_761) ^ y.wrapping_mul(40_503)).wrapping_mul(2_246_822_519) >> 24;
            Rgba([v as u8, (v * 3) as u8, (255 - v) as u8, 255])
        })
    }

    #[test]
    fn easing_starts_at_0_ends_at_1_and_never_goes_back() {
        for e in [Ease::Linear, Ease::InOut, Ease::In, Ease::Out] {
            assert!(e.at(0.0).abs() < 1e-9 && (e.at(1.0) - 1.0).abs() < 1e-9);
            let v: Vec<f64> = (0..=100).map(|i| e.at(f64::from(i) / 100.0)).collect();
            assert!(v.windows(2).all(|p| p[1] >= p[0]), "{e:?}");
        }
        // In-out starts gently: its first step is far smaller than linear's.
        assert!(Ease::InOut.at(0.01) < 0.01 / 10.0);
    }

    #[test]
    fn catmull_rom_at_a_whole_pixel_is_that_pixel() {
        let (i, w) = taps(5.0, 10);
        assert_eq!(i[1], 5);
        assert!((w[1] - 1.0).abs() < 1e-6 && w[0].abs() < 1e-6 && w[2].abs() < 1e-6 && w[3].abs() < 1e-6);
    }

    #[test]
    fn a_still_shot_is_the_source_exactly() {
        let img = noise(64, 36);
        let c = Camera { kind: MoveKind::None, ..cam(MoveKind::None) };
        assert_eq!(shoot(&img, &c, 0.5, 64, 36), rgb(&img));
    }

    #[test]
    fn a_push_ends_on_the_middle_at_full_size_and_moves_by_sub_pixels() {
        let c = cam(MoveKind::Push);
        let work = c.work_size(100, 50);
        assert_eq!(work, (110, 55));
        let (x0, y0, vw, vh) = c.view(work, 0.0);
        assert!(x0.abs() < 1e-9 && y0.abs() < 1e-9 && (vw - 110.0).abs() < 1e-9 && (vh - 55.0).abs() < 1e-9);
        let (x1, _, vw1, _) = c.view(work, 1.0);
        assert!((vw1 - 100.0).abs() < 1e-9 && (x1 - 5.0).abs() < 1e-9);
        // 180 frames: every step of the view's edge is a fraction of a pixel and none goes backwards.
        let xs: Vec<f64> = (0..180).map(|i| c.view(work, f64::from(i) / 179.0).0).collect();
        assert!(xs.windows(2).all(|p| p[1] >= p[0] && p[1] - p[0] < 0.2));
    }

    #[test]
    fn a_pull_is_a_push_backwards_and_pans_cross_the_margin() {
        let (p, q) = (cam(MoveKind::Push), cam(MoveKind::Pull));
        let work = p.work_size(100, 50);
        let (a, b) = (p.view(work, 0.3), q.view(work, 0.7));
        assert!((a.0 - b.0).abs() < 1e-9 && (a.2 - b.2).abs() < 1e-9 && (a.3 - b.3).abs() < 1e-9);
        let (l0, l1) = (cam(MoveKind::Left).view(work, 0.0).0, cam(MoveKind::Left).view(work, 1.0).0);
        let (r0, r1) = (cam(MoveKind::Right).view(work, 0.0).0, cam(MoveKind::Right).view(work, 1.0).0);
        assert!((l0 - 10.0).abs() < 1e-9 && l1.abs() < 1e-9, "left travels left");
        assert!(r0.abs() < 1e-9 && (r1 - 10.0).abs() < 1e-9, "right travels right");
        assert!((cam(MoveKind::Left).view(work, 0.5).2 - 100.0).abs() < 1e-9, "a pan is at full size");
    }

    #[test]
    fn the_end_of_a_push_shows_the_middle_of_the_work_picture_unscaled() {
        let c = Camera { kind: MoveKind::Push, amount: 0.2, ease: Ease::Linear, focus: (0.5, 0.5) };
        let work = noise(120, 60);
        let end = shoot(&work, &c, 1.0, 100, 50);
        let middle = image::imageops::crop_imm(&work, 10, 5, 100, 50).to_image();
        assert_eq!(end, rgb(&middle));
    }

    #[test]
    fn cover_crops_around_the_focus() {
        let img = noise(200, 100);
        let filter = image::imageops::FilterType::Triangle;
        let whole = image::imageops::resize(&img, 100, 50, filter);
        for (focus, left) in [(0.0, 0), (0.5, 25), (1.0, 50)] {
            let out = cover(&img, 50, 50, (focus, 0.5), filter);
            assert_eq!(out, image::imageops::crop_imm(&whole, left, 0, 50, 50).to_image(), "focus {focus}");
        }
    }
}
