//! The canvas right-click menus of the Eyedropper, Slice, Slice Select, Note, Ruler, Count, Gradient
//! and Paint Bucket tools (IbnKabed build): the choices of each tool's options bar and of its panel, for what is under the pointer.
//!
//! The menu keeps its target in `CanvasToolMenu::sampler` (the note) and `sampler_at` (the document
//! and the point clicked), so a menu left open over another document acts on nothing.

use egui::Context;
use photal_doc::slices;
use serde_json::json;

use super::{CanvasToolMenu, Row};
use crate::{PhotalApp, state::Tool};

const SIZE: &str = "eyedropper.size.";
const COPY_HTML: &str = "eyedropper.copyHtml";
const COPY_HEX: &str = "eyedropper.copyHex";

/// Photoshop's Eyedropper menu: Sample Size, then the colour under the pointer as text.
const EYEDROPPER_MENU: &[Row] = &[
    Some(("Point Sample", "eyedropper.size.1")),
    Some(("3 by 3 Average", "eyedropper.size.3")),
    Some(("5 by 5 Average", "eyedropper.size.5")),
    Some(("11 by 11 Average", "eyedropper.size.11")),
    Some(("31 by 31 Average", "eyedropper.size.31")),
    Some(("51 by 51 Average", "eyedropper.size.51")),
    Some(("101 by 101 Average", "eyedropper.size.101")),
    None,
    Some(("Copy Color's Hex Code", COPY_HEX)),
    Some(("Copy Color as HTML", COPY_HTML)),
];

const SLICE_MENU: &[Row] = &[
    Some(("Delete Slice", "slice.delete")),
    Some(("Edit Slice Options…", "slice.set")),
    Some(("Promote to User Slice", "slice.promote")),
    Some(("Divide Slice…", "slice.divide")),
];

const NOTE_ALL: &str = "notes.deleteAll";
const NOTE_MENU: &[Row] =
    &[Some(("New Note", "notes.add")), Some(("Open Note", "notes.open")), Some(("Delete Note", "notes.delete")), Some(("Delete All Notes", NOTE_ALL))];

const RULER_MENU: &[Row] = &[Some(("Straighten Layer", STRAIGHTEN)), Some(("Clear", "ruler.clear")), None, Some(("Use Measurement Scale", "ruler.scale"))];
const STRAIGHTEN: &str = "image.analysis.straightenLayer";

const COUNT_MENU: &[Row] = &[
    Some(("Create a new count group", "count.newGroup")),
    Some(("Toggle count group visibility", "count.visible")),
    Some(("Delete count group", "count.deleteGroup")),
    None,
    Some(("Clear", "count.clear")),
];

const STYLE: &str = "gradient.style.";
const GRADIENT_MENU: &[Row] = &[
    Some(("Linear Gradient", "gradient.style.linear")),
    Some(("Radial Gradient", "gradient.style.radial")),
    Some(("Angle Gradient", "gradient.style.angle")),
    Some(("Reflected Gradient", "gradient.style.reflected")),
    Some(("Diamond Gradient", "gradient.style.diamond")),
    None,
    Some(("Reverse", "gradient.reverse")),
    Some(("Dither", "gradient.dither")),
];

const BUCKET_MENU: &[Row] = &[
    Some(("Foreground", "bucket.foreground")),
    Some(("Pattern", "bucket.pattern")),
    None,
    Some(("Anti-alias", "bucket.antiAlias")),
    Some(("Contiguous", "bucket.contiguous")),
];

/// The option a Gradient or Paint Bucket row switches.
fn switch<'a>(o: &'a mut crate::state::ToolOptions, command: &str) -> Option<&'a mut bool> {
    Some(match command {
        "gradient.reverse" => &mut o.gradient_reverse,
        "gradient.dither" => &mut o.gradient_dither,
        "bucket.antiAlias" => &mut o.anti_alias,
        "bucket.contiguous" => &mut o.contiguous,
        _ => return None,
    })
}

pub(super) fn rows(tool: Tool) -> Option<&'static [Row]> {
    match tool {
        Tool::Eyedropper => Some(EYEDROPPER_MENU),
        Tool::Slice | Tool::SliceSelect => Some(SLICE_MENU),
        Tool::Note => Some(NOTE_MENU),
        Tool::Ruler => Some(RULER_MENU),
        Tool::Count => Some(COUNT_MENU),
        Tool::Gradient => Some(GRADIENT_MENU),
        Tool::PaintBucket => Some(BUCKET_MENU),
        _ => None,
    }
}

