use crate::presets::tools::ToolPreset;
use crate::presets::{Group, Named};

use super::{CustomShape, Deserialize, Document, EngineError, LayerContent, LayerId, Path, Result, Serialize, Session, Value, bad, json, str_or};

// ------------------------------------------------------------------ Define Brush / Custom Shape

pub(super) fn define_brush_preset(s: &mut Session, p: &Value) -> Result<Value> {
    let name = match p.get("name").and_then(Value::as_str).map(str::trim).filter(|n| !n.is_empty()) {
        Some(n) => n.to_string(),
        None => {
            let n = s.tools.presets.iter().filter(|b| b.name.starts_with("Sampled Brush")).count() + 1;
            format!("Sampled Brush {n}")
        }
    };
    s.execute("brush.defineFromSelection", json!({"name": name}))
}

/// The path Define Custom Shape uses: `"work"`, a saved path name, else the work path, the
/// active shape layer, the active layer's vector mask, or the last saved path.
pub(crate) fn current_path(doc: &Document, active: Option<LayerId>, spec: Option<&str>) -> Option<Path> {
    let ok = |p: &Path| !p.subpaths.is_empty();
    match spec {
        Some("work") => return doc.work_path.clone().filter(ok),
        Some(name) => return doc.paths.iter().find(|n| n.name == name).map(|n| n.path.clone()).filter(ok),
        None => {}
    }
    if let Some(p) = doc.work_path.clone().filter(ok) {
        return Some(p);
    }
    if let Some(l) = active.and_then(|id| doc.layer(id)) {
        if let LayerContent::Shape(sh) = &l.content
            && ok(&sh.path)
        {
            return Some(sh.path.clone());
        }
        if let Some(vm) = l.vector_mask.as_ref().filter(|v| ok(&v.path)) {
            return Some(vm.path.clone());
        }
    }
    doc.paths.last().map(|n| n.path.clone()).filter(ok)
}

pub(super) fn can_define_shape(s: &Session) -> std::result::Result<(), String> {
    let d = s.active().ok_or("no document open")?;
    current_path(&d.doc, d.active_layer, None).map(|_| ()).ok_or_else(|| "select a path or shape layer first".into())
}

pub(super) fn define_custom_shape(s: &mut Session, p: &Value) -> Result<Value> {
    let st = s.active().ok_or(EngineError::NoDocument)?;
    let path = current_path(&st.doc, st.active_layer, p.get("path").and_then(Value::as_str)).ok_or_else(|| bad("edit.defineCustomShape", "no such path"))?;
    let name = p
        .get("name")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|n| !n.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| format!("Shape {}", s.edit_state.custom_shapes.len() + 1));
    let shapes = &mut s.edit_state.custom_shapes;
    match shapes.iter_mut().find(|c| c.name == name) {
        Some(c) => c.path = path,
        None => shapes.push(CustomShape { name: name.clone(), path }),
    }
    Ok(json!({"name": name, "count": shapes.len()}))
}

// ------------------------------------------------------------------ presets

/// Libraries the Preset Manager edits (patterns export as `.pat` with `pattern.export`). The kinds
/// after `patterns` are the IbnKabed build's: Photoshop manages every preset kind in one place.
const PRESET_KINDS: [&str; 9] = ["brushes", "customShapes", "patterns", "gradients", "swatches", "styles", "shapes", "tools", "contours"];

/// A preset library as one flat list, its folders end to end, the way the Preset Manager shows it.
trait Library {
    fn names(&self) -> Vec<String>;
    fn rename(&mut self, i: usize, name: String);
    fn remove(&mut self, i: usize);
    /// Moves preset `i` to position `to` of the flat list, into the folder that position is in.
    fn shift(&mut self, i: usize, to: usize);
    /// The folders in order with how many presets each holds; one without a name where the library
    /// has none.
    fn folders(&self) -> Vec<(String, usize)> {
        vec![(String::new(), self.names().len())]
    }
    /// Moves preset `i` into folder `folder`, before the one now at position `slot` of it.
    fn land(&mut self, i: usize, _folder: usize, slot: usize) {
        self.shift(i, if i < slot { slot - 1 } else { slot });
    }
}

