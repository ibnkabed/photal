//! IbnKabed build: Preferences › Workspace › Auto-Show Hidden Panels. While Tab hides the panels,
//! the pointer at the window's edge shows the one that lives there, the Tools panel or the dock,
//! until the pointer goes back over the canvas. The panels' own saved state is never touched.

use crate::PhotalApp;

/// How near the window's side, in points, the pointer calls the panel.
const EDGE: f32 = 2.0;
/// How far into the canvas it leaves again, so a pointer on the border doesn't flicker it.
const LEAVE: f32 = 24.0;

/// Which hidden panels (Tools, dock) the pointer shows this frame. Runs before they are laid out.
pub fn track(app: &mut PhotalApp, ctx: &egui::Context) {
    let panels = &app.ui.panels;
    let hidden = if app.ui.view.hides_chrome() {
        [!panels.full_screen_chrome; 2]
    } else {
        match panels.hidden_by_tab {
            Some([toolbar, _, dock]) => [toolbar && !panels.toolbar, dock && !panels.dock],
            None => [false; 2],
        }
    };
    if hidden == [false; 2] || !app.session.prefs().workspace.auto_show_hidden_panels {
        app.ui.panels.peek = [false; 2];
        return;
    }
    let (pointer, held) = ctx.input(|i| (i.pointer.latest_pos(), i.pointer.any_down()));
    // A stroke that runs into the edge must not move the canvas under the pen, and a menu or
    // dialog opened from a shown panel keeps the panel.
    if held || egui::Popup::is_any_open(ctx) || !app.ui.dialogs.is_empty() {
        return;
    }
    let screen = ctx.content_rect();
    let shown = pointer.map_or([false; 2], |p| {
        // The Tools panel is on the side reading starts from.
        let (start, end) = (p.x <= screen.left() + EDGE, p.x >= screen.right() - EDGE);
        let at = if crate::direction::is_rtl() { [end, start] } else { [start, end] };
        let canvas = app.last_canvas_rect.shrink2(egui::vec2(LEAVE, 0.0));
        let over_canvas = (canvas.left()..=canvas.right()).contains(&p.x);
        std::array::from_fn(|k| at[k] || (app.ui.panels.peek[k] && !over_canvas))
    });
    let shown = [shown[0] && hidden[0], shown[1] && hidden[1]];
    if shown != app.ui.panels.peek {
        app.ui.panels.peek = shown;
        ctx.request_repaint();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Event, Pos2, pos2, vec2};

    /// One frame with the pointer at `at`, over a canvas 40 points inside a 1000 × 600 window.
    fn frame(app: &mut PhotalApp, ctx: &egui::Context, events: Vec<Event>) -> [bool; 2] {
        let screen = egui::Rect::from_min_size(Pos2::ZERO, vec2(1000.0, 600.0));
        app.last_canvas_rect = screen.shrink(40.0);
        let mut out = ctx.run_ui(egui::RawInput { screen_rect: Some(screen), events, ..Default::default() }, |ui| track(app, ui.ctx()));
        // Nothing is drawn here, so the font textures are dropped on purpose.
        out.textures_delta.clear();
        app.ui.panels.peek
    }
    fn at(x: f32) -> Vec<Event> {
        vec![Event::PointerMoved(pos2(x, 300.0))]
    }

    #[test]
    fn the_window_edge_shows_what_tab_hid_until_the_pointer_is_over_the_canvas() {
        let mut app = PhotalApp::new(photal_engine::Session::new(), crate::Services::default());
        app.session.edit_prefs(|p| p.interface.language = "en".into());
        let ctx = egui::Context::default();
        assert_eq!(frame(&mut app, &ctx, at(0.0)), [false; 2], "nothing is hidden");
        crate::menus::invoke(&mut app, &ctx, "window.togglePanels", serde_json::json!({})).unwrap();
        assert_eq!(frame(&mut app, &ctx, at(500.0)), [false; 2]);
        assert_eq!(frame(&mut app, &ctx, at(0.5)), [true, false], "the Tools panel's side");
        assert_eq!(frame(&mut app, &ctx, at(30.0)), [true, false], "still over the panel");
        assert_eq!(frame(&mut app, &ctx, at(500.0)), [false; 2], "back over the canvas");
        assert_eq!(frame(&mut app, &ctx, at(999.5)), [false, true], "the dock's side");
        assert!(!app.ui.panels.toolbar && !app.ui.panels.dock, "the panels' own state is untouched");
        app.session.edit_prefs(|p| p.workspace.auto_show_hidden_panels = false);
        assert_eq!(frame(&mut app, &ctx, at(999.5)), [false; 2], "the preference turns it off");
    }

    #[test]
    fn a_stroke_into_the_edge_shows_nothing() {
        let mut app = PhotalApp::new(photal_engine::Session::new(), crate::Services::default());
        let ctx = egui::Context::default();
        crate::menus::invoke(&mut app, &ctx, "window.togglePanels", serde_json::json!({})).unwrap();
        let press = Event::PointerButton { pos: pos2(500.0, 300.0), button: egui::PointerButton::Primary, pressed: true, modifiers: Default::default() };
        frame(&mut app, &ctx, vec![Event::PointerMoved(pos2(500.0, 300.0)), press]);
        assert_eq!(frame(&mut app, &ctx, at(0.0)), [false; 2]);
    }
}
