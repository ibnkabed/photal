//! IbnKabed build: `photal-cli montage`, a finished video from a JSON timeline, for other
//! projects (demo videos, shorts, ads), in Arabic and English.
//!
//! The spec is read and checked whole before any frame is made (`node`, `film`); the frames are made here, one by one
//! (`render`, `frame`, `text`), from clips FFmpeg decodes (`media`), and encoded as they come; the sound is one FFmpeg
//! graph (`audio`); then the finished file is read back and judged (`check`). Reference: `docs/guide/montage.md`.

mod audio;
mod check;
mod film;
mod frame;
mod media;
mod node;
mod render;
mod subs;
mod text;

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::Command;

use clap::Args;
use serde_json::{Value, json};

use crate::error::{CliError, Result};
use crate::ibnkabed_cinema::{self as cinema, Work};
use film::{Film, Source};

const HELP: &str = r##"The spec (JSON; paths are relative to its folder; seconds everywhere; unknown keys are errors):

{
  "size": "1080p",            720p 1080p 1440p 4k short(1080x1920) square portrait, or [w, h]
  "fps": 30, "theme": {"font": "Cairo", "accent": "#ffc107"},
  "transition": {"type": "crossfade", "seconds": 0.5},
  "scenes": [
    {"video": "a.mp4", "in": 2, "out": 7, "speed": 1, "fit": "cover"},
    {"still": "b.png", "seconds": 4, "camera": "push"},
    {"color": "#102030", "seconds": 3,
     "overlays": [{"text": "شكرًا لكم", "style": "title", "enter": "type"}]}
  ],
  "overlays": [{"text": "Sara Ali", "sub": "Designer", "style": "lower-third", "start": 1, "end": 5}],
  "subtitles": {"file": "a.srt", "highlight": "color"},
  "audio": {"music": {"file": "m.mp3"}, "voice": [{"file": "v.wav", "start": 1}]},
  "fade_in": 0.5, "fade_out": 1
}

Transitions: cut crossfade dip-black dip-white wipe slide zoom blur. Camera: push pull left right up down.
Text styles: title lower-third caption label plain. Enter: none fade rise slide pop type words.
Music gives way under voice by itself, and the film is brought to -14 LUFS, -1 dBTP.
Prints one JSON line: seconds, size, loudness, each scene's start and end, and "issues" to fix.
Try --preview first (small and quick), then --range 12-18 on a part. Full reference: `photal-cli guide montage`"##;

/// A finished video from a JSON timeline: clips, stills, titles, transitions, sound, music and subtitles (IbnKabed build)
#[derive(Args)]
#[command(after_help = HELP)]
pub(crate) struct MontageArgs {
    /// The timeline (JSON), or - to read it from the input
    #[arg(long)]
    spec: PathBuf,
    /// The film (.mp4 or .mov)
    #[arg(long)]
    out: PathBuf,
    /// Render small (640 on the long side) and quickly, to look at
    #[arg(long)]
    preview: bool,
    /// Render only this part, in seconds (12-18)
    #[arg(long)]
    range: Option<String>,
    /// Exit 1 when the film has issues
    #[arg(long)]
    check: bool,
}

fn err(s: impl Into<String>) -> CliError {
    CliError::Other(s.into())
}

/// `12-18` as frames of a film `frames` long.
fn part(range: Option<&str>, fps: u32, frames: u32) -> Result<(u32, u32)> {
    let Some(r) = range else { return Ok((0, frames)) };
    let two = r.split_once('-').and_then(|(a, b)| Some((a.trim().parse::<f64>().ok()?, b.trim().parse::<f64>().ok()?)));
    let (a, b) = two
        .filter(|(a, b)| a.is_finite() && b.is_finite() && *a >= 0.0 && b > a)
        .ok_or_else(|| err(format!("--range takes two times in seconds like 12-18, not `{r}`")))?;
    let at = |s: f64| (s * f64::from(fps)).round() as u32;
    let (from, to) = (at(a), at(b).min(frames));
    if from >= to {
        return Err(err(format!("--range {r} lies outside the film, which is {:.2} s long", f64::from(frames) / f64::from(fps))));
    }
    Ok((from, to))
}

fn read_spec(path: &Path) -> Result<(Value, PathBuf)> {
    let (text, dir) = if path.as_os_str() == "-" {
        let mut s = String::new();
        std::io::stdin().read_to_string(&mut s)?;
        (s, std::env::current_dir()?)
    } else {
        let s = std::fs::read_to_string(path).map_err(|e| err(format!("{}: {e}", path.display())))?;
        let full = std::path::absolute(path)?;
        (s, full.parent().map(Path::to_path_buf).unwrap_or_default())
    };
    let v = serde_json::from_str(text.trim_start_matches('\u{FEFF}')).map_err(|e| err(format!("{} is not valid JSON: {e}", path.display())))?;
    Ok((v, dir))
}

