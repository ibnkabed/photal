//! IbnKabed build: the window side of the AI commands (`photal_engine::ibnkabed_ai_cmds`). A command whose free model is not on
//! this machine yet first asks to download it ([`intercept`], [`show`]) and runs once it is here. Expand Canvas asks for its
//! border and Enlarge for its scale; [`tick`] applies a finished request and reports it in the status bar, and a running one
//! shows its time with a Cancel button.

use std::sync::atomic::Ordering;
use std::sync::mpsc::{Receiver, TryRecvError};

use egui::RichText;
use photal_engine::ibnkabed_ai_cmds::{Stop, ToolModel, model_of};
use serde_json::{Map, Value, json};

use crate::PhotalApp;
use crate::state::DialogKind;
use crate::theme::Tokens;

const EXPAND: &str = "ai.expand";
const UPSCALE: &str = "ai.upscale";
const OBJECT_AWARE: &str = "ai.objectMatte";

/// A download's news, from [`crate::Services::ai_download`].
pub enum Download {
    /// Bytes here so far.
    Received(u64),
    Done(Result<(), String>),
}

/// A command waiting for its model: the question, then the download.
pub struct Offer {
    id: String,
    params: Value,
    model: &'static ToolModel,
    coming: Option<(Receiver<Download>, Stop)>,
    received: u64,
    error: Option<String>,
}

impl Drop for Offer {
    /// Closing the question stops its download.
    fn drop(&mut self) {
        if let Some((_, stop)) = &self.coming {
            stop.store(true, Ordering::Relaxed);
        }
    }
}

/// Opens the dialog of a parameterless Expand Canvas or Enlarge; anything else is not handled here.
pub fn menu(app: &mut PhotalApp, id: &str, params: &Value) -> Option<Result<Value, String>> {
    if ![EXPAND, UPSCALE].contains(&id) || params.as_object().is_some_and(|m| m.keys().any(|k| !k.starts_with("__"))) {
        return None;
    }
    // A command that can't run now says why, instead of opening a dialog it would then refuse.
    if let Err(why) = enabled(app, id) {
        return Some(Err(why));
    }
    let mut f = Map::new();
    f.insert("__command".into(), json!(id));
    f.insert("__form".into(), json!(true));
    let (label, field, text, value) =
        if id == UPSCALE { ("Enlarge (AI)…", "scale", tl!("Times larger (2 or 4)"), 2) } else { ("Expand Canvas (AI)…", "pixels", tl!("Pixels to add on each side"), 256) };
    f.insert("__label".into(), json!(label));
    f.insert("__order".into(), json!([field]));
    f.insert("__labels".into(), json!({ field: text }));
    f.insert("__choices".into(), json!({}));
    f.insert("__hints".into(), json!({}));
    f.insert(field.into(), json!(value));
    Some(Ok(json!({ "dialog": app.ui.open_dialog(DialogKind::Command, f) })))
}

fn enabled(app: &PhotalApp, id: &str) -> Result<(), String> {
    photal_engine::command_specs().iter().find(|s| s.id == id).map_or(Ok(()), |s| (s.enabled)(&app.session))
}

/// A command whose model is missing asks for it instead of running. One that could not run anyway is left to say why.
pub fn intercept(app: &mut PhotalApp, id: &str, params: &Value) -> Option<Result<Value, String>> {
    let model = model_of(id, params).filter(|_| app.services.ai_download.is_some())?;
    if enabled(app, id).is_err() || model.is_here() {
        return None;
    }
    app.ai_offer = Some(Offer { id: id.to_string(), params: params.clone(), model, coming: None, received: 0, error: None });
    Some(Ok(json!({"dialog": "ai.model", "model": model.id})))
}

