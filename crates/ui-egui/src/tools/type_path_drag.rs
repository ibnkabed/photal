//! IbnKabed build (TYPE-218-1): dragging type along its path with the Path Selection or Direct Selection tool, as in
//! Photoshop. A press on the letters moves where the type starts; dragging across the path turns the type over to its
//! other side. A press on the path itself stays with the tool, which edits the path.

use photal_doc::text::TextShape;
use photal_doc::{LayerContent, LayerId, TextLayer};
use photal_geom::Affine;
use photal_text::TextLayout;
use photal_text::warp::Warp;
use serde_json::json;

use crate::PhotalApp;
use crate::canvas::ToolEvent;
use crate::state::Tool;

/// A drag of type along its path.
#[derive(Clone, Debug, PartialEq)]
pub struct Drag {
    layer: u64,
    /// The path as the press found it (text space), its side and where the type started.
    path: photal_doc::vector::Subpath,
    flip: bool,
    start: f32,
    /// Where the type grabbed is along the line, from the type's start.
    grab: f64,
    /// The side of the path the press was on: 1 below the baseline, -1 above it.
    side: f64,
    /// The drag has crossed the path.
    crossed: bool,
    /// History key: the whole drag is one step.
    key: String,
}

struct Target {
    layer: u64,
    aff: Affine,
    warp: Warp,
    line: [f32; 4],
}

/// The active type layer when it runs along a path and one of the two tools is active.
fn target(app: &mut PhotalApp) -> Option<Target> {
    if !matches!(app.active_tool(), Tool::PathSelection | Tool::DirectSelection) || app.ui.text_edit.is_some() || app.ui.transform.is_some() {
        return None;
    }
    let st = app.session.active()?;
    let id = st.active_layer?;
    let on_path = |t: &TextLayer| matches!(t.shape, TextShape::Path { .. });
    if !matches!(st.doc.layer(id).map(|l| &l.content), Some(LayerContent::Text(t)) if on_path(t)) {
        return None;
    }
    let (layout, aff, _) = crate::type_tool::layout(app, id)?;
    let layout: &TextLayout = &layout;
    let Some(LayerContent::Text(t)) = app.session.active()?.doc.layer(id).map(|l| &l.content) else { return None };
    Some(Target { layer: id.0, aff, warp: photal_text::render::path_deform(layout, t)?, line: layout.line_bounds()? })
}

/// `px` screen pixels in the text space of `aff`.
fn text_px(app: &PhotalApp, aff: &Affine, px: f64) -> f64 {
    let [a, b, c, d, ..] = aff.m;
    px / f64::from(app.point_zoom().max(0.01)) / (a * d - b * c).abs().sqrt().max(1e-6)
}

/// Where document point `p` is on the letters: along the line, and its side of the path. `None` off the letters, or
/// near enough the path that the tool edits the path.
fn on_letters(app: &PhotalApp, t: &Target, p: [f64; 2]) -> Option<(f64, f64)> {
    let q = t.aff.inverse()?.apply(photal_geom::Point::new(p[0], p[1]));
    let across = t.warp.path_side(q.x, q.y)?;
    if across.abs() <= text_px(app, &t.aff, 6.0) {
        return None;
    }
    let along = t.warp.path_text_x(q.x, q.y)?;
    let y = across - t.warp.path_shift();
    let [x0, y0, x1, y1] = t.line.map(f64::from);
    (along >= x0 && along <= x1 && y >= y0 && y <= y1).then_some((along, across.signum()))
}

/// Is document point `p` over letters a press would drag, or is a drag under way?
pub fn hovers(app: &mut PhotalApp, p: [f64; 2]) -> bool {
    if app.ui.type_path_drag.is_some() {
        return true;
    }
    target(app).is_some_and(|t| on_letters(app, &t, p).is_some())
}

/// Routes a canvas event; true when the drag took it.
pub fn pointer(app: &mut PhotalApp, ev: ToolEvent, mods: egui::Modifiers) -> bool {
    match ev {
        ToolEvent::Down { x, y, .. } => {
            app.ui.type_path_drag = None;
            if mods.command || mods.alt {
                return false;
            }
            let Some(t) = target(app) else { return false };
            let Some((grab, side)) = on_letters(app, &t, [x, y]) else { return false };
            let shape = app.session.active().and_then(|st| match st.doc.layer(LayerId(t.layer)).map(|l| &l.content) {
                Some(LayerContent::Text(TextLayer { shape: TextShape::Path { path, start, flip }, .. })) => Some((path.clone(), *start, *flip)),
                _ => None,
            });
            let Some((path, start, flip)) = shape else { return false };
            let key = format!("type-path-{}", app.ui.alloc_id());
            app.ui.type_path_drag = Some(Drag { layer: t.layer, path, flip, start, grab, side, crossed: false, key });
            true
        }
        ToolEvent::Move { x, y, .. } => {
            let Some(mut d) = app.ui.type_path_drag.take() else { return false };
            if let Err(e) = follow(app, &mut d, [x, y]) {
                app.ui.status = e;
                app.ui.status_error = true;
                return true;
            }
            app.ui.type_path_drag = Some(d);
            true
        }
        ToolEvent::Up { x, y } => {
            let taken = pointer(app, ToolEvent::Move { x, y, pressure: 1.0 }, mods);
            app.ui.type_path_drag = None;
            taken
        }
    }
}