/// The files the film is made from.
fn sources(f: &Film) -> impl Iterator<Item = &Path> {
    let scenes = f.scenes.iter().filter_map(|s| match &s.source {
        Source::Clip(c) => Some(c.path.as_path()),
        Source::Still(p) => Some(p.as_path()),
        Source::Card(..) => None,
    });
    scenes.chain(f.tracks.iter().map(|t| t.clip.path.as_path()))
}

fn check_out(a: &MontageArgs, film: &Film) -> Result {
    let ext = a.out.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    if !matches!(ext.as_str(), "mp4" | "mov" | "m4v") {
        return Err(err(format!("--out must end in .mp4 or .mov, not {}", a.out.display())));
    }
    if let Ok(out) = a.out.canonicalize()
        && sources(film).any(|p| p.canonicalize().is_ok_and(|p| p == out))
    {
        return Err(CliError::OutIsInput(a.out.clone()));
    }
    Ok(())
}

/// The picture and the sound in one file, exactly as long as the picture.
fn join(video: &Path, sound: &Path, (at, len): (f64, f64), out: &Path) -> Result {
    cinema::run(
        Command::new(cinema::ffmpeg())
            .args(["-hide_banner", "-loglevel", "error", "-nostdin", "-y", "-i"])
            .arg(video)
            .args(["-ss", &format!("{at:.6}"), "-t", &format!("{len:.6}"), "-i"])
            .arg(sound)
            .args(["-map", "0:v:0", "-map", "1:a:0", "-c:v", "copy", "-c:a", "aac", "-b:a", "256k", "-ar", "48000", "-ac", "2", "-movflags", "+faststart"])
            .arg(out),
        "FFmpeg (joining picture and sound)",
    )?;
    Ok(())
}

fn scenes_json(f: &Film) -> Vec<Value> {
    let secs = |n: u32| (f64::from(n) / f64::from(f.fps) * 1000.0).round() / 1000.0;
    f.scenes
        .iter()
        .map(|s| {
            let source = match &s.source {
                Source::Clip(c) => json!(c.path),
                Source::Still(p) => json!(p),
                Source::Card(..) => json!("card"),
            };
            json!({"scene": s.path, "source": source, "start": secs(s.start), "end": secs(s.start + s.frames)})
        })
        .collect()
}

pub(crate) fn montage(a: &MontageArgs, out: &mut dyn Write) -> Result {
    let (spec, dir) = read_spec(&a.spec)?;
    let mut engine = photal_text::shared().lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let film = film::read(&spec, &dir, a.preview, &mut engine)
        .map_err(|e| err(format!("the spec has {} problem{}:\n  {}", e.len(), if e.len() == 1 { "" } else { "s" }, e.join("\n  "))))?;
    check_out(a, &film)?;
    let (from, to) = part(a.range.as_deref(), film.fps, film.frames)?;
    let work = Work::new()?;
    if let Some(d) = a.out.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(d)?;
    }
    // The sound first: it is quick, and what is wrong with it is told before the long part.
    let total = (u64::from(film.frames) * u64::from(audio::RATE)).div_ceil(u64::from(film.fps));
    let sound = audio::mix(&film.tracks, total, film.loudness, (film.fade_in, film.fade_out, film.fps), &work.0)?;
    let picture = work.0.join("picture.mp4");
    let notes = render::film(&film, (from, to), &picture, &mut engine)?;
    drop(engine);
    let fps = f64::from(film.fps);
    let made = work.0.join("film.mp4");
    join(&picture, &sound, (f64::from(from) / fps, f64::from(to - from) / fps), &made)?;
    std::fs::copy(&made, &a.out)?;
    let (facts, seen) = check::finished(&film, (from, to), &a.out)?;
    let srt = if film.write_srt && !film.cues.is_empty() {
        let p = a.out.with_extension("srt");
        std::fs::write(&p, subs::write(&film.cues))?;
        Some(p)
    } else {
        None
    };
    let issues: Vec<&String> = film.issues.iter().chain(&notes).chain(&seen).collect();
    let mut said = json!({
        "ok": issues.is_empty(), "out": a.out, "seconds": facts["seconds"], "width": film.size.0, "height": film.size.1, "fps": film.fps,
        "frames": to - from, "bytes": std::fs::metadata(&a.out)?.len(), "loudness": facts["loudness"],
        "picture_seconds": facts["picture_seconds"], "sound_seconds": facts["sound_seconds"], "film_seconds": f64::from(film.frames) / fps,
        "scenes": scenes_json(&film), "issues": issues
    });
    if let Some(p) = srt {
        said["srt"] = json!(p);
    }
    writeln!(out, "{said}")?;
    if a.check && !issues.is_empty() { Err(err(format!("the film has {} issue(s), listed in \"issues\"", issues.len()))) } else { Ok(()) }
}

#[cfg(test)]
mod tests;