/// The question whether to download a model, and its download.
pub fn show(app: &mut PhotalApp, ctx: &egui::Context) {
    let Some(mut o) = app.ai_offer.take() else { return };
    if news(&mut o) {
        let (id, params) = (std::mem::take(&mut o.id), std::mem::take(&mut o.params));
        let ran = if id == OBJECT_AWARE { crate::select_mask_ui::object_aware(app) } else { app.run(&id, params).map(|_| ()) };
        if let Err(e) = ran {
            app.ui.status = tl!(&e).to_string();
            app.ui.status_error = true;
        }
        return;
    }
    if o.coming.is_some() {
        ctx.request_repaint_after(std::time::Duration::from_millis(100));
    }
    let t = Tokens::get(ctx);
    let (mut get, mut cancel) = (false, false);
    let modal = egui::Modal::new(egui::Id::unique("ai-model")).show(ctx, |ui| {
        crate::direction::reading_column_fit(ui, egui::Id::unique("ai-model"), |ui| {
            ui.set_width(430.0);
            ui.label(RichText::new(tl!("Download a free AI model?")).font(crate::theme::semibold(15.0)));
            ui.add_space(4.0);
            crate::widgets::hairline(ui);
            ui.add_space(8.0);
            let size = megabytes(o.model.bytes);
            ui.label(crate::i18n::fmt(tl!("This tool needs the model {model} ({size}). It is downloaded once from Hugging Face."), &[("model", o.model.title), ("size", &size)]));
            ui.add_space(4.0);
            ui.label(tl!("After that it works on this computer without the internet, and no picture leaves it."));
            ui.add_space(4.0);
            ui.label(RichText::new(format!("{} · {}", o.model.licence, o.model.page.trim_start_matches("https://"))).color(t.text_faint).size(11.0));
            ui.add_space(8.0);
            if o.coming.is_some() {
                let part = o.received as f32 / o.model.bytes.max(1) as f32;
                ui.add(egui::ProgressBar::new(part).text(format!("{} / {size}", megabytes(o.received))));
            }
            if let Some(e) = &o.error {
                ui.label(RichText::new(crate::i18n::fmt(tl!("The download failed: {error}"), &[("error", e)])).color(t.danger));
            }
            ui.add_space(8.0);
            let buttons =
                if crate::direction::is_rtl() { egui::Layout::left_to_right(egui::Align::Center) } else { egui::Layout::right_to_left(egui::Align::Center) };
            ui.with_layout(buttons, |ui| {
                ui.spacing_mut().item_spacing.x = 10.0;
                ui.add_enabled_ui(o.coming.is_none(), |ui| get = crate::widgets::primary_button(ui, tl!("Download"), 96.0).clicked());
                cancel = crate::widgets::secondary_button(ui, tl!("Cancel"), 84.0).clicked();
            });
        });
    });
    if cancel || modal.should_close() {
        return;
    }
    if get && let Some(start) = &app.services.ai_download {
        let stop = Stop::default();
        o.error = None;
        o.received = 0;
        match start(o.model.id, stop.clone()) {
            Ok(rx) => o.coming = Some((rx, stop)),
            Err(e) => o.error = Some(e),
        }
        ctx.request_repaint();
    }
    app.ai_offer = Some(o);
}

/// Takes what the download said; true once the model is here.
fn news(o: &mut Offer) -> bool {
    let Some((rx, _)) = &o.coming else { return false };
    let end = loop {
        match rx.try_recv() {
            Ok(Download::Received(n)) => o.received = n,
            Ok(Download::Done(r)) => break r,
            Err(TryRecvError::Empty) => return false,
            Err(TryRecvError::Disconnected) => break Err("the download stopped".into()),
        }
    };
    o.coming = None;
    o.error = end.err();
    o.error.is_none()
}

pub(crate) fn megabytes(bytes: u64) -> String {
    format!("{} MB", bytes.div_ceil(1_000_000))
}

/// Applies a finished request (once) and keeps the window drawing while one runs.
pub fn tick(app: &mut PhotalApp, ctx: &egui::Context) {
    if let Some(outcome) = photal_engine::ibnkabed_ai_cmds::poll(&mut app.session) {
        crate::select_mask_ui::object_aware_done(app, &outcome);
        match outcome {
            Ok(_) => {
                app.ui.status = tl!("The AI result was added").to_string();
                app.ui.status_error = false;
            }
            Err(e) => {
                app.ui.status = crate::i18n::fmt(tl!("AI request failed: {error}"), &[("error", &e)]);
                app.ui.status_error = true;
            }
        }
    }
    if let Some(label) = app.session.ai.running() {
        app.ui.status = crate::i18n::fmt(tl!("{name}: working…"), &[("name", tl!(label))]);
        app.ui.status_error = false;
        working(app, ctx, label);
        ctx.request_repaint_after(std::time::Duration::from_millis(250));
    }
}

