//! IbnKabed build: `photal-cli cinema` turns a short phone clip into a cinematic shot (picture only; the sound is left out).
//!
//! In order: the hand's shake is taken out (FFmpeg's vid.stab, two passes, measured on the source's own frames before they are
//! retimed), the clip is retimed to 24 frames a second (a phone's 30 played 1.25 times slower), then every frame gets a slow
//! push in (Catmull-Rom at sub-pixel steps, so it glides), the look from a .cube LUT (tetrahedral, as FFmpeg's `lut3d`), a
//! vignette (FFmpeg's natural `cos⁴` at `angle=PI/5`, dithered), a temporal film grain (Gaussian, `noise alls=5 allf=t`), a
//! fade in from black and out to it. The frames go out as H.264 (`ibnkabed_motion::Encoder`), 24 fps, faststart.

use std::ffi::OsString;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use clap::Args;
use rayon::prelude::{IndexedParallelIterator, IntoParallelIterator, ParallelIterator, ParallelSliceMut};
use serde_json::{Value, json};

use crate::error::{CliError, Result};
use crate::ibnkabed_motion::{Encoder, gpu_encoder};

/// The output's frame rate: cinema's.
pub(crate) const FPS: u32 = 24;
/// FFmpeg's `vignette` default `angle=PI/5`.
const VIGNETTE_ANGLE: f64 = std::f64::consts::PI / 5.0;

/// Make a short phone clip cinematic: stabilise, 24 fps, slow push in, LUT look, vignette, grain, fades
#[derive(Args)]
pub(crate) struct CinemaArgs {
    /// The clip (any FFmpeg reads; a phone's rotation is applied)
    pub(crate) input: PathBuf,
    /// The cinematic clip (.mp4, picture only)
    pub(crate) output: PathBuf,
    /// The look: a .cube 3D LUT; none keeps the clip's colours
    #[arg(long)]
    pub(crate) lut: Option<PathBuf>,
    /// How much longer the clip plays: 1.25 turns a phone's 30 fps into 24 with no new frames
    #[arg(long, default_value_t = 1.25)]
    pub(crate) slow: f64,
    /// The share the picture grows over the whole clip (0.06 = 6%)
    #[arg(long, default_value_t = 0.06)]
    pub(crate) push: f64,
    /// Film grain strength (FFmpeg's `noise alls`), 0 for none
    #[arg(long, default_value_t = 5)]
    pub(crate) grain: u32,
    /// Keep the hand's shake
    #[arg(long)]
    pub(crate) no_stabilise: bool,
    /// No vignette
    #[arg(long)]
    pub(crate) no_vignette: bool,
    /// Seconds of the fade in from black
    #[arg(long, default_value_t = 1.2)]
    pub(crate) fade_in: f64,
    /// Seconds of the fade out to black
    #[arg(long, default_value_t = 1.5)]
    pub(crate) fade_out: f64,
    /// H.264 quality (lower is better)
    #[arg(long, default_value_t = 18)]
    pub(crate) crf: u32,
}

// ---------------------------------------------------------------- FFmpeg and the clip

/// `name` (ffmpeg or ffprobe): what `var` names, else the one beside this program, where Homebrew and MacPorts put it (an app
/// started from the Dock has a short path), or on the path.
fn tool(var: &str, name: &str) -> OsString {
    if let Some(p) = std::env::var_os(var).filter(|p| !p.is_empty()) {
        return p;
    }
    let file = format!("{name}{}", std::env::consts::EXE_SUFFIX);
    let own = std::env::current_exe().ok().and_then(|e| e.parent().map(Path::to_path_buf));
    let known = own.into_iter().chain(["/opt/homebrew/bin", "/usr/local/bin", "/opt/local/bin"].map(PathBuf::from));
    known.map(|d| d.join(&file)).find(|p| p.is_file()).map_or_else(|| name.into(), PathBuf::into_os_string)
}

pub(crate) fn ffmpeg() -> OsString {
    tool("PHOTAL_FFMPEG", "ffmpeg")
}

