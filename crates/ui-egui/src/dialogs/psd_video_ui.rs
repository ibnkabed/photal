//! IbnKabed build: PSD Options, asked by File › Save As and Save a Copy before a document with a video layer
//! is written as a PSD or PSB: every frame, or the shown one alone, with the size each comes to. The film is written beside a
//! file that keeps its frames ([`crate::Services::film`]).
//!
//! The save is parked in [`Prompt`] while the modal is up, like PDF Options. Scripts skip it by passing `psdVideo`.

use std::sync::{Arc, Mutex, PoisonError};

use photal_io::PsdVideo;

use crate::{ExportSettings, PhotalApp};

/// Past this a PSD cannot be written, and PSB is offered.
const PSD_LIMIT: u64 = 2_000_000_000;

/// A save waiting on the answer.
pub struct Prompt {
    doc: photal_doc::DocId,
    pub path: String,
    pub video: PsdVideo,
    /// Write a PSB instead, when the PSD would be too big.
    pub psb: bool,
    pub copy: bool,
    pub record: &'static str,
    /// The size with every frame, weighed on a worker.
    size: Arc<Mutex<Option<u64>>>,
}

pub fn wants_prompt(app: &PhotalApp, path: &str) -> bool {
    matches!(photal_engine::file_cmds::extension(path).as_deref(), Some("psd" | "psb"))
        && app.session.active().is_some_and(|st| photal_io::video_map::has_video(&st.doc))
}

/// Parks the save behind the prompt. A prompt already waiting is never replaced.
pub fn park(app: &mut PhotalApp, path: String, copy: bool, record: &'static str) -> Result<(), String> {
    if app.save_options_open() {
        return Err(crate::SAVE_OPTIONS_OPEN.into());
    }
    let doc = app.active_doc_id()?;
    let size = Arc::new(Mutex::new(None));
    if let Some(st) = app.session.active() {
        let (film, to) = (st.doc.clone(), size.clone());
        std::thread::spawn(move || {
            let bytes = photal_io::video_map::estimate(&film);
            *to.lock().unwrap_or_else(PoisonError::into_inner) = Some(bytes);
        });
    }
    app.psd_video = Some(Prompt { doc, path, video: PsdVideo::Frames, psb: false, copy, record, size });
    Ok(())
}

pub fn show(app: &mut PhotalApp, ctx: &egui::Context) {
    let Some(p) = &mut app.psd_video else { return };
    let (mut ok, mut cancel) = (false, false);
    let size = *p.size.lock().unwrap_or_else(PoisonError::into_inner);
    if size.is_none() {
        ctx.request_repaint_after(std::time::Duration::from_millis(200));
    }
    let too_big = size.is_some_and(|s| s > PSD_LIMIT) && photal_engine::file_cmds::extension(&p.path).as_deref() == Some("psd");
    let mut whole = p.video == PsdVideo::Frames;
    let modal = egui::Modal::new(egui::Id::unique("psd-video-options")).show(ctx, |ui| {
        crate::direction::reading_column_fit(ui, egui::Id::unique("psd-video-options"), |ui| {
            ui.set_max_width(420.0);
            ui.label(egui::RichText::new(tl!("Video in the PSD")).font(crate::theme::semibold(15.0)));
            ui.add_space(4.0);
            crate::widgets::hairline(ui);
            ui.add_space(8.0);
            ui.radio_value(&mut whole, true, tl!("Every frame, and the film beside it as MP4"));
            let weight = match size {
                Some(s) => crate::i18n::fmt(tl!("About {size}"), &[("size", &megabytes(s))]),
                None => tl!("Weighing the frames…").to_string(),
            };
            ui.weak(weight);
            ui.weak(tl!("The frames are layers with a frame animation, not Photoshop's own video layer."));
            ui.add_space(6.0);
            ui.radio_value(&mut whole, false, tl!("The shown frame only"));
            if too_big && whole {
                ui.add_space(6.0);
                crate::widgets::checkbox(ui, &mut p.psb, tl!("Save as PSB: a PSD cannot be this big"));
            }
            ui.add_space(12.0);
            let buttons =
                if crate::direction::is_rtl() { egui::Layout::left_to_right(egui::Align::Center) } else { egui::Layout::right_to_left(egui::Align::Center) };
            ui.with_layout(buttons, |ui| {
                ui.spacing_mut().item_spacing.x = 10.0;
                ok = crate::widgets::primary_button(ui, tl!("OK"), 84.0).clicked();
                cancel = crate::widgets::secondary_button(ui, tl!("Cancel"), 84.0).clicked();
            });
        });
    });
    cancel |= modal.should_close();
    p.video = if whole { PsdVideo::Frames } else { PsdVideo::Shown };
    // A focused button takes Enter as its click without consuming the key: Enter on Cancel cancels.
    if ok || (!cancel && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Enter))) {
        let Some(mut p) = app.psd_video.take() else { return };
        if p.psb && too_big && whole {
            p.path = format!("{}.psb", p.path.rsplit_once('.').map_or(p.path.as_str(), |(stem, _)| stem));
        }
        let settings = ExportSettings { psd_video: p.video, ..app.save_settings() };
        let mut step = if p.record == "file.save" { serde_json::json!({}) } else { serde_json::json!({"path": p.path}) };
        step["psdVideo"] = word(p.video).into();
        app.write_answered_save(ctx, p.doc, p.path, &settings, p.copy, (p.record, step));
    } else if cancel {
        app.psd_video = None;
        app.ui.status = tl!("Save canceled").into();
        app.ui.status_error = false;
    }
}

/// The answer as a recorded step says it.
pub(crate) fn word(v: PsdVideo) -> &'static str {
    match v {
        PsdVideo::Frames => "frames",
        PsdVideo::Shown => "shown",
    }
}

fn megabytes(bytes: u64) -> String {
    if bytes >= 1 << 30 { format!("{:.1} GB", bytes as f64 / f64::from(1 << 30)) } else { format!("{:.1} MB", bytes as f64 / f64::from(1 << 20)) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_a_document_with_a_video_layer_asks() {
        let mut app = PhotalApp::new(photal_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"width": 8, "height": 8})).unwrap();
        assert!(!wants_prompt(&app, "a.psd"));
        app.run("layer.videoLayers.newBlankVideoLayer", json!({})).unwrap();
        assert!(wants_prompt(&app, "a.PSD") && wants_prompt(&app, "a.psb") && !wants_prompt(&app, "a.png"));
        park(&mut app, "a.psd".into(), true, "file.saveAs").unwrap();
        assert!(app.save_options_open() && app.psd_video.as_ref().is_some_and(|p| p.video == PsdVideo::Frames));
        assert!(park(&mut app, "b.psd".into(), true, "file.saveAs").is_err(), "the waiting prompt stays");
    }
}