pub(super) fn has_menu(tool: Tool) -> bool {
    rows(tool).is_some()
}

/// What the menu opened on: the note under the pointer, and the document with the point clicked.
/// A slice under the pointer is selected, as a click with Slice Select does.
pub(super) fn target(app: &mut PhotalApp, tool: Tool, doc: Option<[f64; 2]>) -> (Option<usize>, Option<(usize, [f64; 2])>) {
    let Some(p) = doc.filter(|d| d.iter().all(|v| v.is_finite())) else { return (None, None) };
    let Some(index) = app.session.active_index() else { return (None, None) };
    let mut note = None;
    match tool {
        Tool::Slice | Tool::SliceSelect => {
            let hit = app.session.active().and_then(|st| crate::slice_ui::slice_at(&st.doc, p[0], p[1])).map(|r| r.number);
            app.ui.slices.selected = hit;
        }
        Tool::Note => {
            // The note's icon (16 × 20) keeps its size on screen, as the tool's own press has it.
            let z = f64::from(app.point_zoom().max(0.01));
            let notes = app.session.active().map(|st| st.doc.notes.iter().map(|n| n.position).collect::<Vec<_>>()).unwrap_or_default();
            note = notes.iter().rposition(|n| (0.0..=16.0 / z).contains(&(p[0] - n[0])) && (0.0..=20.0 / z).contains(&(p[1] - n[1])));
            if note.is_some() {
                app.ui.analysis.note_selected = note;
            }
        }
        _ => {}
    }
    (note, Some((index, p)))
}

/// The point clicked, while its document is still the active one.
fn point(app: &PhotalApp, menu: &CanvasToolMenu) -> Option<[f64; 2]> {
    menu.sampler_at.filter(|(i, _)| app.session.active_index() == Some(*i)).map(|(_, p)| p)
}

/// Is the selected slice drawn by the user (not made around others), and is one selected?
fn slice(app: &PhotalApp) -> Option<bool> {
    let n = app.ui.slices.selected?;
    let st = app.session.active()?;
    slices::resolve(&st.doc).into_iter().find(|r| r.number == n).map(|r| r.id.is_some())
}

pub(super) fn checked(app: &PhotalApp, command: &str) -> bool {
    let o = &app.ui.tool_options;
    match command {
        "ruler.scale" => app.ui.analysis.use_measurement_scale,
        "gradient.reverse" => o.gradient_reverse,
        "gradient.dither" => o.gradient_dither,
        "bucket.foreground" => !o.bucket_fill_pattern,
        "bucket.pattern" => o.bucket_fill_pattern,
        "bucket.antiAlias" => o.anti_alias,
        "bucket.contiguous" => o.contiguous,
        _ if command.starts_with(STYLE) => command.strip_prefix(STYLE) == Some(o.gradient_style.as_str()),
        _ => command.strip_prefix(SIZE).and_then(|n| n.parse().ok()) == Some(o.eyedropper_size),
    }
}

pub(super) fn enabled(app: &PhotalApp, menu: &CanvasToolMenu, command: &str) -> bool {
    if [SIZE, "gradient.", "bucket.", "ruler.scale"].iter().any(|p| command.starts_with(p)) {
        return true;
    }
    let measured = app.session.active().map(|st| &st.doc.measurement);
    let here = point(app, menu).is_some();
    let notes = app.session.active().map_or(0, |st| st.doc.notes.len());
    let unlocked = !app.session.file_menu.slices_locked;
    here && match command {
        COPY_HTML | COPY_HEX | "notes.add" | "count.newGroup" => true,
        STRAIGHTEN => app.session.is_enabled(STRAIGHTEN),
        "ruler.clear" => measured.is_some_and(|m| m.ruler.is_some()),
        "count.visible" | "count.deleteGroup" => measured.is_some_and(|m| !m.count_groups.is_empty()),
        "count.clear" => measured.is_some_and(|m| m.count_total() > 0),
        "slice.set" | "slice.divide" => unlocked && slice(app).is_some(),
        "slice.delete" => unlocked && slice(app) == Some(true),
        "slice.promote" => unlocked && slice(app) == Some(false),
        "notes.open" | "notes.delete" => menu.sampler.is_some_and(|i| i < notes),
        NOTE_ALL => notes > 0,
        _ => false,
    }
}