/// `PHOTAL_FFPROBE`, else the ffprobe beside `PHOTAL_FFMPEG`, else as `ffmpeg` is found.
pub(crate) fn ffprobe() -> OsString {
    if std::env::var_os("PHOTAL_FFPROBE").is_none()
        && let Some(f) = std::env::var_os("PHOTAL_FFMPEG").map(PathBuf::from)
    {
        let probe = f.with_file_name(format!("ffprobe{}", std::env::consts::EXE_SUFFIX));
        if probe.is_file() {
            return probe.into_os_string();
        }
    }
    tool("PHOTAL_FFPROBE", "ffprobe")
}

/// Why `what` did not start: when it is missing, where to get it.
pub(crate) fn not_started(what: &str, e: &std::io::Error) -> CliError {
    CliError::Other(if e.kind() == std::io::ErrorKind::NotFound {
        "this needs FFmpeg, which is not on this machine: install it from https://ffmpeg.org/download.html (or set PHOTAL_FFMPEG to its path)".into()
    } else {
        format!("could not start {what}: {e}")
    })
}

pub(crate) fn run(cmd: &mut Command, what: &str) -> Result<Vec<u8>> {
    let out = cmd.stdin(Stdio::null()).output().map_err(|e| not_started(what, &e))?;
    if out.status.success() {
        Ok(out.stdout)
    } else {
        let tail: String = String::from_utf8_lossy(&out.stderr).trim().chars().rev().take(1500).collect::<Vec<_>>().into_iter().rev().collect();
        Err(CliError::Other(format!("{what} failed: {tail}")))
    }
}

/// What the clip is, as it plays (a phone's rotation applied).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Clip {
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) fps: f64,
    pub(crate) seconds: f64,
}

pub(crate) fn probe(path: &Path) -> Result<Clip> {
    let out = run(
        Command::new(ffprobe())
            .args([
                "-v",
                "error",
                "-select_streams",
                "v:0",
                "-show_entries",
                "format=duration:stream=width,height,r_frame_rate:stream_side_data=rotation",
                "-of",
                "json",
            ])
            .arg(path),
        "ffprobe",
    )?;
    clip_of(&serde_json::from_slice(&out)?).ok_or_else(|| CliError::Other(format!("{} has no video", path.display())))
}

pub(crate) fn clip_of(v: &Value) -> Option<Clip> {
    let s = v.get("streams")?.as_array()?.first()?;
    let (mut w, mut h) = (s.get("width")?.as_u64()? as u32, s.get("height")?.as_u64()? as u32);
    let rate = s.get("r_frame_rate").and_then(Value::as_str).unwrap_or("30/1");
    let (n, d) = rate.split_once('/').unwrap_or((rate, "1"));
    let (n, d) = (n.parse::<f64>().unwrap_or(30.0), d.parse::<f64>().unwrap_or(1.0));
    let fps = if d > 0.0 && n > 0.0 { n / d } else { 30.0 };
    let rotation =
        s.get("side_data_list").and_then(Value::as_array).and_then(|l| l.iter().find_map(|d| d.get("rotation").and_then(Value::as_f64))).unwrap_or(0.0);
    if (rotation.round() as i64).rem_euclid(180) == 90 {
        std::mem::swap(&mut w, &mut h);
    }
    let seconds = v.get("format").and_then(|f| f.get("duration")).and_then(Value::as_str).and_then(|d| d.parse::<f64>().ok()).unwrap_or(0.0);
    Some(Clip { width: w, height: h, fps, seconds })
}

/// A folder for one run, removed when it ends.
pub(crate) struct Work(pub(crate) PathBuf);

impl Work {
    pub(crate) fn new() -> Result<Work> {
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.subsec_nanos()).unwrap_or(0);
        let dir = std::env::temp_dir().join(format!("photal-cinema-{}-{nanos}", std::process::id()));
        std::fs::create_dir_all(&dir)?;
        Ok(Work(dir))
    }
}

