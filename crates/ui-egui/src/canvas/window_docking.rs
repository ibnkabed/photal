//! IbnKabed build: Preferences › Workspace › Enable Floating Document Window Docking. A
//! floating document window dragged by its title bar onto the main window's tab strip goes back to
//! being a tab there. The system moves the window, so a drop shows only as its frame resting on the
//! strip: it docks once it has stayed there for [`REST`].

use egui::{Pos2, Rect};

use crate::PhotalApp;

/// How long the window rests on the strip before it docks, in seconds.
const REST: f64 = 0.4;
/// Movement in a window's first moments is the system placing it, not the user.
const SETTLE: f64 = 1.0;

/// What is known of a floating window's movement.
#[derive(Clone, Copy, Debug)]
struct Motion {
    born: f64,
    pos: Pos2,
    moved_at: Option<f64>,
}

impl Motion {
    /// Takes the window's position at `now`; whether it has rested since the user last moved it.
    fn rested(&mut self, pos: Pos2, now: f64) -> bool {
        if (pos - self.pos).length() > 0.5 {
            self.pos = pos;
            if now - self.born > SETTLE {
                self.moved_at = Some(now);
            }
        }
        self.moved_at.is_some_and(|at| now - at >= REST)
    }
}

/// Whether the title bar of a window (`outer` around the contents `inner`) lies on `strip`, all in
/// screen points.
fn on_strip(outer: Rect, inner: Rect, strip: Rect) -> bool {
    let title = outer.with_max_y(inner.top().max(outer.top() + 1.0));
    strip.y_range().contains(title.center().y) && title.x_range().intersects(strip.x_range())
}

/// Where the top of the document area was last drawn, for when there is no tab strip.
pub(super) fn strip_id() -> egui::Id {
    egui::Id::unique("document-window-docking-strip")
}

/// Whether the floating window `id` was dropped on the main window's tab strip and should dock.
pub(super) fn dropped_on_strip(app: &PhotalApp, ctx: &egui::Context, id: u64, outer: Rect, inner: Rect) -> bool {
    if !app.session.prefs().workspace.enable_floating_document_window_docking {
        return false;
    }
    let (now, main) = ctx.input(|i| (i.time, i.viewport().inner_rect));
    let strip = app.tab_strip.as_ref().map(|s| s.rect).or_else(|| ctx.data(|d| d.get_temp(strip_id())));
    let (Some(main), Some(strip)) = (main, strip) else { return false };
    let key = egui::Id::unique(("document-window-motion", id));
    let mut motion = ctx.data(|d| d.get_temp::<Motion>(key)).unwrap_or(Motion { born: now, pos: outer.min, moved_at: None });
    let rested = motion.rested(outer.min, now);
    ctx.data_mut(|d| d.insert_temp(key, motion));
    if !on_strip(outer, inner, strip.translate(main.min.to_vec2())) || motion.moved_at.is_none() {
        return false;
    }
    if !rested {
        ctx.request_repaint_after(std::time::Duration::from_millis(100));
    }
    rested
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{pos2, vec2};

    #[test]
    fn a_window_docks_after_resting_where_the_user_left_it() {
        let mut m = Motion { born: 0.0, pos: pos2(10.0, 10.0), moved_at: None };
        assert!(!m.rested(pos2(40.0, 10.0), 0.2) && !m.rested(pos2(40.0, 10.0), 5.0), "the system placed it");
        assert!(!m.rested(pos2(200.0, 50.0), 6.0));
        assert!(!m.rested(pos2(210.0, 50.0), 6.3), "still moving");
        assert!(!m.rested(pos2(210.0, 50.0), 6.5));
        assert!(m.rested(pos2(210.0, 50.0), 6.8));
    }

    #[test]
    fn only_the_title_bar_on_the_strip_counts() {
        let strip = Rect::from_min_size(pos2(100.0, 200.0), vec2(800.0, 26.0));
        let at = |x: f32, y: f32| {
            let outer = Rect::from_min_size(pos2(x, y), vec2(400.0, 300.0));
            on_strip(outer, outer.with_min_y(y + 30.0), strip)
        };
        assert!(at(300.0, 198.0));
        assert!(!at(300.0, 100.0), "the strip is under the window's contents");
        assert!(!at(300.0, 260.0));
        assert!(!at(1000.0, 198.0), "beside the main window");
    }
}
