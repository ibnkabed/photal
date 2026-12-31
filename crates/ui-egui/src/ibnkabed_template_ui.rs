//! IbnKabed build: File › New from Template, the ready designs of `photal-cli design --template`. The dialog
//! shows each with its picture; the one chosen is laid out by the desktop's transport ([`crate::Services::template`]) and opens
//! as a new document with its layers.

use std::sync::mpsc::{Receiver, TryRecvError, channel};

use egui::{RichText, vec2};
use photal_engine::ibnkabed_shelf as shelf;
use serde_json::{Value, json};

use crate::PhotalApp;
use crate::theme::Tokens;

pub const COMMAND: &str = "file.newFromTemplate";
const PICTURE: egui::Vec2 = vec2(150.0, 150.0);

/// The dialog, while it is open or its design is being made.
pub struct Dialog {
    chosen: String,
    arabic: bool,
    making: Option<Receiver<Result<Vec<u8>, String>>>,
}

fn lang(arabic: bool) -> &'static str {
    if arabic { "ar" } else { "en" }
}

/// Opens the dialog, or starts on `{"template", "lang"}` at once.
pub fn menu(app: &mut PhotalApp, id: &str, params: &Value) -> Option<Result<Value, String>> {
    if id != COMMAND {
        return None;
    }
    if app.services.template.is_none() {
        return Some(Err("templates need the desktop app".into()));
    }
    let arabic = params["lang"].as_str().map_or_else(crate::direction::is_rtl, |l| l == "ar");
    let mut d = Dialog { chosen: shelf::TEMPLATES[0].0.to_string(), arabic, making: None };
    if let Some(name) = params["template"].as_str() {
        if !shelf::TEMPLATES.iter().any(|(n, _)| *n == name) {
            return Some(Err(format!("no template \"{name}\"")));
        }
        d.chosen = name.to_string();
        d.making = start(app, &d);
    }
    app.template = Some(d);
    Some(Ok(json!({"dialog": COMMAND})))
}

fn start(app: &PhotalApp, d: &Dialog) -> Option<Receiver<Result<Vec<u8>, String>>> {
    let make = app.services.template.clone()?;
    let (tx, rx) = channel();
    let (name, lang) = (d.chosen.clone(), lang(d.arabic));
    std::thread::spawn(move || {
        let _ = tx.send(make(&name, lang));
    });
    Some(rx)
}

/// The design arrived: a new document, unsaved, named after its template.
fn arrive(app: &mut PhotalApp, name: &str, made: Result<Vec<u8>, String>) {
    let opened = made.and_then(|bytes| photal_io::import(&format!("{name}.pcraft"), &bytes).map_err(|e| e.to_string()));
    match opened {
        Ok(r) => {
            let mut doc = r.document;
            doc.name = name.to_string();
            app.session.open_document(doc, None);
            app.sync_views();
            app.ui.status = String::new();
            app.ui.status_error = false;
        }
        Err(e) => {
            app.ui.status = e;
            app.ui.status_error = true;
        }
    }
}

/// The template's picture, read once from the files beside the program.
fn picture(ui: &egui::Ui, name: &str, lang: &str) -> Option<egui::TextureHandle> {
    let id = egui::Id::unique(("ibnkabed-template", name, lang));
    if let Some(known) = ui.data(|d| d.get_temp::<Option<egui::TextureHandle>>(id)) {
        return known;
    }
    let made = shelf::template_picture(name, lang)
        .and_then(|p| std::fs::read(p).ok())
        .and_then(|b| photal_codecs::decode(&b).ok())
        .map(|i| egui::ColorImage::from_rgba_unmultiplied([i.width() as usize, i.height() as usize], &i.to_rgba8()))
        .map(|img| ui.ctx().load_texture(name, img, egui::TextureOptions::LINEAR));
    ui.data_mut(|d| d.insert_temp(id, made.clone()));
    made
}

/// What a template is, in the window's language.
fn about(name: &str) -> String {
    let lang = lang(crate::direction::is_rtl());
    shelf::template(name).and_then(Result::ok).and_then(|t| t.about.get(lang).cloned()).unwrap_or_else(|| name.to_string())
}

