//! Right-to-left shell layout (Arabic, Hebrew, Persian, Urdu).
//!
//! The direction follows the UI language ([`crate::i18n::Lang::dir`]). In a right-to-left
//! language the window's chrome mirrors, as in right-to-left macOS and Windows apps: the menu
//! bar starts at the right, the toolbox docks on the right, the panel dock and its rail on the
//! left, and the title and status bars read from the right. Panel interiors, dialogs, document
//! tabs and the canvas keep their left-to-right layout for now.
//!
//! egui has no global direction, so call sites choose sides and rows through these helpers.
//! Rows nested in a [`row`] follow it on their own: egui starts a `ui.horizontal*` row from the
//! right when its parent layout runs right-to-left.
//!
//! `PHOTAL_UI_DIRECTION=rtl` (or `ltr`) forces a direction whatever the language, so the
//! mirrored layout can be checked before a right-to-left catalog is installed. It is read once
//! per process; the web build has no environment and always follows the language.

use std::cell::Cell;
use std::sync::OnceLock;

use egui::{Align, Layout};

pub use crate::i18n::Dir;

thread_local! {
    // Like the drawing language, per thread: test harnesses run side by side.
    static FORCED: Cell<Option<Dir>> = const { Cell::new(None) };
}

/// The direction the UI is drawn in on this thread.
pub fn current() -> Dir {
    FORCED.get().or_else(env_override).unwrap_or_else(|| crate::i18n::current().dir())
}

/// Is the UI drawn right-to-left?
pub fn is_rtl() -> bool {
    current() == Dir::Rtl
}

/// Draw in `dir` whatever the language until the guard drops on this thread (tests).
#[must_use]
pub fn direction_scope(dir: Dir) -> impl Drop {
    struct Restore {
        previous: Option<Dir>,
        _thread: std::marker::PhantomData<std::rc::Rc<()>>,
    }
    impl Drop for Restore {
        fn drop(&mut self) {
            FORCED.set(self.previous);
        }
    }
    let restore = Restore { previous: FORCED.get(), _thread: std::marker::PhantomData };
    FORCED.set(Some(dir));
    restore
}

fn env_override() -> Option<Dir> {
    // Unit tests follow the language or a `direction_scope`, whatever the developer's shell sets
    // (the value is cached per process, so a test can't clear it).
    if cfg!(test) {
        return None;
    }
    static ENV: OnceLock<Option<Dir>> = OnceLock::new();
    *ENV.get_or_init(|| parse_dir(&std::env::var("PHOTAL_UI_DIRECTION").ok()?))
}

/// `rtl` / `ltr`, any case; anything else (including empty) follows the language.
fn parse_dir(value: &str) -> Option<Dir> {
    match value.trim().to_ascii_lowercase().as_str() {
        "rtl" => Some(Dir::Rtl),
        "ltr" => Some(Dir::Ltr),
        _ => None,
    }
}

/// IbnKabed build: egui's own chrome follows the direction too. Its `right_to_left`
/// style flag opens submenus to the left, puts vertical scroll bars, window close buttons and
/// resize grips on the left, and points collapsed headers' triangles left. Set every frame from
/// [`is_rtl`], only when it differs, so switching the language mirrors the next frame.
pub fn sync_style(ctx: &egui::Context) {
    let rtl = is_rtl();
    if ctx.global_style().right_to_left != rtl {
        ctx.all_styles_mut(|style| style.right_to_left = rtl);
    }
}

/// IbnKabed build: runs `add` in a column that reads from the reading start. In a
/// right-to-left UI the column is aligned to the right, so its widgets hug the right edge and every
/// `ui.horizontal` row inside starts from the right; left to right it is `add` as it was.
pub fn reading_column<R>(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    if is_rtl() { ui.with_layout(Layout::top_down(Align::Max), add).inner } else { add(ui) }
}