impl Drop for Work {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

// ---------------------------------------------------------------- the look: a .cube LUT

/// A 3D LUT from a .cube file (red changes fastest).
#[derive(Clone, Debug)]
pub(crate) struct Lut {
    size: usize,
    min: [f32; 3],
    max: [f32; 3],
    data: Vec<[f32; 3]>,
}

fn three(rest: &str) -> Option<[f32; 3]> {
    let v: Vec<f32> = rest.split_whitespace().map(str::parse).collect::<std::result::Result<_, _>>().ok()?;
    (v.len() == 3).then(|| [v[0], v[1], v[2]])
}

impl Lut {
    pub(crate) fn parse(text: &str) -> std::result::Result<Lut, String> {
        let (mut size, mut min, mut max, mut data) = (0usize, [0.0f32; 3], [1.0f32; 3], Vec::new());
        for line in text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')) {
            let (key, rest) = line.split_once(char::is_whitespace).unwrap_or((line, ""));
            match key {
                "TITLE" | "LUT_1D_INPUT_RANGE" => {}
                "LUT_3D_SIZE" => size = rest.trim().parse().map_err(|_| format!("bad LUT_3D_SIZE `{rest}`"))?,
                "LUT_1D_SIZE" => return Err("a 1D LUT; a .cube 3D LUT is needed".into()),
                "DOMAIN_MIN" => min = three(rest).ok_or("bad DOMAIN_MIN")?,
                "DOMAIN_MAX" => max = three(rest).ok_or("bad DOMAIN_MAX")?,
                _ => data.push(three(line).ok_or_else(|| format!("bad LUT line `{line}`"))?),
            }
        }
        if !(2..=256).contains(&size) || data.len() != size * size * size {
            return Err(format!("LUT_3D_SIZE {size} wants {} rows, found {}", size * size * size, data.len()));
        }
        if (0..3).any(|c| max[c] <= min[c]) {
            return Err("DOMAIN_MAX must be above DOMAIN_MIN".into());
        }
        Ok(Lut { size, min, max, data })
    }

    pub(crate) fn open(path: &Path) -> Result<Lut> {
        let text = std::fs::read_to_string(path).map_err(|e| CliError::Other(format!("{}: {e}", path.display())))?;
        Lut::parse(&text).map_err(|e| CliError::Other(format!("{}: {e}", path.display())))
    }

    fn at(&self, r: usize, g: usize, b: usize) -> [f32; 3] {
        self.data[r + g * self.size + b * self.size * self.size]
    }

    /// The colour for `rgb` (0..1), tetrahedral as FFmpeg's `lut3d`.
    pub(crate) fn apply(&self, rgb: [f32; 3]) -> [f32; 3] {
        let top = (self.size - 1) as f32;
        let mut lo = [0usize; 3];
        let mut hi = [0usize; 3];
        let mut d = [0.0f32; 3];
        for c in 0..3 {
            let s = ((rgb[c] - self.min[c]) / (self.max[c] - self.min[c])).clamp(0.0, 1.0) * top;
            let p = s.floor();
            lo[c] = p as usize;
            hi[c] = (lo[c] + 1).min(self.size - 1);
            d[c] = s - p;
        }
        let c000 = self.at(lo[0], lo[1], lo[2]);
        let c111 = self.at(hi[0], hi[1], hi[2]);
        let (dr, dg, db) = (d[0], d[1], d[2]);
        // Each tetrahedron: weights on c000, two corners between, and c111.
        let (w, a, b) = if dr > dg {
            if dg > db {
                ([1.0 - dr, dr - dg, dg - db, db], self.at(hi[0], lo[1], lo[2]), self.at(hi[0], hi[1], lo[2]))
            } else if dr > db {
                ([1.0 - dr, dr - db, db - dg, dg], self.at(hi[0], lo[1], lo[2]), self.at(hi[0], lo[1], hi[2]))
            } else {
                ([1.0 - db, db - dr, dr - dg, dg], self.at(lo[0], lo[1], hi[2]), self.at(hi[0], lo[1], hi[2]))
            }
        } else if db > dg {
            ([1.0 - db, db - dg, dg - dr, dr], self.at(lo[0], lo[1], hi[2]), self.at(lo[0], hi[1], hi[2]))
        } else if db > dr {
            ([1.0 - dg, dg - db, db - dr, dr], self.at(lo[0], hi[1], lo[2]), self.at(lo[0], hi[1], hi[2]))
        } else {
            ([1.0 - dg, dg - dr, dr - db, db], self.at(lo[0], hi[1], lo[2]), self.at(hi[0], hi[1], lo[2]))
        };
        std::array::from_fn(|c| w[0] * c000[c] + w[1] * a[c] + w[2] * b[c] + w[3] * c111[c])
    }

