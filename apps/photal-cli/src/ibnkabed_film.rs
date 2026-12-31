//! IbnKabed build: a document's video as an MP4. A PSD keeps the frames of a video layer as a frame
//! animation (`photal_io::video_map`), and this is the film beside it: `convert`, `run --out` and the window's Save As write it
//! with the PSD, and `film` makes it from any document that has a timeline.

use std::io::Write;
use std::path::{Path, PathBuf};

use photal_automation::Headless;
use photal_doc::Document;
use serde_json::{Value, json};

use crate::ibnkabed_motion::Encoder;
use crate::{CliError, Result};

/// Written into the film, so a film of ours is replaced by the next save and nobody else's ever is.
const OURS: &str = "Made by Photal from a PSD's video layer";

#[derive(clap::Args, Debug, Clone)]
pub struct Args {
    /// A document with a video layer or a timeline: .pcraft, .psd or .psb
    input: PathBuf,
    /// The film (default: the document's name with .mp4, beside it)
    #[arg(short, long)]
    out: Option<PathBuf>,
    /// H.264 quality: lower is better and bigger
    #[arg(long, default_value_t = 16, value_parser = clap::value_parser!(u32).range(1..=40))]
    crf: u32,
}

pub(crate) fn run(a: &Args, out: &mut dyn Write) -> Result {
    let mut h = Headless::trusted_local();
    h.open(&a.input)?;
    let doc = h.session.active().map(|st| st.doc.clone()).ok_or_else(|| CliError::Other("the document did not open".into()))?;
    if doc.timeline.is_none() {
        return Err(CliError::Other(format!("{} has no video layer and no timeline", a.input.display())));
    }
    let to = a.out.clone().unwrap_or_else(|| beside(&a.input));
    writeln!(out, "{}", write(&doc, &to, a.crf)?)?;
    Ok(())
}

/// The film of a PSD just saved with its frames; nothing when `doc` has no video or the shown frame alone was saved.
pub(crate) fn with_psd(doc: &Document, psd: &Path, video: photal_io::PsdVideo) -> Result<Option<Value>> {
    let layered = psd.extension().is_some_and(|e| e.eq_ignore_ascii_case("psd") || e.eq_ignore_ascii_case("psb"));
    if !layered || video == photal_io::PsdVideo::Shown || !photal_io::video_map::has_video(doc) {
        return Ok(None);
    }
    write(doc, &beside(psd), 16).map(Some)
}

/// `name.mp4` beside the document, or `name (film).mp4` when that name holds a film that is not ours.
fn beside(document: &Path) -> PathBuf {
    let plain = document.with_extension("mp4");
    if !plain.exists() || ours(&plain) {
        return plain;
    }
    let stem = document.file_stem().unwrap_or_default().to_string_lossy();
    document.with_file_name(format!("{stem} (film).mp4"))
}

/// Whether a film carries our mark: its index stands at the start (`faststart`), long films' included.
fn ours(film: &Path) -> bool {
    use std::io::Read as _;
    let mut head = Vec::new();
    let read = std::fs::File::open(film).and_then(|f| f.take(16 << 20).read_to_end(&mut head));
    read.is_ok() && head.windows(OURS.len()).any(|w| w == OURS.as_bytes())
}

fn write(doc: &Document, to: &Path, crf: u32) -> Result<Value> {
    let timeline = doc.timeline.clone().unwrap_or_else(|| photal_doc::video::Timeline::new(1, 30.0));
    let fps = if timeline.fps.is_finite() && timeline.fps > 0.0 { timeline.fps } else { 30.0 };
    // H.264 holds even sizes: an odd last row or column is left out.
    let (w, h) = (doc.size.width & !1, doc.size.height & !1);
    if w == 0 || h == 0 {
        return Err(CliError::Other("the picture is too small for a film".into()));
    }
    // Written under another name first, so a stop in the middle leaves no broken film.
    let part = to.with_extension("part.mp4");
    let mut enc = Encoder::start_at(&part, (w, h), &fps.to_string(), crf, &["-metadata", &format!("comment={OURS}")])?;
    let mut rgb = Vec::with_capacity(w as usize * h as usize * 3);
    let mut px = vec![[0u8; 4]; w as usize * h as usize];
    let mut frames = 0;
    let drawn = photal_engine::each_video_frame(doc, |frame| {
        frame.read_rgba8_into(photal_geom::Rect::new(0, 0, w as i32, h as i32), &mut px);
        rgb.clear();
        for p in &px {
            let a = u32::from(p[3]);
            rgb.extend(p[..3].iter().map(|c| ((u32::from(*c) * a + 255 * (255 - a) + 127) / 255) as u8));
        }
        frames += 1;
        enc.frame(&rgb).map_err(|e| e.to_string())
    });
    let done = drawn.map_err(CliError::Other).and_then(|()| enc.finish());
    if let Err(e) = done {
        let _ = std::fs::remove_file(&part);
        return Err(e);
    }
    std::fs::rename(&part, to)?;
    Ok(json!({"ok": true, "film": to, "frames": frames, "fps": fps, "width": w, "height": h}))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_film_that_is_not_ours_is_never_replaced() {
        let dir = tempfile::tempdir().unwrap();
        let psd = dir.path().join("trip.psd");
        assert_eq!(beside(&psd), dir.path().join("trip.mp4"));
        std::fs::write(dir.path().join("trip.mp4"), b"someone's own film").unwrap();
        assert_eq!(beside(&psd), dir.path().join("trip (film).mp4"));
        std::fs::write(dir.path().join("trip.mp4"), format!("....{OURS}....")).unwrap();
        assert_eq!(beside(&psd), dir.path().join("trip.mp4"));
    }
}
