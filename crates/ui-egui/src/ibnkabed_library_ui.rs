//! IbnKabed build: Window › Libraries, the panel over the local libraries of colours,
//! patterns, pictures and layers (`photal_engine::ibnkabed_library_cmds`).

use egui::{RichText, vec2};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::PhotalApp;
use crate::theme::Tokens;

/// The kinds of picture "Add picture" offers.
const PICTURES: [&str; 12] = ["png", "jpg", "jpeg", "webp", "tif", "tiff", "psd", "svg", "heic", "jxl", "bmp", "exr"];
/// How often the open panel looks for files that changed on disk.
const REFRESH: std::time::Duration = std::time::Duration::from_secs(3);

/// What the name field of the panel is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Naming {
    NewLibrary,
    Library,
    Item,
}

/// View state of the panel.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct LibrariesUi {
    pub open: bool,
    /// The library shown.
    pub library: String,
    /// The item selected: its name and kind.
    #[serde(skip)]
    selected: Option<(String, String)>,
    #[serde(skip)]
    naming: Option<(Naming, String)>,
    /// Removing asks first: a file taken from the folder does not come back.
    #[serde(skip)]
    removing: bool,
    /// The search in a read-only library of icons: the words, the weight, and what the last one found for which question.
    #[serde(skip)]
    query: String,
    weight: String,
    #[serde(skip)]
    found: Option<(Value, Value)>,
    /// The last `library.list`, and when it was read.
    #[serde(skip)]
    listed: Option<(std::time::Instant, Value)>,
    /// The user's own libraries seen last: one made since is shown at once.
    own: Vec<String>,
}

/// The listing is a cache of the disk, not a view setting.
impl PartialEq for LibrariesUi {
    fn eq(&self, other: &Self) -> bool {
        (self.open, &self.library) == (other.open, &other.library)
    }
}

/// What the user asked for in one frame.
enum Act {
    Run(&'static str, Value),
    AddPicture,
}

/// Icons shown at once; more are found by more words.
const SHOWN: u64 = 240;

/// The icons that answer the search, read again only when the question changes.
fn found(app: &mut PhotalApp, st: &mut LibrariesUi) -> Value {
    let asked = json!({"library": st.library, "query": st.query, "weight": st.weight, "limit": SHOWN});
    if let Some((q, v)) = &st.found
        && *q == asked
    {
        return v.clone();
    }
    let v = app.session.execute("library.search", asked.clone()).unwrap_or(Value::Null);
    st.found = Some((asked, v.clone()));
    v
}

/// The search field and the weight of a library of icons.
fn search_row(ui: &mut egui::Ui, st: &mut LibrariesUi, weights: &[String]) {
    ui.horizontal(|ui| {
        ui.add(egui::TextEdit::singleline(&mut st.query).desired_width(130.0).hint_text(tl!("Search icons"))).accessible_name(tl!("Search icons"));
        let options: Vec<(String, &str)> = weights.iter().map(|w| (w.clone(), w.as_str())).collect();
        crate::widgets::dropdown_literal(ui, "library-weight", tl!("Weight"), &mut st.weight, &options, 100.0);
    });
}

/// The icon's drawing in the panel's text colour, drawn once.
fn icon_picture(ui: &egui::Ui, src: &str) -> Option<egui::TextureHandle> {
    const SIDE: u32 = 64;
    let id = egui::Id::unique(("ibnkabed-shelf-icon", src));
    if let Some(known) = ui.data(|d| d.get_temp::<Option<egui::TextureHandle>>(id)) {
        return known;
    }
    let made = photal_engine::ibnkabed_shelf::icon(src).and_then(|i| photal_engine::ibnkabed_shelf::svg(&i)).ok().and_then(|bytes| {
        // The sets draw in `currentColor`: white, so the tint is the theme's.
        let white = String::from_utf8(bytes).ok()?.replace("currentColor", "#ffffff");
        let img = egui_extras::image::load_svg_bytes_with_size(white.as_bytes(), egui::load::SizeHint::Width(SIDE), &Default::default()).ok()?;
        Some(ui.ctx().load_texture(src, img, egui::TextureOptions::LINEAR))
    });
    ui.data_mut(|d| d.insert_temp(id, made.clone()));
    made
}

/// The icons as a grid. One clicked is selected, one double-clicked is used.
fn icon_grid(ui: &mut egui::Ui, st: &mut LibrariesUi, icons: &[Value]) -> Option<Act> {
    const CELL: f32 = 34.0;
    let mut act = None;
    let tint = ui.visuals().text_color();
    let across = ((ui.available_width() / CELL).floor() as usize).max(1);
    let rows = icons.len().div_ceil(across);
    ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
    egui::ScrollArea::vertical().max_height(260.0).auto_shrink([false, true]).show_rows(ui, CELL, rows, |ui, shown| {
        for row in shown {
            ui.horizontal(|ui| {
                for icon in icons.iter().skip(row * across).take(across) {
                    let src = text(icon, "item");
                    let selected = st.selected.as_ref().is_some_and(|(n, _)| n == src);
                    let (rect, answer) = ui.allocate_exact_size(vec2(CELL, CELL), egui::Sense::click());
                    crate::icons::button_chrome(ui, rect.shrink(2.0), selected, answer.hovered());
                    if let Some(t) = icon_picture(ui, src) {
                        let whole = egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0));
                        ui.painter().image(t.id(), rect.shrink(7.0), whole, tint);
                    }
                    answer.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, src));
                    let answer = answer.on_hover_text(src);
                    if answer.clicked() {
                        st.selected = Some((src.to_string(), "image".into()));
                    }
                    if answer.double_clicked() {
                        act = Some(Act::Run("library.place", json!({"library": st.library, "item": src})));
                    }
                }
            });
        }
    });
    act
}