    /// Every 8-bit colour's answer, rounded to 8 bits as `lut3d` writes rgb24 (48 MB, built once on every core).
    pub(crate) fn table(&self) -> Vec<[u8; 3]> {
        (0..256 * 256 * 256u32)
            .into_par_iter()
            .map(|i| {
                let f = |v: u32| v as f32 / 255.0;
                let o = self.apply([f(i & 255), f((i >> 8) & 255), f(i >> 16)]);
                o.map(|v| (v * 255.0).round().clamp(0.0, 255.0) as u8)
            })
            .collect()
    }
}

// ---------------------------------------------------------------- the frame's finish

/// FFmpeg's natural vignette at `angle`: cos⁴ of the angle times the distance from the middle, 0 past the corners.
pub(crate) fn vignette_map(w: u32, h: u32, angle: f64) -> Vec<f32> {
    let (x0, y0) = (f64::from(w) / 2.0, f64::from(h) / 2.0);
    let dmax = x0.hypot(y0);
    let mut map = Vec::with_capacity((w * h) as usize);
    for y in 0..h {
        for x in 0..w {
            // FFmpeg truncates the offsets to whole pixels.
            let (xx, yy) = ((f64::from(x) - x0) as i64 as f64, (f64::from(y) - y0) as i64 as f64);
            let d = xx.hypot(yy) / dmax;
            let c = (angle * d).cos();
            map.push(if d > 1.0 { 0.0 } else { (c * c * c * c) as f32 });
        }
    }
    map
}

/// The fades' brightness at `t` seconds of a clip `seconds` long.
pub(crate) fn fade(t: f64, seconds: f64, fade_in: f64, fade_out: f64) -> f64 {
    let a = if fade_in > 0.0 { (t / fade_in).clamp(0.0, 1.0) } else { 1.0 };
    let b = if fade_out > 0.0 { ((seconds - t) / fade_out).clamp(0.0, 1.0) } else { 1.0 };
    a * b
}

/// A small fast generator (SplitMix64), one per row and frame so the grain changes every frame and runs on every core.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn unit(&mut self) -> f64 {
        (self.next() >> 11) as f64 / (1u64 << 53) as f64
    }

    /// A standard normal (Box-Muller).
    fn normal(&mut self) -> f64 {
        let u = self.unit().max(1e-12);
        (-2.0 * u.ln()).sqrt() * (std::f64::consts::TAU * self.unit()).cos()
    }
}

/// What every frame gets after its push.
pub(crate) struct Finish {
    pub(crate) lut: Option<Vec<[u8; 3]>>,
    pub(crate) vignette: Option<Vec<f32>>,
    /// The grain's standard deviation in 8-bit steps (FFmpeg's Gaussian noise: strength / √3).
    pub(crate) grain: f64,
}