pub(super) fn choose(app: &mut PhotalApp, ctx: &Context, menu: &CanvasToolMenu, command: &str) -> Result<(), String> {
    if let Some(n) = command.strip_prefix(SIZE).and_then(|n| n.parse().ok()) {
        app.ui.tool_options.eyedropper_size = n;
        return Ok(());
    }
    let before = app.ui.tool_options.clone();
    if let Some(style) = command.strip_prefix(STYLE) {
        app.ui.tool_options.gradient_style = style.into();
        crate::gradient_ui::options_changed(app, &before);
        return Ok(());
    }
    if let Some(on) = switch(&mut app.ui.tool_options, command) {
        *on = !*on;
        crate::gradient_ui::options_changed(app, &before);
        return Ok(());
    }
    if matches!(command, "bucket.foreground" | "bucket.pattern") {
        app.ui.tool_options.bucket_fill_pattern = command == "bucket.pattern";
        return Ok(());
    }
    if command == "ruler.scale" {
        app.ui.analysis.use_measurement_scale = !app.ui.analysis.use_measurement_scale;
        return Ok(());
    }
    let [x, y] = point(app, menu).ok_or("no document")?;
    match command {
        COPY_HTML | COPY_HEX => {
            let rgb = crate::canvas::eyedropper_color(app, x, y).ok_or_else(|| tl!("No color there").to_string())?;
            let text = if command == COPY_HEX { crate::color_panel_ui::hex_code(rgb) } else { crate::color_panel_ui::html_color(rgb) };
            ctx.copy_text(text);
        }
        "slice.set" => {
            crate::slice_ui::open_options(app)?;
        }
        "slice.divide" => {
            crate::slice_ui::open_divide(app)?;
        }
        "slice.promote" => {
            let number = app.ui.slices.selected.ok_or("no slice")?;
            app.run("slice.promote", json!({"number": number}))?;
        }
        "slice.delete" => {
            let id = crate::slice_ui::selected_id(app, false).ok_or("no slice")?;
            app.run("slice.delete", json!({"slice": id}))?;
            app.ui.slices.selected = None;
        }
        "notes.add" => {
            crate::analysis_ui::create_note(app, x, y)?;
        }
        STRAIGHTEN => {
            app.run(STRAIGHTEN, json!({}))?;
        }
        "ruler.clear" => {
            app.run("image.analysis.rulerTool", json!({"clear": true}))?;
        }
        "count.visible" | "count.deleteGroup" => {
            let m = &app.session.active().ok_or("no document")?.doc.measurement;
            let group = m.active_count_group.min(m.count_groups.len().saturating_sub(1));
            let visible = m.count_groups.get(group).is_some_and(|g| g.visible);
            if command == "count.visible" {
                app.run("count.setGroup", json!({"group": group, "visible": !visible}))?;
            } else {
                app.run("count.deleteGroup", json!({"group": group}))?;
            }
        }
        "count.newGroup" | "count.clear" => {
            app.run(command, json!({}))?;
        }
        "notes.open" => app.ui.analysis.notes = true,
        "notes.delete" => crate::analysis_ui::ask_delete_note(app, menu.sampler.ok_or("no note")?),
        NOTE_ALL => {
            app.run("notes.delete", json!({"all": true}))?;
            app.ui.analysis.note_selected = None;
        }
        _ => {}
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::super::{CanvasToolMenu, available, choose, open_at};
    use super::*;

    fn app() -> PhotalApp {
        let mut s = photal_engine::Session::new();
        s.execute("file.new", json!({"width": 100, "height": 80})).unwrap();
        PhotalApp::new(s, crate::Services::default())
    }

    fn open(app: &mut PhotalApp, tool: Tool, at: [f64; 2]) -> CanvasToolMenu {
        app.ui.tool = tool;
        assert!(open_at(app, &Context::default(), tool, [10.0, 10.0], Some(at)), "{tool:?}");
        app.ui.canvas_tool_menu.clone().unwrap()
    }

    #[test]
    fn the_eyedropper_menu_sets_the_sample_size() {
        let mut app = app();
        let menu = open(&mut app, Tool::Eyedropper, [5.0, 5.0]);
        assert!(super::super::mode_checked(&app, &menu, "eyedropper.size.1"));
        choose(&mut app, &Context::default(), "eyedropper.size.11");
        assert_eq!(app.ui.tool_options.eyedropper_size, 11);
        let menu = open(&mut app, Tool::Eyedropper, [5.0, 5.0]);
        assert!(super::super::mode_checked(&app, &menu, "eyedropper.size.11") && available(&app, &menu, COPY_HEX));
    }

    #[test]
    fn the_gradient_and_bucket_menus_set_their_options() {
        let mut app = app();
        let menu = open(&mut app, Tool::Gradient, [5.0, 5.0]);
        assert!(super::super::mode_checked(&app, &menu, "gradient.style.linear"));
        choose(&mut app, &Context::default(), "gradient.style.radial");
        assert_eq!(app.ui.tool_options.gradient_style, "radial");
        let reverse = app.ui.tool_options.gradient_reverse;
        open(&mut app, Tool::Gradient, [5.0, 5.0]);
        choose(&mut app, &Context::default(), "gradient.reverse");
        assert_eq!(app.ui.tool_options.gradient_reverse, !reverse);
        open(&mut app, Tool::PaintBucket, [5.0, 5.0]);
        choose(&mut app, &Context::default(), "bucket.pattern");
        let menu = open(&mut app, Tool::PaintBucket, [5.0, 5.0]);
        assert!(super::super::mode_checked(&app, &menu, "bucket.pattern") && !super::super::mode_checked(&app, &menu, "bucket.foreground"));
    }

    #[test]
    fn the_ruler_and_count_menus_act_on_what_was_measured() {
        let mut app = app();
        let menu = open(&mut app, Tool::Ruler, [5.0, 5.0]);
        assert!(!available(&app, &menu, "ruler.clear"), "nothing measured");
        app.run("image.analysis.rulerTool", json!({"start": [10, 10], "end": [60, 20]})).unwrap();
        let menu = open(&mut app, Tool::Ruler, [5.0, 5.0]);
        assert!(available(&app, &menu, "ruler.clear"));
        choose(&mut app, &Context::default(), "ruler.clear");
        assert!(app.session.active().unwrap().doc.measurement.ruler.is_none());
        let menu = open(&mut app, Tool::Count, [5.0, 5.0]);
        assert!(!available(&app, &menu, "count.clear") && !available(&app, &menu, "count.deleteGroup"));
        choose(&mut app, &Context::default(), "count.newGroup");
        assert_eq!(app.session.active().unwrap().doc.measurement.count_groups.len(), 1);
        open(&mut app, Tool::Count, [5.0, 5.0]);
        choose(&mut app, &Context::default(), "count.visible");
        assert!(!app.session.active().unwrap().doc.measurement.count_groups[0].visible);
        open(&mut app, Tool::Count, [5.0, 5.0]);
        choose(&mut app, &Context::default(), "count.deleteGroup");
        assert!(app.session.active().unwrap().doc.measurement.count_groups.is_empty());
    }

    #[test]
    fn the_slice_menu_acts_on_the_slice_under_the_pointer() {
        let mut app = app();
        app.run("slice.new", json!({"rect": [20, 20, 30, 30]})).unwrap();
        let auto = open(&mut app, Tool::SliceSelect, [2.0, 2.0]);
        assert!(available(&app, &auto, "slice.promote") && !available(&app, &auto, "slice.delete"), "an auto slice");
        let user = open(&mut app, Tool::SliceSelect, [30.0, 30.0]);
        assert!(!available(&app, &user, "slice.promote") && available(&app, &user, "slice.delete"));
        choose(&mut app, &Context::default(), "slice.delete");
        assert!(app.session.active().unwrap().doc.slices.list.is_empty());
    }

    #[test]
    fn the_note_menu_makes_a_note_where_it_was_opened_and_clears_them() {
        let mut app = app();
        let menu = open(&mut app, Tool::Note, [40.0, 30.0]);
        assert!(!available(&app, &menu, "notes.delete") && !available(&app, &menu, NOTE_ALL));
        choose(&mut app, &Context::default(), "notes.add");
        assert_eq!(app.session.active().unwrap().doc.notes.len(), 1);
        let menu = open(&mut app, Tool::Note, [40.0, 30.0]);
        assert_eq!(menu.sampler, Some(0));
        choose(&mut app, &Context::default(), NOTE_ALL);
        assert!(app.session.active().unwrap().doc.notes.is_empty());
    }
}