/// The folder and the index in it of flat position `i`.
fn place<T>(groups: &[Group<T>], mut i: usize) -> Option<(usize, usize)> {
    for (g, group) in groups.iter().enumerate() {
        if i < group.items.len() {
            return Some((g, i));
        }
        i -= group.items.len();
    }
    None
}

impl<T: Named> Library for Vec<Group<T>> {
    fn names(&self) -> Vec<String> {
        self.iter().flat_map(|g| &g.items).map(|p| p.name().to_owned()).collect()
    }
    fn rename(&mut self, i: usize, name: String) {
        if let Some((g, i)) = place(self, i) {
            self[g].items[i].set_name(name);
        }
    }
    fn remove(&mut self, i: usize) {
        if let Some((g, i)) = place(self, i) {
            self[g].items.remove(i);
        }
    }
    fn shift(&mut self, i: usize, to: usize) {
        let last = self.iter().map(|g| g.items.len()).sum::<usize>().saturating_sub(1);
        let to = to.min(last);
        let (Some((g, at)), Some((tg, _))) = (place(self, i), place(self, to)) else { return };
        let item = self[g].items.remove(at);
        // Positions before the target folder, now that the preset is out of the list.
        let before: usize = self[..tg].iter().map(|g| g.items.len()).sum();
        let target = &mut self[tg].items;
        target.insert(to.saturating_sub(before).min(target.len()), item);
    }
    fn folders(&self) -> Vec<(String, usize)> {
        self.iter().map(|g| (g.name.clone(), g.items.len())).collect()
    }
    fn land(&mut self, i: usize, folder: usize, slot: usize) {
        let Some((g, at)) = place(self, i) else { return };
        if folder >= self.len() {
            return;
        }
        let item = self[g].items.remove(at);
        let slot = if g == folder && at < slot { slot - 1 } else { slot };
        let target = &mut self[folder].items;
        target.insert(slot.min(target.len()), item);
    }
}

impl Library for Vec<ToolPreset> {
    fn names(&self) -> Vec<String> {
        self.iter().map(|p| p.name.clone()).collect()
    }
    fn rename(&mut self, i: usize, name: String) {
        if let Some(p) = self.get_mut(i) {
            p.name = name;
        }
    }
    fn remove(&mut self, i: usize) {
        if i < self.len() {
            Vec::remove(self, i);
        }
    }
    fn shift(&mut self, i: usize, to: usize) {
        crate::move_item(self, i, to);
    }
}

/// The user contours of the Layer Style dialog, after its standard ones.
impl Library for Vec<photal_doc::Contour> {
    fn names(&self) -> Vec<String> {
        self.iter().map(|c| crate::contour_lib_cmds::name_of(c).to_owned()).collect()
    }
    fn rename(&mut self, i: usize, name: String) {
        if let Some(photal_doc::Contour::Custom { name: old, .. }) = self.get_mut(i) {
            *old = name;
        }
    }
    fn remove(&mut self, i: usize) {
        if i < self.len() {
            Vec::remove(self, i);
        }
    }
    fn shift(&mut self, i: usize, to: usize) {
        crate::move_item(self, i, to);
    }
}

/// The panel library `kind` names (`None`: brushes, custom shapes and patterns keep their own).
fn library<'a>(p: &'a crate::presets::PresetState, kind: &str) -> Option<&'a dyn Library> {
    Some(match kind {
        "gradients" => &p.gradients,
        "swatches" => &p.swatches,
        "styles" => &p.styles,
        "shapes" => &p.shapes,
        "tools" => &p.tool_presets,
        "contours" => &p.contours,
        _ => return None,
    })
}

fn library_mut<'a>(p: &'a mut crate::presets::PresetState, kind: &str) -> Option<&'a mut dyn Library> {
    Some(match kind {
        "gradients" => &mut p.gradients,
        "swatches" => &mut p.swatches,
        "styles" => &mut p.styles,
        "shapes" => &mut p.shapes,
        "tools" => &mut p.tool_presets,
        "contours" => &mut p.contours,
        _ => return None,
    })
}