/// Runs a library command, saying why in the status bar when it fails, and reads the list again.
fn run(app: &mut PhotalApp, id: &str, params: Value) -> Option<Value> {
    let result = app.run(id, params);
    app.ui.analysis.libraries.listed = None;
    app.ui.status_error = result.is_err();
    match result {
        Ok(v) => Some(v),
        Err(e) => {
            app.ui.status = e;
            None
        }
    }
}

/// The libraries, read again when they are older than [`REFRESH`].
fn listing(app: &mut PhotalApp) -> Vec<Value> {
    let st = &app.ui.analysis.libraries;
    let fresh = st.listed.as_ref().filter(|(at, _)| at.elapsed() < REFRESH).map(|(_, v)| v.clone());
    let v = fresh.unwrap_or_else(|| {
        let v = app.session.execute("library.list", json!({})).unwrap_or(Value::Null);
        app.ui.analysis.libraries.listed = Some((std::time::Instant::now(), v.clone()));
        v
    });
    v["libraries"].as_array().cloned().unwrap_or_default()
}

fn text<'a>(v: &'a Value, key: &str) -> &'a str {
    v.get(key).and_then(Value::as_str).unwrap_or_default()
}

fn item_row(ui: &mut egui::Ui, item: &Value, selected: bool) -> egui::Response {
    ui.horizontal(|ui| {
        let color: Vec<f32> = item["color"].as_array().into_iter().flatten().filter_map(Value::as_f64).map(|c| c as f32).collect();
        if let [r, g, b, _] = color[..] {
            let (rect, _) = ui.allocate_exact_size(vec2(18.0, 18.0), egui::Sense::hover());
            let byte = |c: f32| (c.clamp(0.0, 1.0) * 255.0).round() as u8;
            ui.painter().rect_filled(rect.shrink(1.0), 2.0, egui::Color32::from_rgb(byte(r), byte(g), byte(b)));
        } else {
            let (icon, name) = match text(item, "kind") {
                "pattern" => ("grid-3x3", tl!("Pattern")),
                "layer" => ("layers", tl!("Layers")),
                "color" => ("palette", tl!("Color")),
                _ => ("image", tl!("Picture File")),
            };
            crate::icons::button(ui, icon, 18.0, false, name);
        }
        ui.selectable_label(selected, RichText::new(text(item, "name")).size(11.0))
    })
    .inner
}

