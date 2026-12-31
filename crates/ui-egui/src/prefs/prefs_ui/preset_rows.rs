//! The Preset Manager's list (IbnKabed build): each folder under its name, and a preset dragged
//! by its row to another place or another folder, as in Photoshop.

use egui::{RichText, Ui};
use serde_json::{Value, json};

use crate::PhotalApp;
use crate::theme::Tokens;

/// The preset a drag carries: its place in the whole list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Dragged(pub usize);

/// Where a drop puts the preset: before position `slot` of folder `folder`.
type Landing = (usize, usize);

/// The folders of `kind` as (name, presets in it), in the order of its list.
fn folders(app: &mut PhotalApp, kind: &str, total: usize) -> Vec<(String, usize)> {
    let read = app.session.execute("edit.presets.presetManager", json!({"action": "folders", "kind": kind})).ok();
    let list: Vec<(String, usize)> = read
        .as_ref()
        .and_then(|v| v["folders"].as_array())
        .into_iter()
        .flatten()
        .map(|f| (f["name"].as_str().unwrap_or_default().to_owned(), f["count"].as_u64().unwrap_or(0) as usize))
        .collect();
    // The list and its folders are read apart; were they ever to differ, the presets still show.
    if list.iter().map(|(_, n)| n).sum::<usize>() == total { list } else { vec![(String::new(), total)] }
}

/// The place `from` has in the list once it lands.
pub(super) fn landed_at(folders: &[(String, usize)], from: usize, (folder, slot): Landing) -> usize {
    let at = folders.iter().take(folder).map(|(_, n)| n).sum::<usize>() + slot;
    if from < at { at - 1 } else { at }
}

/// The rows of `list` that hold `wanted`. Returns the row to select: clicked, or where a dragged
/// one went.
pub(super) fn show(app: &mut PhotalApp, ui: &mut Ui, kind: &str, list: &[String], wanted: &str, selected: usize) -> Option<usize> {
    let t = Tokens::get(ui.ctx());
    let folders = folders(app, kind, list.len());
    let (mut picked, mut drop, mut start) = (None, None, 0);
    for (g, (name, count)) in folders.iter().enumerate() {
        let rows = || list.iter().enumerate().skip(start).take(*count).filter(|(_, n)| wanted.is_empty() || n.to_lowercase().contains(wanted));
        if !name.is_empty() && (wanted.is_empty() || rows().next().is_some()) {
            let head = ui.push_id(("folder", g), |ui| ui.selectable_label(false, RichText::new(tl!(name.as_str())).color(t.text_dim).strong())).inner;
            // A preset dropped on a folder's name goes to its start, even when the folder is empty.
            if head.dnd_hover_payload::<Dragged>().is_some() {
                crate::widgets::drop_line(ui, head.rect, true, false, &t);
            }
            if let Some(d) = head.dnd_release_payload::<Dragged>() {
                drop = Some((d.0, (g, 0)));
            }
        }
        for (i, name) in rows() {
            // Two folders may hold presets of the same name.
            let row = ui.push_id(i, |ui| ui.selectable_label(i == selected, name).interact(egui::Sense::click_and_drag())).inner;
            if row.clicked() {
                picked = Some(i);
            }
            row.dnd_set_drag_payload(Dragged(i));
            let after = ui.ctx().pointer_interact_pos().is_some_and(|p| p.y > row.rect.center().y);
            if row.dnd_hover_payload::<Dragged>().is_some_and(|d| d.0 != i) {
                crate::widgets::drop_line(ui, row.rect, after, false, &t);
            }
            if let Some(d) = row.dnd_release_payload::<Dragged>()
                && d.0 != i
            {
                drop = Some((d.0, (g, i - start + usize::from(after))));
            }
        }
        start += count;
    }
    if let Some((from, landing)) = drop {
        let p = json!({"action": "move", "kind": kind, "index": from, "folder": landing.0, "slot": landing.1});
        if app.run("edit.presets.presetManager", p).is_ok_and(|v| v != Value::Null) {
            picked = Some(landed_at(&folders, from, landing));
        }
    }
    picked
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_drop_lands_where_the_line_shows() {
        let f = vec![("A".to_owned(), 2), (String::new(), 0), ("B".to_owned(), 3)];
        assert_eq!(landed_at(&f, 0, (0, 2)), 1, "to the end of its own folder");
        assert_eq!(landed_at(&f, 0, (2, 0)), 1, "first in a later folder");
        assert_eq!(landed_at(&f, 4, (0, 0)), 0);
        assert_eq!(landed_at(&f, 4, (1, 0)), 2, "into an empty folder");
    }

    /// Drag the first gradient below the first one of the second folder, with the pointer.
    #[test]
    fn dragging_a_row_moves_the_preset_to_the_other_folder() {
        let kind = "gradients";
        let mut app = PhotalApp::new(photal_engine::Session::new(), crate::Services::default());
        let read = |app: &mut PhotalApp| {
            serde_json::from_value::<Vec<String>>(app.session.execute("edit.presets.presetManager", json!({"kind": kind})).unwrap()[kind].clone()).unwrap()
        };
        let list = read(&mut app);
        let before = folders(&mut app, kind, list.len());
        let ctx = egui::Context::default();
        let rects = std::cell::RefCell::new(Vec::new());
        let frame = |app: &mut PhotalApp, events: Vec<egui::Event>| {
            let input =
                egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(400.0, 3000.0))), events, ..Default::default() };
            let list = read(app);
            let mut out = ctx.run_ui(input, |ui| {
                let top = ui.cursor().top();
                show(app, ui, kind, &list, "", 0);
                *rects.borrow_mut() = vec![top, ui.cursor().top()];
            });
            out.textures_delta.clear();
        };
        frame(&mut app, Vec::new());
        let ends = rects.borrow().clone();
        // Every row and folder name is one line of the same height.
        let line = (ends[1] - ends[0]) / (list.len() + before.len()) as f32;
        let at = |row: f32| egui::pos2(20.0, ends[0] + line * row);
        let press = |pos, pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
        let from = at(1.4);
        let to = at((before[0].1 + 2) as f32 + 0.7);
        frame(&mut app, vec![egui::Event::PointerMoved(from)]);
        frame(&mut app, vec![press(from, true)]);
        frame(&mut app, vec![egui::Event::PointerMoved(from + egui::vec2(0.0, 12.0))]);
        frame(&mut app, vec![egui::Event::PointerMoved(to)]);
        frame(&mut app, vec![press(to, false)]);
        let after = folders(&mut app, kind, list.len());
        assert_eq!((after[0].1, after[1].1), (before[0].1 - 1, before[1].1 + 1));
        assert_eq!(read(&mut app)[after[0].1 + 1], list[0], "after the second folder's first preset");
    }
}