impl Finish {
    /// The look, vignette, grain and the fade's `bright` on one frame of `w` pixels a row, in place.
    pub(crate) fn apply(&self, frame: &mut [u8], w: u32, index: u32, bright: f64) {
        let row_len = (w * 3) as usize;
        frame.par_chunks_mut(row_len).enumerate().for_each(|(y, row)| {
            let mut rng = Rng((u64::from(index) << 32) ^ (y as u64).wrapping_mul(0x2545_F491_4F6C_DD1D));
            for (x, px) in row.as_chunks_mut::<3>().0.iter_mut().enumerate() {
                let mut c = [px[0], px[1], px[2]];
                if let Some(t) = &self.lut {
                    c = t[usize::from(c[0]) | usize::from(c[1]) << 8 | usize::from(c[2]) << 16];
                }
                let mut v = c.map(f64::from);
                if let Some(m) = &self.vignette {
                    let f = f64::from(m[y * w as usize + x]);
                    // FFmpeg dithers the vignette's product before it truncates it.
                    let dv = rng.unit();
                    v = v.map(|s| (s * f + dv).floor().clamp(0.0, 255.0));
                }
                if self.grain > 0.0 {
                    v = v.map(|s| (s + (rng.normal() * self.grain).trunc()).clamp(0.0, 255.0));
                }
                for (o, s) in px.iter_mut().zip(v) {
                    *o = (s * bright).round().clamp(0.0, 255.0) as u8;
                }
            }
        });
    }
}

// ---------------------------------------------------------------- the push in

/// Catmull-Rom weights for the four samples around `p` (pixel centres at whole numbers).
fn taps(p: f64, len: usize) -> ([usize; 4], [f32; 4]) {
    let i = p.floor();
    let f = p - i;
    let w = [((-0.5 * f + 1.0) * f - 0.5) * f, (1.5 * f - 2.5) * f * f + 1.0, ((-1.5 * f + 2.0) * f + 0.5) * f, (0.5 * f - 0.5) * f * f];
    let last = len.max(1) as i64 - 1;
    let at = |k: i64| (i as i64 + k).clamp(0, last) as usize;
    ([at(-1), at(0), at(1), at(2)], w.map(|v| v as f32))
}

/// The middle of `frame` (`w`×`h` RGB) grown `grow` times, back at `w`×`h`: separable Catmull-Rom at sub-pixel steps.
pub(crate) fn push_in(frame: &[u8], w: u32, h: u32, grow: f64) -> Vec<u8> {
    if grow <= 1.0 + 1e-9 {
        return frame.to_vec();
    }
    let (wu, hu) = (w as usize, h as usize);
    let (vw, vh) = (f64::from(w) / grow, f64::from(h) / grow);
    let (x0, y0) = ((f64::from(w) - vw) / 2.0, (f64::from(h) - vh) / 2.0);
    let (kx, ky) = (vw / f64::from(w), vh / f64::from(h));
    let cols: Vec<_> = (0..wu).map(|x| taps(x0 + (x as f64 + 0.5) * kx - 0.5, wu)).collect();
    let rows: Vec<_> = (0..hu).map(|y| taps(y0 + (y as f64 + 0.5) * ky - 0.5, hu)).collect();
    let (first, last) = (rows.iter().map(|r| r.0[0]).min().unwrap_or(0), rows.iter().map(|r| r.0[3]).max().unwrap_or(0));
    // Across first, only the source rows the view touches.
    let mut across = vec![0.0f32; (last + 1 - first) * wu * 3];
    across.par_chunks_mut(wu * 3).enumerate().for_each(|(k, line)| {
        let src = &frame[(first + k) * wu * 3..(first + k + 1) * wu * 3];
        for (x, o) in line.as_chunks_mut::<3>().0.iter_mut().enumerate() {
            let (ci, cw) = cols[x];
            for c in 0..3 {
                o[c] = ci.iter().zip(&cw).map(|(&i, &wt)| f32::from(src[i * 3 + c]) * wt).sum();
            }
        }
    });
    let mut out = vec![0u8; wu * hu * 3];
    out.par_chunks_mut(wu * 3).enumerate().for_each(|(y, line)| {
        let (ri, rw) = rows[y];
        for (i, o) in line.iter_mut().enumerate() {
            let v: f32 = ri.iter().zip(&rw).map(|(&r, &wt)| across[(r - first) * wu * 3 + i] * wt).sum();
            *o = v.round().clamp(0.0, 255.0) as u8;
        }
    });
    out
}