/// The field that names a new library, or renames the library or the selected item.
fn name_field(ui: &mut egui::Ui, st: &mut LibrariesUi) -> Option<Act> {
    let (naming, mut name) = st.naming.clone()?;
    let mut done = false;
    let mut cancel = false;
    ui.horizontal(|ui| {
        let field = ui.add(egui::TextEdit::singleline(&mut name).desired_width(150.0).hint_text(tl!("Name"))).accessible_name(tl!("Name"));
        done = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        done |= crate::icons::button(ui, "check", 22.0, false, tl!("OK")).clicked();
        cancel = crate::icons::button(ui, "x", 22.0, false, tl!("Cancel")).clicked();
    });
    st.naming = (!done && !cancel).then(|| (naming, name.clone()));
    if !done || name.trim().is_empty() {
        return None;
    }
    let library = st.library.clone();
    Some(match naming {
        Naming::NewLibrary => Act::Run("library.new", json!({"name": name})),
        Naming::Library => Act::Run("library.rename", json!({"library": library, "name": name})),
        Naming::Item => {
            let (item, kind) = st.selected.clone()?;
            Act::Run("library.rename", json!({"library": library, "item": item, "kind": kind, "name": name}))
        }
    })
}

/// The buttons under the list: what goes in, and what the selected item is used for.
fn buttons(ui: &mut egui::Ui, st: &mut LibrariesUi, has_doc: bool) -> Option<Act> {
    let mut act = None;
    let library = st.library.clone();
    let add = |kind: &str| Some(Act::Run("library.add", json!({"library": library, "kind": kind})));
    ui.horizontal(|ui| {
        if crate::icons::button(ui, "palette", 22.0, false, tl!("Add the foreground color")).clicked() {
            act = add("color");
        }
        if ui.add_enabled_ui(has_doc, |ui| crate::icons::button(ui, "layers", 22.0, false, tl!("Add the selected layers"))).inner.clicked() {
            act = add("layer");
        }
        if crate::icons::button(ui, "image", 22.0, false, tl!("Add a picture…")).clicked() {
            act = Some(Act::AddPicture);
        }
        let Some((item, kind)) = st.selected.clone() else { return };
        ui.separator();
        let of_item = json!({"library": library, "item": item, "kind": kind});
        let placed = matches!(kind.as_str(), "image" | "layer");
        if ui.add_enabled_ui(has_doc || !placed, |ui| crate::icons::button(ui, "plus", 22.0, false, tl!("Use"))).inner.clicked() {
            act = Some(Act::Run("library.place", of_item.clone()));
        }
        if ui.add_enabled_ui(has_doc && placed, |ui| crate::icons::button(ui, "link", 22.0, false, tl!("Place Linked"))).inner.clicked() {
            let mut linked = of_item;
            linked["linked"] = json!(true);
            act = Some(Act::Run("library.place", linked));
        }
        if crate::icons::button(ui, "pencil", 22.0, false, tl!("Rename")).clicked() {
            st.naming = Some((Naming::Item, item));
        }
        if crate::icons::button(ui, "trash", 22.0, false, tl!("Remove from the library")).clicked() {
            st.removing = true;
        }
    });
    act
}

/// Under a read-only library: only what the selected item is used for.
fn use_button(ui: &mut egui::Ui, st: &LibrariesUi, has_doc: bool) -> Option<Act> {
    let (item, _) = st.selected.as_ref()?;
    let mut act = None;
    ui.horizontal(|ui| {
        if ui.add_enabled_ui(has_doc, |ui| crate::icons::button(ui, "plus", 22.0, false, tl!("Use"))).inner.clicked() {
            act = Some(Act::Run("library.place", json!({"library": st.library, "item": item})));
        }
        ui.label(RichText::new(item).size(11.0));
    });
    act
}

/// "Remove?" for the selected item, or for the library itself when nothing is selected.
fn confirm_removal(ui: &mut egui::Ui, st: &mut LibrariesUi) -> Option<Act> {
    let mut act = None;
    ui.horizontal(|ui| {
        let name = st.selected.as_ref().map_or(&st.library, |(n, _)| n);
        ui.label(RichText::new(crate::i18n::fmt(tl!("Remove “{name}” for good?"), &[("name", name)])).size(11.0));
        if crate::widgets::secondary_button(ui, tl!("Remove"), 0.0).clicked() {
            let mut p = json!({"library": st.library});
            if let Some((item, kind)) = st.selected.take() {
                p["item"] = json!(item);
                p["kind"] = json!(kind);
            }
            act = Some(Act::Run("library.remove", p));
            st.removing = false;
        }
        if crate::widgets::secondary_button(ui, tl!("Cancel"), 0.0).clicked() {
            st.removing = false;
        }
    });
    act
}