/// Moves the type so the letter grabbed is under document point `p`, on the side of the path the pointer is on.
fn follow(app: &mut PhotalApp, d: &mut Drag, p: [f64; 2]) -> Result<(), String> {
    let aff = match app.session.active().and_then(|st| st.doc.layer(LayerId(d.layer))).map(|l| &l.content) {
        Some(LayerContent::Text(t)) => t.transform,
        _ => return Ok(()),
    };
    let Some(q) = aff.inverse().map(|i| i.apply(photal_geom::Point::new(p[0], p[1]))) else { return Ok(()) };
    let shape = TextShape::Path { path: d.path.clone(), start: 0.0, flip: d.flip };
    let Some(across) = Warp::on_path(&shape).and_then(|w| w.path_side(q.x, q.y)) else { return Ok(()) };
    // Past the path by a few pixels before the type turns over, so a hand on the path itself does not flicker.
    let slack = text_px(app, &aff, 4.0);
    if across * d.side < -slack {
        d.crossed = true;
    } else if across * d.side > slack {
        d.crossed = false;
    }
    let flip = d.flip != d.crossed;
    let Some(at) = photal_text::warp::arc_length_at(&d.path, flip, q.x, q.y) else { return Ok(()) };
    let mut start = at - d.grab;
    if !d.path.closed {
        start = start.clamp(0.0, photal_text::warp::path_length(&d.path).unwrap_or(0.0));
    }
    let now = app.session.active().and_then(|st| match st.doc.layer(LayerId(d.layer)).map(|l| &l.content) {
        Some(LayerContent::Text(TextLayer { shape: TextShape::Path { start, flip, .. }, .. })) => Some((f64::from(*start), *flip)),
        _ => None,
    });
    let Some(now) = now else { return Ok(()) };
    // A press that does not move leaves the type, and the history, as they are.
    let moved = if now == (f64::from(d.start), d.flip) { 0.5 } else { 0.01 };
    if now.1 == flip && (now.0 - start).abs() < moved {
        return Ok(());
    }
    app.run("type.pathOptions", json!({"layer": d.layer, "start": start, "flip": flip, "coalesce": d.key})).map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app() -> (PhotalApp, LayerId) {
        let mut app = PhotalApp::new(photal_engine::Session::new(), crate::Services::default());
        app.session.execute("file.new", json!({"width": 400, "height": 200})).unwrap();
        app.sync_views();
        app.run("type.create", json!({"x": 20, "y": 100, "text": "Path type", "size": 30})).unwrap();
        app.session
            .edit("path", |doc, _| {
                doc.work_path = Some(photal_doc::vector::Path::new(vec![photal_doc::vector::Subpath::polyline(&[(20.0, 100.0), (380.0, 100.0)])]));
                Ok(())
            })
            .unwrap();
        app.run("type.attachToPath", json!({})).unwrap();
        app.ui.tool = Tool::PathSelection;
        let id = app.session.active().unwrap().active_layer.unwrap();
        (app, id)
    }

    fn path(app: &PhotalApp, id: LayerId) -> (f32, bool) {
        match &app.session.active().unwrap().doc.layer(id).unwrap().content {
            LayerContent::Text(TextLayer { shape: TextShape::Path { start, flip, .. }, .. }) => (*start, *flip),
            c => panic!("{c:?}"),
        }
    }

    fn drag(app: &mut PhotalApp, from: [f64; 2], to: [f64; 2]) -> bool {
        let taken = pointer(app, ToolEvent::Down { x: from[0], y: from[1], pressure: 1.0 }, Default::default());
        pointer(app, ToolEvent::Move { x: to[0], y: to[1], pressure: 1.0 }, Default::default());
        pointer(app, ToolEvent::Up { x: to[0], y: to[1] }, Default::default());
        taken
    }

    #[test]
    fn dragging_the_letters_slides_them_along_and_over_the_path() {
        for tool in [Tool::PathSelection, Tool::DirectSelection] {
            let (mut app, id) = app();
            app.ui.tool = tool;
            let steps = |a: &PhotalApp| a.session.active().unwrap().history.entries().len();
            let before = steps(&app);
            assert!(drag(&mut app, [40.0, 90.0], [40.0, 90.0]), "a press on the letters is the drag's");
            assert_eq!((path(&app, id), steps(&app)), ((0.0, false), before), "a click changes nothing");
            assert!(drag(&mut app, [40.0, 90.0], [100.0, 88.0]));
            let (start, flip) = path(&app, id);
            assert!((start - 60.0).abs() < 1.0 && !flip, "{start} {flip}");
            assert_eq!(steps(&app), before + 1, "one step");
            // Across the path: the type hangs below it, running the other way, the grabbed letter under the pointer.
            assert!(drag(&mut app, [100.0, 90.0], [200.0, 115.0]));
            let (start, flip) = path(&app, id);
            assert!(flip && (start - (180.0 - 20.0)).abs() < 1.0, "{start} {flip}");
            app.session.undo();
            assert!(!path(&app, id).1);
        }
    }

    #[test]
    fn the_path_itself_and_the_empty_canvas_stay_with_the_tool() {
        let (mut app, id) = app();
        assert!(!drag(&mut app, [40.0, 100.0], [90.0, 100.0]), "on the path");
        assert!(!drag(&mut app, [350.0, 90.0], [300.0, 90.0]), "past the letters");
        app.ui.tool = Tool::Move;
        assert!(!drag(&mut app, [40.0, 90.0], [90.0, 90.0]), "another tool");
        assert_eq!(path(&app, id), (0.0, false));
    }
}