/// `rename`, `delete` and `move` on a panel library.
fn edit_library(s: &mut Session, kind: &str, i: usize, action: &str, p: &Value, cmd: &str) -> Result<()> {
    let lib = library_mut(&mut s.presets, kind).ok_or_else(|| bad(cmd, format!("unknown preset kind `{kind}`")))?;
    match action {
        "rename" => {
            let new = p.get("newName").and_then(Value::as_str).map(str::trim).filter(|n| !n.is_empty()).ok_or_else(|| bad(cmd, "missing `newName`"))?;
            // The panels find a preset by its name.
            if lib.names().iter().enumerate().any(|(j, n)| j != i && n == new) {
                return Err(bad(cmd, format!("a preset named \"{new}\" already exists")));
            }
            // A name alone selects a standard contour, so a user contour never takes one's name.
            if kind == "contours" && (crate::layer_style::builtin_contour(new).is_some() || new.chars().count() > crate::contour_lib_cmds::MAX_NAME) {
                return Err(bad(cmd, format!("\"{new}\" can't name a contour")));
            }
            lib.rename(i, new.to_owned());
        }
        "delete" => lib.remove(i),
        "move" if p.get("folder").is_some() => {
            let (folder, slot) = landing(p, &lib.folders(), cmd)?;
            lib.land(i, folder, slot);
        }
        "move" => lib.shift(i, p.get("to").and_then(Value::as_u64).ok_or_else(|| bad(cmd, "missing `to`"))? as usize),
        other => return Err(bad(cmd, format!("unknown action `{other}` (list|rename|delete|move)"))),
    }
    s.presets.rev += 1;
    Ok(())
}

/// `folder` and `slot` of a move into a folder (what a drag in the Preset Manager asks for).
fn landing(p: &Value, folders: &[(String, usize)], cmd: &str) -> Result<(usize, usize)> {
    let number = |k: &str| p.get(k).and_then(Value::as_u64).and_then(|n| usize::try_from(n).ok());
    let folder = number("folder").filter(|f| *f < folders.len()).ok_or_else(|| bad(cmd, "no such folder"))?;
    Ok((folder, number("slot").unwrap_or(0).min(folders[folder].1)))
}

/// A brush's folder as one title: its group and the folders inside it.
fn brush_folder(b: &photal_paint::BrushPreset) -> String {
    std::iter::once(&b.group).chain(&b.folder).map(String::as_str).collect::<Vec<_>>().join(" › ")
}

/// The folders of `kind` in the order of its list, each with how many presets it holds.
fn preset_folders(s: &Session, kind: &str) -> Vec<(String, usize)> {
    if kind == "brushes" {
        // Presets of one folder stand together in the list; a folder split in two shows twice.
        let mut out: Vec<(String, usize)> = Vec::new();
        for b in &s.tools.presets {
            let title = brush_folder(b);
            match out.last_mut() {
                Some((name, n)) if *name == title => *n += 1,
                _ => out.push((title, 1)),
            }
        }
        return out;
    }
    library(&s.presets, kind).map_or_else(|| vec![(String::new(), preset_names(s, kind).map_or(0, |n| n.len()))], Library::folders)
}

/// Moves a brush, custom shape or pattern into a folder of its list.
fn land(s: &mut Session, kind: &str, i: usize, p: &Value, cmd: &str) -> Result<()> {
    let folders = preset_folders(s, kind);
    let (folder, slot) = landing(p, &folders, cmd)?;
    let start: usize = folders[..folder].iter().map(|(_, n)| n).sum();
    let at = start + slot;
    let to = if i < at { at - 1 } else { at };
    match kind {
        "brushes" => {
            let home = s.tools.presets.get(start).map(|b| (b.group.clone(), b.folder.clone()));
            crate::move_item(&mut s.tools.presets, i, to);
            if let (Some(b), Some((group, inner))) = (s.tools.presets.get_mut(to), home)
                && (b.group != group || b.folder != inner)
            {
                (b.group, b.folder) = (group, inner);
                // As in the Brushes panel: a built-in moved elsewhere is the user's now.
                b.builtin = false;
            }
        }
        "patterns" => {
            crate::move_item(&mut s.patterns.items, i, to);
        }
        _ => {
            crate::move_item(&mut s.edit_state.custom_shapes, i, to);
        }
    }
    Ok(())
}

fn preset_names(s: &Session, kind: &str) -> Option<Vec<String>> {
    Some(match kind {
        "brushes" => s.tools.presets.iter().map(|b| b.name.clone()).collect(),
        "customShapes" => s.edit_state.custom_shapes.iter().map(|c| c.name.clone()).collect(),
        "patterns" => s.patterns.items.iter().map(|p| p.name.clone()).collect(),
        _ => library(&s.presets, kind)?.names(),
    })
}

