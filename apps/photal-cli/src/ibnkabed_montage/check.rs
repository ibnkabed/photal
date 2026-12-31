//! IbnKabed build: `montage`'s look at its own finished file: black, frozen or flashing frames nobody
//! asked for, silence, clipping, a wrong length.

use std::io::Read;
use std::path::Path;
use std::process::{Command, Stdio};

use serde_json::{Value, json};

use super::audio::{self, Bus};
use super::err;
use super::film::{Film, Source};
use super::frame::{Kind, Move};
use crate::error::Result;
use crate::ibnkabed_cinema as cinema;

const W: usize = 160;
const H: usize = 90;

/// One frame at a glance.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Glance {
    mean: f64,
    black: bool,
    /// Whether it differs from the frame its still stretch began with.
    moved: bool,
}

/// What the plan says of a frame.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Due {
    /// Black is right here (a dip, the film's fades, a black card).
    black: bool,
    /// Something must be moving here (a clip, a camera).
    moving: bool,
    scene: usize,
}

fn glances(film: &Path, scene_of: impl Fn(usize) -> usize) -> Result<Vec<Glance>> {
    let mut child = Command::new(cinema::ffmpeg())
        .args(["-hide_banner", "-loglevel", "quiet", "-nostdin", "-i"])
        .arg(film)
        .args(["-map", "0:v:0", "-vf", &format!("scale={W}:{H}:flags=area,format=gray"), "-fps_mode", "passthrough", "-f", "rawvideo", "-"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| crate::ibnkabed_cinema::not_started("FFmpeg", &e))?;
    let mut pipe = child.stdout.take().ok_or_else(|| err("FFmpeg gave no output"))?;
    let mut out = Vec::new();
    let mut buf = vec![0u8; W * H];
    let mut first: Vec<u8> = Vec::new();
    while pipe.read_exact(&mut buf).is_ok() {
        let n = out.len();
        let changed = first.iter().zip(&buf).filter(|(a, b)| a.abs_diff(**b) > 3).count();
        let moved = first.is_empty() || changed > 2 || scene_of(n) != scene_of(n.max(1) - 1);
        if moved {
            first.clone_from(&buf);
        }
        let dark = buf.iter().filter(|v| **v < 29).count();
        out.push(Glance { mean: buf.iter().map(|v| f64::from(*v)).sum::<f64>() / buf.len() as f64, black: dark * 1000 > buf.len() * 985, moved });
    }
    child.wait()?;
    Ok(out)
}

fn due(film: &Film, f: u32) -> Due {
    let mut d = Due { black: super::render::master(film, f) < 0.35, ..Due::default() };
    for (i, s) in film.scenes.iter().enumerate().filter(|(_, s)| f >= s.start && f < s.start + s.frames) {
        d.scene = i;
        d.moving |= matches!(s.source, Source::Clip(_)) || s.camera.kind != Move::None;
        d.black |= matches!(s.source, Source::Card(a, b, _) if a.iter().chain(&b).all(|v| *v < 48));
        let tail = f + s.join.frames >= s.start + s.frames;
        d.black |= tail && s.join.kind == Kind::DipBlack;
    }
    d
}

/// The stretches of frames where `is` holds, `least` frames long or more.
fn runs(n: usize, least: usize, is: impl Fn(usize) -> bool) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut from = None;
    for i in 0..=n {
        let yes = i < n && is(i);
        match (from, yes) {
            (None, true) => from = Some(i),
            (Some(a), false) => {
                if i - a >= least {
                    out.push((a, i));
                }
                from = None;
            }
            _ => {}
        }
    }
    out
}

/// What the frames show that the plan did not ask for.
fn seen(g: &[Glance], due: &[Due], fps: u32, at: impl Fn(usize) -> f64) -> Vec<String> {
    let n = g.len().min(due.len());
    let mut out = Vec::new();
    for (a, b) in runs(n, 1, |i| g[i].black && !due[i].black) {
        out.push(format!("black picture from {:.2} to {:.2} s (scenes[{}])", at(a), at(b), due[a].scene));
    }
    for (a, b) in runs(n, fps as usize * 2, |i| !g[i].moved && due[i].moving && !g[i].black) {
        out.push(format!("frozen picture from {:.2} to {:.2} s (scenes[{}])", at(a), at(b), due[a].scene));
    }
    for i in 1..n.max(1) - 1 {
        let (was, now, then) = (g[i - 1].mean, g[i].mean, g[i + 1].mean);
        if (now - was).abs() > 22.0 && (now - then).abs() > 22.0 && (was - then).abs() < 9.0 {
            out.push(format!("a flash of one frame at {:.2} s (scenes[{}])", at(i), due[i].scene));
        }
    }
    out
}