// ---------------------------------------------------------------- the command

/// vid.stab's first pass on the frames as they are read, before retiming; writes `tr.trf` in `work`.
fn stabilise(input: &[OsString], work: &Path) -> Result {
    run(
        Command::new(ffmpeg()).current_dir(work).args(["-hide_banner", "-loglevel", "error"]).args(input).args([
            "-vf",
            "vidstabdetect=shakiness=6:accuracy=15:result=tr.trf",
            "-f",
            "null",
            "-",
        ]),
        "FFmpeg vidstabdetect",
    )
    .map(|_| ())
}

/// Validates the numbers before any work starts.
fn check(a: &CinemaArgs) -> Result {
    let bad = |m: &str| Err(CliError::Other(m.into()));
    if !(a.slow.is_finite() && (0.25..=8.0).contains(&a.slow)) {
        return bad("--slow is between 0.25 and 8");
    }
    if !(a.push.is_finite() && (0.0..=0.5).contains(&a.push)) {
        return bad("--push is a share between 0 and 0.5");
    }
    if !(a.fade_in.is_finite() && a.fade_in >= 0.0 && a.fade_out.is_finite() && a.fade_out >= 0.0) {
        return bad("--fade-in and --fade-out are seconds, 0 or more");
    }
    if a.grain > 50 {
        return bad("--grain is 0 to 50");
    }
    Ok(())
}