/// [`reading_column`] for a container that shrinks to its contents, such as a dialog. Aligned to
/// the right, the column would stretch its parent to the whole width it may take (the parent's
/// own extent starts at its left edge), so the dialog grew wider than its fields. The column's
/// measured width is kept per `id` and becomes the parent's maximum next frame; it grows back on
/// its own when the contents need more (they then overflow the limit, and the measure follows).
pub fn reading_column_fit<R>(ui: &mut egui::Ui, id: egui::Id, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    if !is_rtl() {
        return add(ui);
    }
    let key = id.with("ibnkabed-rtl-width");
    if let Some(width) = ui.ctx().data(|d| d.get_temp::<f32>(key)) {
        ui.set_max_width(width);
    }
    let shown = ui.with_layout(Layout::top_down(Align::Max), add);
    let width = shown.response.rect.width().ceil();
    ui.ctx().data_mut(|d| d.insert_temp(key, width));
    shown.inner
}

/// IbnKabed build: [`egui::Ui::vertical`] in reading order. Left to right it is
/// `ui.vertical`; right to left the column is aligned to the right, so its rows start from the
/// right like the panel around it (a plain `ui.vertical` nested in a mirrored row went back to
/// left-aligned).
pub fn vertical<R>(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui) -> R) -> egui::InnerResponse<R> {
    if is_rtl() { ui.with_layout(Layout::top_down(Align::Max), add) } else { ui.vertical(add) }
}

/// IbnKabed build: a grid of rows that reads from the reading start. egui's own grid
/// is laid out left to right only: inside a column that runs right to left its cells land at minus
/// infinity, so every dialog holding one opened, took the window's input and was never drawn. In
/// such a column this one lays its rows from the right, each ended by `ui.end_row()` as in egui's,
/// and [`cell`] keeps a column's cells one width; anywhere else it is `egui::Grid` itself.
#[must_use = "You should call .show()"]
pub struct Grid {
    id: egui::Id,
    grid: egui::Grid,
    spacing: Option<egui::Vec2>,
    min_col_width: Option<f32>,
    wanted: f32,
}

/// The mirrored grid being filled: its id, and its columns' smallest width.
#[derive(Clone, Copy)]
struct Filling(egui::Id, f32);

fn filling() -> egui::Id {
    egui::Id::unique("ibnkabed-rtl-grid")
}

impl Grid {
    pub fn new(id: impl std::hash::Hash + std::fmt::Debug) -> Self {
        Self { id: egui::Id::unique(("ibnkabed-rtl-grid", &id)), grid: egui::Grid::new(id), spacing: None, min_col_width: None, wanted: 0.0 }
    }

    pub fn num_columns(mut self, columns: usize) -> Self {
        self.grid = self.grid.num_columns(columns);
        self
    }

    pub fn spacing(mut self, spacing: impl Into<egui::Vec2>) -> Self {
        let spacing = spacing.into();
        self.spacing = Some(spacing);
        self.grid = self.grid.spacing(spacing);
        self
    }

    pub fn min_col_width(mut self, width: f32) -> Self {
        self.min_col_width = Some(width);
        self.grid = self.grid.min_col_width(width);
        self
    }

    pub fn min_row_height(mut self, height: f32) -> Self {
        self.grid = self.grid.min_row_height(height);
        self
    }

    pub fn striped(mut self, striped: bool) -> Self {
        self.grid = self.grid.striped(striped);
        self
    }

    /// The width a mirrored grid may take beyond what its container was last measured at.
    pub fn wanted_width(mut self, width: f32) -> Self {
        self.wanted = width;
        self
    }

    /// The rows, read from the reading start.
    pub fn show<R>(self, ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui) -> R) -> egui::InnerResponse<R> {
        if !ui.layout().prefer_right_to_left() {
            return self.grid.show(ui, add);
        }
        let outer = ui.data(|d| d.get_temp::<Filling>(filling()));
        ui.data_mut(|d| d.insert_temp(filling(), Filling(self.id, self.min_col_width.unwrap_or(0.0))));
        // A text field takes what width is left, so a grid held to its last width could never grow.
        let size = egui::vec2(ui.available_width().max(self.wanted), ui.spacing().interact_size.y);
        let shown = ui.allocate_ui_with_layout(size, Layout::right_to_left(Align::Center).with_main_wrap(true), |ui| {
            if let Some(spacing) = self.spacing {
                ui.spacing_mut().item_spacing = spacing;
            }
            // A label straight in a wrapped row would start its text at the row's left end.
            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
            add(ui)
        });
        ui.data_mut(|d| match outer {
            Some(outer) => {
                d.insert_temp(filling(), outer);
            }
            None => d.remove::<Filling>(filling()),
        });
        shown
    }

    /// The rows left to right in every language: pictures, swatches and tables of numbers.
    pub fn show_plain<R>(self, ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui) -> R) -> egui::InnerResponse<R> {
        if ui.layout().prefer_right_to_left() {
            ui.with_layout(Layout::top_down(Align::Min), |ui| self.grid.show(ui, add)).inner
        } else {
            self.grid.show(ui, add)
        }
    }
}