/// The library's name, and the buttons that make, rename and remove one.
fn library_row(ui: &mut egui::Ui, st: &mut LibrariesUi, names: &[String], empty: bool, fixed: bool) {
    ui.horizontal(|ui| {
        if !names.is_empty() {
            let options: Vec<(String, &str)> = names.iter().map(|n| (n.clone(), n.as_str())).collect();
            if crate::widgets::dropdown_literal(ui, "library", tl!("Library"), &mut st.library, &options, 150.0) {
                st.selected = None;
                st.removing = false;
            }
        }
        if crate::icons::button(ui, "folder-plus", 22.0, false, tl!("New library")).clicked() {
            st.naming = Some((Naming::NewLibrary, String::new()));
        }
        if !names.is_empty() && !fixed {
            if crate::icons::button(ui, "pencil", 22.0, false, tl!("Rename the library")).clicked() {
                st.naming = Some((Naming::Library, st.library.clone()));
            }
            // A library goes once it is empty, so its items are never lost with it.
            if ui.add_enabled_ui(empty, |ui| crate::icons::button(ui, "trash", 22.0, false, tl!("Remove the empty library"))).inner.clicked() {
                st.selected = None;
                st.removing = true;
            }
        }
    });
}

fn add_picture(app: &mut PhotalApp) {
    let library = app.ui.analysis.libraries.library.clone();
    let initial_dir = crate::file_dialog::last_used_dir(&app.ui.recent_files);
    let extensions = Some(PICTURES.iter().map(|e| (*e).to_string()).collect());
    let request = crate::file_dialog::FileDialogRequest::Open { multiple: false, initial_dir, extensions };
    let asked = app.ask_file(request, move |app, answer| {
        if let crate::file_dialog::FileDialogAnswer::Paths(paths) = answer
            && let Some(path) = paths.first()
        {
            run(app, "library.add", json!({"library": library, "kind": "image", "path": path}));
        }
        Ok(Value::Null)
    });
    if let Err(e) = asked
        && e != "cancelled"
    {
        app.ui.status = e;
    }
}

