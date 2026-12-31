//! IbnKabed build: the Preset list of Select and Mask's Properties panel: Default, and
//! settings the user saved under a name, kept in the preferences.

use std::collections::BTreeMap;

use serde_json::{Map, Value, json};

use super::SmOpts;
use crate::{PhotalApp, widgets};

/// The `prefs.dialogs` key the presets are kept under.
const PRESETS: &str = "select.refineEdge.presets";
/// Longest preset name, in characters.
const MAX_NAME: usize = 60;

/// The saved presets, by name, as [`SmOpts::apply`] reads them.
#[derive(Default)]
pub(super) struct Presets {
    saved: BTreeMap<String, Value>,
    /// The name being typed for a new preset.
    naming: Option<String>,
    /// Saved or deleted since [`Presets::store`].
    changed: bool,
}

/// `opts` without what a preset leaves alone.
fn kept(opts: &SmOpts) -> Value {
    let mut v = opts.to_json();
    if let Some(o) = v.as_object_mut() {
        o.remove("remember");
    }
    v
}

impl Presets {
    pub(super) fn load(app: &PhotalApp) -> Presets {
        let saved = app.session.prefs().dialogs.get(PRESETS).and_then(Value::as_object);
        Presets { saved: saved.into_iter().flatten().map(|(k, v)| (k.clone(), v.clone())).collect(), ..Presets::default() }
    }

    /// Writes the presets to the preferences when the list changed.
    pub(super) fn store(&mut self, app: &mut PhotalApp) {
        if std::mem::take(&mut self.changed) {
            let v: Map<String, Value> = self.saved.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
            app.session.prefs.edit(|p| p.dialogs.insert(PRESETS.into(), json!(v)));
        }
    }

    pub(super) fn save(&mut self, name: &str, opts: &SmOpts) {
        let name: String = name.trim().chars().take(MAX_NAME).collect();
        if !name.is_empty() {
            self.saved.insert(name, kept(opts));
            self.changed = true;
        }
    }

    pub(super) fn delete(&mut self, name: &str) {
        self.changed |= self.saved.remove(name).is_some();
    }

    /// The settings of `name`; the empty name is Default. Remember Settings stays as it is.
    pub(super) fn pick(&self, name: &str, opts: &mut SmOpts) {
        let mut new = SmOpts { remember: opts.remember, ..SmOpts::default() };
        if let Some(v) = self.saved.get(name) {
            // A preset edited by hand may hold a bad value: what is good in it applies.
            let _ = new.apply(v);
        }
        *opts = new;
    }

    /// The preset the settings match (empty: Default), or `None`: Custom.
    pub(super) fn current(&self, opts: &SmOpts) -> Option<String> {
        let now = kept(opts);
        if now == kept(&SmOpts::default()) {
            return Some(String::new());
        }
        self.saved.iter().find(|(_, v)| **v == now).map(|(k, _)| k.clone())
    }

    /// The Preset row.
    pub(super) fn row(&mut self, ui: &mut egui::Ui, opts: &mut SmOpts) {
        let current = self.current(opts);
        ui.horizontal(|ui| {
            ui.label(tl!("Preset"));
            let mut options: Vec<(Option<String>, &str)> = vec![(Some(String::new()), tl!("Default"))];
            options.extend(self.saved.keys().map(|k| (Some(k.clone()), k.as_str())));
            if current.is_none() {
                options.push((None, tl!("Custom")));
            }
            let mut chosen = current.clone();
            // The names are the user's own words, never translated.
            let picked = widgets::dropdown_literal(ui, "sm-preset", tl!("Preset"), &mut chosen, &options, 130.0);
            if let Some(name) = chosen.filter(|_| picked) {
                self.pick(&name, opts);
            }
            if crate::icons::button(ui, "plus", 20.0, false, tl!("Save the settings as a preset")).clicked() {
                self.naming = Some(String::new());
            }
            let own = current.filter(|n| !n.is_empty());
            if ui.add_enabled_ui(own.is_some(), |ui| crate::icons::button(ui, "trash", 20.0, false, tl!("Delete the preset"))).inner.clicked()
                && let Some(name) = own
            {
                self.delete(&name);
            }
        });
        let Some(mut name) = self.naming.take() else { return };
        let mut done = false;
        let mut cancel = false;
        ui.horizontal(|ui| {
            let field = ui.add(egui::TextEdit::singleline(&mut name).desired_width(150.0).hint_text(tl!("Name"))).accessible_name(tl!("Name"));
            done = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            done |= crate::icons::button(ui, "check", 20.0, false, tl!("OK")).clicked();
            cancel = crate::icons::button(ui, "x", 20.0, false, tl!("Cancel")).clicked();
        });
        if done {
            self.save(&name, opts);
        } else if !cancel {
            self.naming = Some(name);
        }
    }
}