/// One cell of column `column` of a [`Grid`], as wide as the column's widest cell when the grid
/// is mirrored (egui's own grid sees to it left to right).
pub fn cell<R>(ui: &mut egui::Ui, column: usize, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let grid = if ui.layout().prefer_right_to_left() { ui.data(|d| d.get_temp::<Filling>(filling())) } else { None };
    let Some(Filling(id, least)) = grid else { return add(ui) };
    let key = id.with(column);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        let inner = add(ui);
        let own = ui.min_rect().width().ceil();
        let width = ui.data(|d| d.get_temp::<f32>(key)).unwrap_or(least).max(own);
        ui.data_mut(|d| d.insert_temp(key, width));
        if width > own {
            ui.allocate_exact_size(egui::vec2(width - own, 0.0), egui::Sense::hover());
        }
        inner
    })
    .inner
}

/// IbnKabed build: mirrors hand-placed geometry inside one row (a Layers panel row)
/// about the row's vertical centre line, right to left; the identity left to right. Callers keep
/// their left-to-right layout arithmetic (an `x` cursor growing rightwards) and pass every rect,
/// point and x they paint or hit-test through it, so painting and pointer tests share the
/// on-screen geometry.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Flip {
    /// `left + right` of the row, when mirroring.
    axis: Option<f32>,
}

impl Flip {
    /// Mirroring inside `row` when the UI is right to left.
    pub fn row(row: egui::Rect) -> Self {
        Self { axis: is_rtl().then(|| row.left() + row.right()) }
    }

    /// No mirroring.
    pub const NONE: Self = Self { axis: None };

    /// Whether this flip mirrors.
    pub fn on(self) -> bool {
        self.axis.is_some()
    }

    pub fn x(self, x: f32) -> f32 {
        self.axis.map_or(x, |a| a - x)
    }

    pub fn pos(self, p: egui::Pos2) -> egui::Pos2 {
        egui::pos2(self.x(p.x), p.y)
    }

    pub fn rect(self, r: egui::Rect) -> egui::Rect {
        match self.axis {
            Some(a) => egui::Rect::from_min_max(egui::pos2(a - r.right(), r.top()), egui::pos2(a - r.left(), r.bottom())),
            None => r,
        }
    }
}

/// A side panel on the reading-start side: left, or right in a right-to-left UI (the toolbox).
pub fn start_panel(id: impl egui::AsIdSalt) -> egui::Panel {
    if is_rtl() { egui::Panel::right(id) } else { egui::Panel::left(id) }
}

/// A side panel on the reading-end side: right, or left in a right-to-left UI (the dock).
pub fn end_panel(id: impl egui::AsIdSalt) -> egui::Panel {
    if is_rtl() { egui::Panel::left(id) } else { egui::Panel::right(id) }
}

/// A vertically centred row in reading order.
pub fn row() -> Layout {
    if is_rtl() { Layout::right_to_left(Align::Center) } else { Layout::left_to_right(Align::Center) }
}

/// A vertically centred row that starts from the reading end: for groups pinned to the far end
/// of a bar, such as the title bar's controls or the status bar's Fit button.
pub fn trailing() -> Layout {
    if is_rtl() { Layout::left_to_right(Align::Center) } else { Layout::right_to_left(Align::Center) }
}

/// [`egui::Ui::horizontal_centered`] in reading order: a row filling the space left, with its
/// items centred vertically, starting from the right in a right-to-left UI.
pub fn horizontal_centered<R>(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui) -> R) -> egui::InnerResponse<R> {
    let size = ui.available_size_before_wrap();
    ui.allocate_ui_with_layout(size, row(), add)
}

/// The popup alignment for a menu opening below its button: under its reading-start edge.
pub fn below() -> egui::RectAlign {
    if is_rtl() { egui::RectAlign::BOTTOM_END } else { egui::RectAlign::BOTTOM_START }
}

#[cfg(test)]
mod tests;