/// Draws the panel when it is open.
pub(crate) fn window(app: &mut PhotalApp, ctx: &egui::Context) {
    if !app.ui.analysis.libraries.open {
        return;
    }
    let libraries = listing(app);
    let names: Vec<String> = libraries.iter().map(|l| text(l, "name").to_string()).collect();
    let mut st = std::mem::take(&mut app.ui.analysis.libraries);
    let own: Vec<String> = libraries.iter().filter(|l| l["readOnly"] != true).map(|l| text(l, "name").to_string()).collect();
    if st.open && own != st.own {
        if let Some(new) = own.iter().find(|n| !st.own.contains(n)).filter(|_| !st.library.is_empty()) {
            st.library = new.clone();
            st.selected = None;
        }
        st.own = own;
    }
    if !names.contains(&st.library) {
        st.library = names.first().cloned().unwrap_or_default();
        st.selected = None;
    }
    let shown = libraries.iter().find(|l| text(l, "name") == st.library);
    let items = shown.and_then(|l| l["items"].as_array().cloned()).unwrap_or_default();
    let fixed = shown.is_some_and(|l| l["readOnly"] == true);
    let weights: Vec<String> = shown.and_then(|l| l["weights"].as_array()).into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect();
    if !weights.is_empty() && !weights.contains(&st.weight) {
        st.weight = weights.iter().find(|w| matches!(w.as_str(), "regular" | "outline")).cloned().unwrap_or_default();
    }
    let icons = if weights.is_empty() { Value::Null } else { found(app, &mut st) };
    let has_doc = app.session.active().is_some();
    let t = Tokens::get(ctx);
    let mut act = None;
    let mut close = false;
    crate::analysis_ui::panel_window(app, ctx, "libraries-panel", tl!("Libraries"), vec2(-40.0, 120.0), 270.0, |ui| {
        close = crate::analysis_ui::title_row(ui, tl!("Libraries"));
        library_row(ui, &mut st, &names, items.is_empty(), fixed);
        act = name_field(ui, &mut st);
        // The ready ones (icons, textures) are nobody's own library yet.
        if libraries.iter().all(|l| l["readOnly"] == true) {
            ui.label(RichText::new(tl!("Make a library to keep colors, patterns, pictures and layers for every document.")).color(t.text_dim).size(11.0));
        }
        if names.is_empty() {
            return;
        }
        crate::widgets::hairline(ui);
        if !weights.is_empty() {
            search_row(ui, &mut st, &weights);
            let list = icons["items"].as_array().map(Vec::as_slice).unwrap_or_default();
            let count = crate::i18n::fmt(tl!("{n} of {all} icons"), &[("n", &list.len().to_string()), ("all", &icons["found"].to_string())]);
            act = icon_grid(ui, &mut st, list).or(act.take());
            ui.label(RichText::new(count).color(t.text_dim).size(11.0));
            crate::widgets::hairline(ui);
            act = use_button(ui, &st, has_doc).or(act.take());
            return;
        }
        egui::ScrollArea::vertical().max_height(260.0).auto_shrink([false, true]).show(ui, |ui| {
            for item in &items {
                let key = (text(item, "name").to_string(), text(item, "kind").to_string());
                let row = item_row(ui, item, st.selected.as_ref() == Some(&key));
                if row.double_clicked() {
                    act = Some(Act::Run("library.place", json!({"library": st.library, "item": key.0, "kind": key.1})));
                }
                if row.clicked() {
                    st.selected = Some(key);
                    st.removing = false;
                }
            }
            if items.is_empty() {
                ui.label(RichText::new(tl!("This library is empty.")).color(t.text_dim).size(11.0));
            }
        });
        crate::widgets::hairline(ui);
        let done = if fixed {
            use_button(ui, &st, has_doc)
        } else if st.removing {
            confirm_removal(ui, &mut st)
        } else {
            buttons(ui, &mut st, has_doc)
        };
        act = done.or(act.take());
    });
    st.open = !close;
    app.ui.analysis.libraries = st;
    match act {
        Some(Act::Run(id, p)) => {
            let named = p.get("name").and_then(Value::as_str).map(|n| n.trim().to_string());
            let of_library = p.get("item").is_none();
            if run(app, id, p).is_some()
                && let Some(name) = named
            {
                let st = &mut app.ui.analysis.libraries;
                if of_library {
                    st.library = name;
                    st.selected = None;
                } else if let Some((item, _)) = &mut st.selected {
                    *item = name;
                }
            }
        }
        Some(Act::AddPicture) => add_picture(app),
        None => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app() -> (PhotalApp, egui::Context, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        let mut session = photal_engine::Session::new();
        session.libraries = Some(dir.path().to_path_buf());
        let app = PhotalApp::new(session, crate::Services::default());
        let ctx = egui::Context::default();
        PhotalApp::setup_context(&ctx, Default::default());
        (app, ctx, dir)
    }

    fn draw(app: &mut PhotalApp, ctx: &egui::Context) -> String {
        let mut words = String::new();
        for _ in 0..3 {
            let mut o = ctx.run_ui(Default::default(), |ui| window(app, ui.ctx()));
            words = o
                .shapes
                .iter()
                .filter_map(|s| if let egui::Shape::Text(t) = &s.shape { Some(t.galley.text().to_string()) } else { None })
                .collect::<Vec<_>>()
                .join("|");
            o.textures_delta.clear();
        }
        words
    }

    #[test]
    fn the_menu_opens_the_panel_and_it_lists_the_library() {
        let (mut app, ctx, _dir) = app();
        crate::menus::invoke(&mut app, &ctx, "window.panel.libraries", json!({})).unwrap();
        assert!(draw(&mut app, &ctx).contains("Make a library"));
        run(&mut app, "library.new", json!({"name": "Brand"})).unwrap();
        run(&mut app, "library.add", json!({"library": "Brand", "kind": "color", "name": "Sea"})).unwrap();
        let words = draw(&mut app, &ctx);
        assert!(words.contains("Brand") && words.contains("Sea"), "{words}");
        assert_eq!(app.ui.analysis.libraries.library, "Brand");
        crate::menus::invoke(&mut app, &ctx, "window.panel.libraries", json!({"show": false})).unwrap();
        assert!(!app.ui.analysis.libraries.open);
    }

    #[test]
    fn a_failure_is_said_in_the_status_bar() {
        let (mut app, ..) = app();
        assert!(run(&mut app, "library.add", json!({"library": "none", "kind": "color"})).is_none());
        assert!(app.ui.status_error && !app.ui.status.is_empty());
    }
}