/// The finished file's facts and what is wrong with it. `from..to` are the film's frames it holds.
pub(super) fn finished(film: &Film, (from, to): (u32, u32), file: &Path) -> Result<(Value, Vec<String>)> {
    let fps = f64::from(film.fps);
    let at = |i: usize| (i as f64 + f64::from(from)) / fps;
    let plan: Vec<Due> = (from..to).map(|f| due(film, f)).collect();
    let g = glances(file, |i| plan.get(i).map_or(0, |d| d.scene))?;
    let mut issues = seen(&g, &plan, film.fps, at);
    let want = f64::from(to - from) / fps;
    if g.len() != plan.len() {
        issues.push(format!("the file holds {} frames, not the {} planned", g.len(), plan.len()));
    }
    let info: Value = serde_json::from_slice(&cinema::run(
        Command::new(cinema::ffprobe()).args(["-v", "error", "-show_entries", "format=duration:stream=codec_type,duration", "-of", "json"]).arg(file),
        "ffprobe",
    )?)?;
    let secs = |v: Option<&Value>| v.and_then(|v| v.get("duration")).and_then(Value::as_str).and_then(|s| s.parse::<f64>().ok()).unwrap_or(0.0);
    let stream =
        |k: &str| secs(info.get("streams").and_then(Value::as_array).and_then(|a| a.iter().find(|s| s.get("codec_type").and_then(Value::as_str) == Some(k))));
    let (whole, picture, sound) = (secs(info.get("format")), stream("video"), stream("audio"));
    for (name, s) in [("the file", whole), ("the picture", picture), ("the sound", sound)] {
        // An AAC frame is 21 ms.
        if (s - want).abs() > (1.0 / fps).max(0.025) {
            issues.push(format!("{name} lasts {s:.3} s, not {want:.3} s"));
        }
    }
    let mut facts = json!({"seconds": whole, "picture_seconds": picture, "sound_seconds": sound, "loudness": null});
    if film.tracks.is_empty() {
        return Ok((facts, issues));
    }
    let (l, quiet) = audio::listen(file)?;
    if l.lufs.is_finite() {
        facts["loudness"] = json!({"lufs": l.lufs, "peak_dbtp": l.peak});
    }
    if let Some((target, _)) = film.loudness.filter(|_| to - from == film.frames && l.lufs.is_finite())
        && (l.lufs - target).abs() > 1.0
    {
        issues.push(format!("the loudness is {:.1} LUFS, not {target}", l.lufs));
    }
    let ceiling = film.loudness.map_or(-0.1, |l| (l.1 + 0.5).min(-0.1));
    if l.peak > ceiling {
        issues.push(format!("the sound clips: its peak is {:.1} dBTP, over {ceiling:.1}", l.peak));
    }
    // Effects alone leave silence between them on purpose.
    if film.tracks.iter().any(|t| t.bus != Bus::Free) {
        for (a, b) in quiet {
            issues.push(format!("silence from {:.2} to {:.2} s", a + f64::from(from) / fps, b.min(want) + f64::from(from) / fps));
        }
    }
    Ok((facts, issues))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn g(mean: f64) -> Glance {
        Glance { mean, black: mean < 17.0, moved: true }
    }

    #[test]
    fn black_is_told_only_where_it_was_not_asked_for() {
        let frames = [g(90.0), g(16.0), g(16.0), g(90.0), g(90.0), g(16.0)];
        let mut plan = vec![Due { moving: true, ..Due::default() }; 6];
        plan[5].black = true;
        let said = seen(&frames, &plan, 10, |i| i as f64 / 10.0);
        assert_eq!(said, ["black picture from 0.10 to 0.30 s (scenes[0])"]);
    }

    #[test]
    fn a_still_stretch_and_a_flash_are_found() {
        let mut frames = vec![g(80.0); 60];
        for f in &mut frames[10..40] {
            f.moved = false;
        }
        frames[50] = g(140.0);
        let plan = vec![Due { moving: true, ..Due::default() }; 60];
        let said = seen(&frames, &plan, 10, |i| i as f64 / 10.0);
        assert_eq!(said, ["frozen picture from 1.00 to 4.00 s (scenes[0])", "a flash of one frame at 5.00 s (scenes[0])"]);
        let still = vec![Due::default(); 60];
        assert_eq!(seen(&frames, &still, 10, |i| i as f64 / 10.0).len(), 1, "a card may stand still");
    }
}