pub(crate) fn cinema(a: &CinemaArgs, out: &mut dyn Write) -> Result {
    check(a)?;
    let clip = probe(&a.input)?;
    let (w, h) = (clip.width - clip.width % 2, clip.height - clip.height % 2);
    if w < 16 || h < 16 || clip.seconds <= 0.0 {
        return Err(CliError::Other(format!("{} is too small or has no length", a.input.display())));
    }
    let lut = a.lut.as_deref().map(Lut::open).transpose()?;
    let work = Work::new()?;
    let input: Vec<OsString> = vec!["-i".into(), std::path::absolute(&a.input)?.into_os_string()];
    let timing = format!("setpts={}*PTS,fps={FPS}", a.slow);
    if !a.no_stabilise {
        stabilise(&input, &work.0)?;
    }
    let seconds = clip.seconds * a.slow;
    let frames = ((seconds * f64::from(FPS)) - 1e-6).ceil().max(1.0) as u32;
    let stab = if a.no_stabilise { String::new() } else { "vidstabtransform=input=tr.trf:smoothing=30:zoom=4:optzoom=0,".into() };
    let mut dec = Command::new(ffmpeg())
        .current_dir(&work.0)
        .args(["-hide_banner", "-loglevel", "error"])
        .args(&input)
        .args(["-an", "-vf", &format!("{stab}{timing},crop={w}:{h},format=rgb24"), "-f", "rawvideo", "-pix_fmt", "rgb24", "-"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| not_started("FFmpeg", &e))?;
    let mut pipe = dec.stdout.take().ok_or_else(|| CliError::Other("FFmpeg gave no output".into()))?;
    let finish = Finish {
        lut: lut.as_ref().map(Lut::table),
        vignette: (!a.no_vignette).then(|| vignette_map(w, h, VIGNETTE_ANGLE)),
        grain: f64::from(a.grain) / 3f64.sqrt(),
    };
    let mut enc = Encoder::start(&a.output, (w, h), FPS, a.crf)?;
    let mut buf = vec![0u8; (w * h * 3) as usize];
    let mut written = 0u32;
    while written < frames && read_frame(&mut pipe, &mut buf)? {
        let t = f64::from(written) / f64::from(FPS);
        let mut frame = push_in(&buf, w, h, 1.0 + a.push * t / seconds.max(0.1));
        finish.apply(&mut frame, w, written, fade(t, seconds, a.fade_in, a.fade_out));
        enc.frame(&frame)?;
        written += 1;
    }
    drop(pipe);
    let _ = dec.kill();
    let dec_out = dec.wait_with_output()?;
    if written == 0 {
        return Err(CliError::Other(format!("FFmpeg gave no frames: {}", String::from_utf8_lossy(&dec_out.stderr).trim())));
    }
    enc.finish()?;
    let exe = ffmpeg();
    writeln!(
        out,
        "{}",
        json!({"ok": true, "out": a.output, "frames": written, "fps": FPS, "seconds": f64::from(written) / f64::from(FPS), "width": w, "height": h,
               "source_seconds": clip.seconds, "slow": a.slow, "stabilised": !a.no_stabilise, "push": a.push,
               "lut": a.lut, "vignette": !a.no_vignette, "grain": a.grain, "encoder": if gpu_encoder(&exe) { "h264_qsv" } else { "libx264" }})
    )?;
    Ok(())
}

/// One whole frame into `buf`; false at the end of the clip.
fn read_frame(pipe: &mut impl Read, buf: &mut [u8]) -> Result<bool> {
    let mut got = 0;
    while got < buf.len() {
        match pipe.read(&mut buf[got..])? {
            0 => return Ok(false),
            n => got += n,
        }
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::{Finish, Lut, clip_of, fade, push_in, vignette_map};

    fn cube(size: usize, f: impl Fn([f32; 3]) -> [f32; 3]) -> String {
        let mut s = format!("TITLE \"t\"\nLUT_3D_SIZE {size}\nDOMAIN_MIN 0 0 0\nDOMAIN_MAX 1 1 1\n");
        let k = (size - 1) as f32;
        for b in 0..size {
            for g in 0..size {
                for r in 0..size {
                    let o = f([r as f32 / k, g as f32 / k, b as f32 / k]);
                    s += &format!("{} {} {}\n", o[0], o[1], o[2]);
                }
            }
        }
        s
    }

    #[test]
    fn an_identity_lut_keeps_every_colour() {
        let lut = Lut::parse(&cube(5, |c| c)).unwrap();
        for c in [[0.0, 0.0, 0.0], [0.13, 0.77, 0.5], [1.0, 0.31, 0.02], [1.0, 1.0, 1.0]] {
            let o = lut.apply(c);
            assert!((0..3).all(|i| (o[i] - c[i]).abs() < 1e-5), "{c:?} -> {o:?}");
        }
        let t = lut.table();
        assert_eq!(t[37 | 200 << 8 | 5 << 16], [37, 200, 5]);
    }

    #[test]
    fn red_changes_fastest_and_tetrahedral_is_exact_on_linear_luts() {
        // A LUT that swaps red and blue and halves green is linear, so tetrahedral answers it exactly between nodes.
        let lut = Lut::parse(&cube(3, |[r, g, b]| [b, g / 2.0, r])).unwrap();
        let o = lut.apply([0.9, 0.4, 0.1]);
        assert!((o[0] - 0.1).abs() < 1e-5 && (o[1] - 0.2).abs() < 1e-5 && (o[2] - 0.9).abs() < 1e-5, "{o:?}");
    }

    #[test]
    fn a_broken_cube_is_refused() {
        assert!(Lut::parse("LUT_3D_SIZE 2\n0 0 0\n").is_err());
        assert!(Lut::parse("LUT_1D_SIZE 2\n0 0 0\n1 1 1\n").is_err());
        assert!(Lut::parse(&cube(2, |c| c).replace("1 1 1\n", "1 x 1\n")).is_err());
    }

    #[test]
    fn the_vignette_is_full_in_the_middle_and_cos4_at_the_corner() {
        let m = vignette_map(100, 60, std::f64::consts::PI / 5.0);
        assert!((m[30 * 100 + 50] - 1.0).abs() < 1e-6);
        let corner = (std::f64::consts::PI / 5.0).cos().powi(4) as f32;
        assert!((m[0] - corner).abs() < 0.01, "{}", m[0]);
        assert!(m[0] < m[30 * 100 + 10] && m[30 * 100 + 10] < m[30 * 100 + 40]);
    }

    #[test]
    fn fades_open_from_black_and_close_to_it() {
        assert_eq!(fade(0.0, 10.0, 1.2, 1.5), 0.0);
        assert!((fade(0.6, 10.0, 1.2, 1.5) - 0.5).abs() < 1e-9);
        assert_eq!(fade(5.0, 10.0, 1.2, 1.5), 1.0);
        assert!((fade(9.25, 10.0, 1.2, 1.5) - 0.5).abs() < 1e-9);
        assert_eq!(fade(10.0, 10.0, 1.2, 1.5), 0.0);
        assert_eq!(fade(0.0, 10.0, 0.0, 0.0), 1.0);
    }

    #[test]
    fn the_push_starts_on_the_frame_itself_and_ends_on_its_middle() {
        let (w, h) = (40u32, 24u32);
        let frame: Vec<u8> = (0..w * h * 3).map(|i| (i * 7 % 251) as u8).collect();
        assert_eq!(push_in(&frame, w, h, 1.0), frame);
        // A flat frame stays flat whatever the push.
        let flat = vec![90u8; (w * h * 3) as usize];
        assert!(push_in(&flat, w, h, 1.06).iter().all(|&v| v == 90));
        // Grown twice, the middle pixel of the output samples the middle of the source.
        let ramp: Vec<u8> = (0..h).flat_map(|_| (0..w).flat_map(|x| [(x * 6) as u8; 3])).collect();
        let out = push_in(&ramp, w, h, 2.0);
        let mid = out[((h / 2) * w + w / 2) as usize * 3];
        assert!((i32::from(mid) - 120).abs() <= 4, "{mid}");
        // and covers half the ramp: its ends are closer than the source's.
        let row = &out[((h / 2) * w * 3) as usize..((h / 2 + 1) * w * 3) as usize];
        assert!(row[0] > 40 && row[row.len() - 1] < 200);
    }

    #[test]
    fn grain_moves_each_frame_and_the_fade_darkens() {
        let f = Finish { lut: None, vignette: None, grain: 5.0 / 3f64.sqrt() };
        let (mut a, mut b) = (vec![128u8; 300], vec![128u8; 300]);
        f.apply(&mut a, 10, 0, 1.0);
        f.apply(&mut b, 10, 1, 1.0);
        assert_ne!(a, b, "temporal grain");
        let mean = a.iter().map(|&v| f64::from(v)).sum::<f64>() / 300.0;
        let sd = (a.iter().map(|&v| (f64::from(v) - mean).powi(2)).sum::<f64>() / 300.0).sqrt();
        assert!((mean - 128.0).abs() < 1.0 && (1.5..4.5).contains(&sd), "mean {mean} sd {sd}");
        let mut c = vec![200u8; 30];
        Finish { lut: None, vignette: None, grain: 0.0 }.apply(&mut c, 10, 0, 0.5);
        assert!(c.iter().all(|&v| v == 100));
    }

    #[test]
    fn a_phones_rotation_turns_its_size() {
        let v = json!({"streams": [{"width": 1920, "height": 1080, "r_frame_rate": "30/1", "side_data_list": [{"rotation": -90}]}],
                       "format": {"duration": "8.500000"}});
        let c = clip_of(&v).unwrap();
        assert_eq!((c.width, c.height), (1080, 1920));
        assert!((c.fps - 30.0).abs() < 1e-9 && (c.seconds - 8.5).abs() < 1e-9);
        let flat = json!({"streams": [{"width": 640, "height": 360, "r_frame_rate": "24000/1001"}], "format": {"duration": "2"}});
        let c = clip_of(&flat).unwrap();
        assert_eq!((c.width, c.height), (640, 360));
        assert!((c.fps - 23.976).abs() < 1e-3);
    }
}