/// The running request over the canvas's foot: its name, how long it has worked, and Cancel.
fn working(app: &mut PhotalApp, ctx: &egui::Context, label: &str) {
    let seconds = app.session.ai.seconds().unwrap_or(0);
    if seconds < 1 {
        return;
    }
    let mut cancel = false;
    egui::Area::new(egui::Id::unique("ai-working")).order(egui::Order::Foreground).anchor(egui::Align2::CENTER_BOTTOM, [0.0, -48.0]).show(ctx, |ui| {
        egui::Frame::popup(ui.style()).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.add(egui::Spinner::new());
                ui.label(crate::i18n::fmt(tl!("{name}: working…"), &[("name", tl!(label))]));
                ui.monospace(format!("{}:{:02}", seconds / 60, seconds % 60));
                cancel = crate::widgets::secondary_button(ui, tl!("Cancel"), 0.0).clicked();
            });
        });
    });
    if cancel && app.session.ai.cancel() {
        crate::select_mask_ui::object_aware_done(app, &Err("Cancelled".into()));
        app.ui.status = tl!("Cancelled").to_string();
        app.ui.status_error = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    fn app() -> PhotalApp {
        let services = crate::Services {
            ai_request: Some(Box::new(|_, _| {
                let (_tx, rx) = mpsc::channel();
                Ok(rx)
            })),
            ..Default::default()
        };
        let mut app = PhotalApp::new(photal_engine::Session::new(), services);
        app.run("file.new", json!({"width": 64, "height": 64})).unwrap();
        app
    }

    #[test]
    fn enlarge_asks_for_its_scale_and_expand_for_its_border() {
        let mut app = app();
        assert!(menu(&mut app, "ai.fill", &json!({})).is_none(), "nothing to ask");
        for (id, field, value) in [(UPSCALE, "scale", 2), (EXPAND, "pixels", 256)] {
            let opened = menu(&mut app, id, &json!({})).unwrap().unwrap();
            let fields = app.ui.dialog_mut(opened["dialog"].as_u64().unwrap()).unwrap().fields.clone();
            assert_eq!(fields[field].as_i64(), Some(value));
            assert!(menu(&mut app, id, &json!({field: 4})).is_none(), "params skip the dialog");
        }
        assert!(menu(&mut app, "file.new", &json!({})).is_none());
    }

    #[test]
    fn a_missing_model_is_asked_for_and_the_command_waits_for_it() {
        let mut app = app();
        let model = model_of("ai.selectSubject", &json!({})).unwrap();
        if model.is_here() {
            return; // Downloaded on this machine: nothing would be asked.
        }
        assert!(intercept(&mut app, "ai.selectSubject", &json!({})).is_none(), "no way to download: the command itself answers");
        let (tx, rx) = mpsc::channel();
        let once = std::sync::Mutex::new(Some(rx));
        app.services.ai_download = Some(Box::new(move |id, _| {
            assert_eq!(id, "cutout");
            once.lock().unwrap().take().ok_or_else(|| "twice".to_string())
        }));
        app.run("ai.selectSubject", json!({})).unwrap();
        assert!(!app.session.ai.busy() && app.ai_offer.is_some(), "asked first, not run");
        let start = app.services.ai_download.as_ref().unwrap()("cutout", Stop::default()).unwrap();
        let o = app.ai_offer.as_mut().unwrap();
        o.coming = Some((start, Stop::default()));
        tx.send(Download::Received(5)).unwrap();
        assert!(!news(o) && o.received == 5);
        tx.send(Download::Done(Err("no network".into()))).unwrap();
        assert!(!news(o) && o.error.as_deref() == Some("no network") && o.coming.is_none(), "a failure can be tried again");
        assert!(intercept(&mut app, "ai.fill", &json!({})).is_none(), "no selection: the command says so itself");
        assert!(intercept(&mut app, "file.new", &json!({})).is_none());
    }

    #[test]
    fn the_ai_commands_sit_beside_their_classical_twins() {
        let app = app();
        let items = crate::menus::menu_items(&app);
        let at = |id: &str| items.iter().position(|i| i.id == id).unwrap();
        assert_eq!(at("ai.fill"), at("edit.contentAwareFill") + 1);
        assert_eq!(at("ai.upscale"), at("image.imageSize") + 1);
        assert!(items.iter().any(|i| i.id == "ai.removeBackground" && i.path == ["Layer"]));
        assert!(
            (1..=2).contains(&at("ai.selectSubject").abs_diff(at("select.subject"))) && (1..=2).contains(&at("ai.selectObject").abs_diff(at("select.subject")))
        );
    }
}