pub fn show(app: &mut PhotalApp, ctx: &egui::Context) {
    let Some(mut d) = app.template.take() else { return };
    if let Some(rx) = &d.making {
        match rx.try_recv() {
            Ok(made) => return arrive(app, &d.chosen, made),
            Err(TryRecvError::Disconnected) => return arrive(app, &d.chosen, Err("the design was not made".into())),
            Err(TryRecvError::Empty) => ctx.request_repaint_after(std::time::Duration::from_millis(100)),
        }
    }
    let t = Tokens::get(ctx);
    let (mut ok, mut cancel) = (false, false);
    let modal = egui::Modal::new(egui::Id::unique("new-from-template")).show(ctx, |ui| {
        crate::direction::reading_column_fit(ui, egui::Id::unique("new-from-template"), |ui| {
            ui.set_width(4.0 * (PICTURE.x + 18.0) + 16.0);
            ui.label(RichText::new(tl!("New from Template")).font(crate::theme::semibold(15.0)));
            ui.add_space(4.0);
            crate::widgets::hairline(ui);
            ui.add_space(8.0);
            ui.add_enabled_ui(d.making.is_none(), |ui| {
                egui::ScrollArea::vertical().max_height((ctx.content_rect().height() - 220.0).clamp(160.0, 560.0)).auto_shrink([false, true]).show(ui, |ui| {
                    for row in shelf::TEMPLATES.chunks(4) {
                        ui.horizontal_top(|ui| {
                            for (name, _) in row {
                                crate::direction::vertical(ui, |ui| {
                                    ui.set_width(PICTURE.x + 8.0);
                                    let (rect, answer) = ui.allocate_exact_size(PICTURE + vec2(8.0, 8.0), egui::Sense::click());
                                    let selected = d.chosen == *name;
                                    crate::icons::button_chrome(ui, rect, selected, answer.hovered());
                                    if let Some(p) = picture(ui, name, lang(d.arabic)) {
                                        let size = p.size_vec2();
                                        let fit = size * (PICTURE.x / size.x).min(PICTURE.y / size.y);
                                        let whole = egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0));
                                        ui.painter().image(p.id(), egui::Rect::from_center_size(rect.center(), fit), whole, egui::Color32::WHITE);
                                    }
                                    let what = about(name);
                                    answer.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, what.as_str()));
                                    ui.label(RichText::new(what).color(if selected { t.text } else { t.text_dim }).size(11.0));
                                    if answer.clicked() {
                                        d.chosen = (*name).to_string();
                                    }
                                    ok |= answer.double_clicked();
                                });
                            }
                        });
                        ui.add_space(6.0);
                    }
                });
                ui.add_space(6.0);
                crate::widgets::checkbox(ui, &mut d.arabic, tl!("Arabic layout"));
            });
            ui.add_space(10.0);
            let buttons =
                if crate::direction::is_rtl() { egui::Layout::left_to_right(egui::Align::Center) } else { egui::Layout::right_to_left(egui::Align::Center) };
            ui.with_layout(buttons, |ui| {
                ui.spacing_mut().item_spacing.x = 10.0;
                ui.add_enabled_ui(d.making.is_none(), |ui| ok |= crate::widgets::primary_button(ui, tl!("Create"), 84.0).clicked());
                cancel = crate::widgets::secondary_button(ui, tl!("Cancel"), 84.0).clicked();
                if d.making.is_some() {
                    ui.add(egui::Spinner::new());
                    ui.label(tl!("Making the design…"));
                }
            });
        });
    });
    // Closing while a design is made lets its answer go: nothing opens.
    if cancel || modal.should_close() {
        return;
    }
    if ok && d.making.is_none() {
        d.making = start(app, &d);
    }
    app.template = Some(d);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_template_opens_as_a_new_unsaved_document() {
        let made = std::sync::Arc::new(|name: &str, lang: &str| {
            assert_eq!((name, lang), ("quote", "ar"));
            let doc = photal_doc::Document::new("x", photal_geom::Size { width: 30, height: 20 }, photal_color::ColorMode::Rgb, photal_color::SampleType::U8);
            photal_format::save_to_bytes(&doc, &Default::default()).map_err(|e| e.to_string())
        });
        let services = crate::Services { template: Some(made), ..Default::default() };
        let mut app = PhotalApp::new(photal_engine::Session::new(), services);
        assert!(menu(&mut app, COMMAND, &json!({"template": "none"})).unwrap().is_err());
        menu(&mut app, COMMAND, &json!({"template": "quote", "lang": "ar"})).unwrap().unwrap();
        let ctx = egui::Context::default();
        PhotalApp::setup_context(&ctx, Default::default());
        for _ in 0..200 {
            ctx.run_ui(Default::default(), |ui| show(&mut app, ui.ctx())).textures_delta.clear();
            if app.template.is_none() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let st = app.session.active().unwrap();
        assert_eq!((st.doc.name.as_str(), st.doc.size.width, st.path.is_none()), ("quote", 30, true));
    }
}