fn preset_index(s: &Session, kind: &str, p: &Value) -> Result<usize> {
    let names = preset_names(s, kind).ok_or_else(|| bad("edit.presets.presetManager", format!("unknown preset kind `{kind}` ({})", PRESET_KINDS.join("|"))))?;
    if let Some(i) = p.get("index").and_then(Value::as_u64) {
        return if (i as usize) < names.len() { Ok(i as usize) } else { Err(bad("edit.presets.presetManager", format!("no preset {i}"))) };
    }
    let name = p.get("name").and_then(Value::as_str).ok_or_else(|| bad("edit.presets.presetManager", "give `index` or `name`"))?;
    names.iter().position(|n| n == name).ok_or_else(|| bad("edit.presets.presetManager", format!("no preset named `{name}`")))
}

pub(super) fn preset_manager(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "edit.presets.presetManager";
    let action = str_or(p, "action", "list");
    if action == "list" {
        let kinds: Vec<&str> = match p.get("kind").and_then(Value::as_str) {
            Some(k) => vec![k],
            None => PRESET_KINDS.to_vec(),
        };
        let mut out = serde_json::Map::new();
        for k in kinds {
            out.insert(k.to_string(), json!(preset_names(s, k).ok_or_else(|| bad(cmd, format!("unknown preset kind `{k}`")))?));
        }
        return Ok(Value::Object(out));
    }
    let kind = p.get("kind").and_then(Value::as_str).ok_or_else(|| bad(cmd, "missing `kind`"))?.to_string();
    if action == "folders" {
        let known = preset_names(s, &kind).is_some();
        let folders: Vec<Value> = preset_folders(s, &kind).into_iter().map(|(name, count)| json!({"name": name, "count": count})).collect();
        return if known { Ok(json!({ "folders": folders })) } else { Err(bad(cmd, format!("unknown preset kind `{kind}`"))) };
    }
    let i = preset_index(s, &kind, p)?;
    if library(&s.presets, &kind).is_some() {
        edit_library(s, &kind, i, action, p, cmd)?;
        return Ok(json!({kind.clone(): preset_names(s, &kind)}));
    }
    match action {
        "rename" => {
            let new =
                p.get("newName").and_then(Value::as_str).map(str::trim).filter(|n| !n.is_empty()).ok_or_else(|| bad(cmd, "missing `newName`"))?.to_string();
            match kind.as_str() {
                // Same rules as Brush Settings: no duplicate names (case-insensitive), the current
                // preset follows, a renamed built-in is the user's preset now (and persists as one).
                "brushes" => crate::brush_preset_cmds::rename_at(s, i, &new, cmd)?,
                "patterns" => s.patterns.items[i].name = new,
                _ => s.edit_state.custom_shapes[i].name = new,
            }
        }
        "delete" => match kind.as_str() {
            "brushes" => {
                let gone = s.tools.presets.remove(i);
                crate::brush_cmds::forget_deleted_preset(s, &gone.name);
            }
            "patterns" => drop(s.patterns.items.remove(i)),
            _ => drop(s.edit_state.custom_shapes.remove(i)),
        },
        "move" if p.get("folder").is_some() => land(s, &kind, i, p, cmd)?,
        "move" => {
            let to = p.get("to").and_then(Value::as_u64).ok_or_else(|| bad(cmd, "missing `to`"))? as usize;
            match kind.as_str() {
                "brushes" => crate::move_item(&mut s.tools.presets, i, to),
                "patterns" => crate::move_item(&mut s.patterns.items, i, to),
                _ => crate::move_item(&mut s.edit_state.custom_shapes, i, to),
            };
        }
        other => return Err(bad(cmd, format!("unknown action `{other}` (list|rename|delete|move)"))),
    }
    if kind == "brushes" {
        s.brush_presets_changed();
    }
    Ok(json!({kind.clone(): preset_names(s, &kind)}))
}

/// Exported preset file (`.pcpresets`, JSON).
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct PresetFile {
    pub format: String,
    pub version: u32,
    pub brushes: Vec<photal_paint::BrushPreset>,
    pub custom_shapes: Vec<CustomShape>,
    pub tool_presets: Vec<crate::presets::tools::ToolPreset>,
}

pub const PRESET_FORMAT: &str = "photal-presets";
