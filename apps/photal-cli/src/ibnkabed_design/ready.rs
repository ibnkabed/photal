//! IbnKabed build: the ready parts of a design: templates filled from the command line, icons by name
//! and the sheets that show what there is. The parts themselves are in `photal_engine::ibnkabed_shelf`.

use std::collections::BTreeMap;
use std::path::Path;

use photal_engine::ibnkabed_shelf::{self as shelf, Icon, Template};
use serde_json::{Map, Value, json};

use super::spec::nearest;
use crate::ibnkabed_pixels::Folder;

/// Most icons drawn on one sheet; the answer still names how many there are.
pub(super) const SHEET: usize = 60;

// ---------------------------------------------------------------- icons

/// Puts the drawing of every icon named `set:name` in `folder` and its file in the spec.
pub(super) fn icons(v: &mut Value, path: &str, folder: &Folder, mistakes: &mut Vec<String>) {
    match v {
        Value::Array(a) => a.iter_mut().enumerate().for_each(|(i, e)| icons(e, &format!("{path}[{i}]"), folder, mistakes)),
        Value::Object(o) => {
            for (k, e) in o.iter_mut() {
                let at = if path.is_empty() { k.clone() } else { format!("{path}.{k}") };
                match (k.as_str(), e.as_str()) {
                    ("src" | "image", Some(src)) if shelf::is_icon(src) => match drawing(src, folder) {
                        Ok(file) => *e = json!(file),
                        Err(why) => mistakes.push(format!("{at}: {why}")),
                    },
                    _ => icons(e, &at, folder, mistakes),
                }
            }
        }
        _ => {}
    }
}

fn drawing(src: &str, folder: &Folder) -> Result<String, String> {
    let icon = shelf::icon(src)?;
    let file = folder.path(&format!("{}-{}.svg", icon.name, icon.weight));
    std::fs::write(&file, shelf::svg(&icon)?).map_err(|e| e.to_string())?;
    Ok(file.to_string_lossy().into_owned())
}

/// A sheet of icons with the names a design writes.
pub(super) fn icon_sheet(found: &[Icon]) -> Value {
    let cells: Vec<Value> = found
        .iter()
        .map(|i| {
            json!({"type": "group", "width": 200, "gap": 18, "align": "center", "elements": [
                {"type": "icon", "src": i.src(), "size": 88, "color": "#1f2937"},
                {"type": "text", "text": i.src().replacen(':', ":\n", 1), "size": 17, "width": "fill", "align": "center", "maxLines": 3, "color": "#4b5563", "allow": ["small", "overflow"]}]})
        })
        .collect();
    sheet(&cells, 6, 236.0, 196.0)
}

/// Cells in rows on white.
fn sheet(cells: &[Value], across: usize, w: f64, h: f64) -> Value {
    let rows = cells.len().div_ceil(across).max(1);
    let placed: Vec<Value> = cells
        .iter()
        .enumerate()
        .map(|(i, c)| {
            let mut c = c.clone();
            if let Some(o) = c.as_object_mut() {
                o.remove("width");
                o.insert("box".into(), json!([24.0 + (i % across) as f64 * w, 24.0 + (i / across) as f64 * h, w - 24.0, h - 20.0]));
            }
            c
        })
        .collect();
    json!({"size": [across as f64 * w + 24.0, rows as f64 * h + 28.0], "margin": 10, "minText": 12, "theme": {"font": ["Inter", "Cairo"]}, "elements": placed})
}

/// A sheet of the textures, each four tiles together so that a seam would show.
pub(super) fn texture_sheet(names: &[String]) -> Value {
    let cells: Vec<Value> = names
        .iter()
        .map(|n| {
            json!({"type": "group", "gap": 10, "align": "stretch", "elements": [
                {"type": "shape", "name": n, "width": 230, "height": 170, "fill": "#d9d2c3", "texture": {"name": n, "scale": 12}},
                {"type": "text", "text": n, "size": 18, "color": "#374151", "allow": ["small"]}]})
        })
        .collect();
    sheet(&cells, 6, 256.0, 226.0)
}

// ---------------------------------------------------------------- templates

/// A slot's value: words, or a list of rows of cells.
#[derive(Clone, Debug, PartialEq)]
enum Slot {
    Text(String),
    Rows(Vec<Vec<String>>),
}

impl Slot {
    fn is_empty(&self) -> bool {
        match self {
            Slot::Text(t) => t.trim().is_empty(),
            Slot::Rows(r) => r.is_empty(),
        }
    }
}

/// `Tea|8; Coffee|12`, or a line each.
fn rows(text: &str) -> Vec<Vec<String>> {
    let by = if text.contains('\n') { '\n' } else { ';' };
    text.split(by).map(str::trim).filter(|l| !l.is_empty()).map(|l| l.split('|').map(|c| c.trim().to_string()).collect()).collect()
}

/// What a template's slots are, for `--list templates`.
pub(super) fn about(name: &str, t: &Template) -> Value {
    let slots: Map<String, Value> = t
        .slots
        .iter()
        .map(|(k, s)| {
            let kind = if s["file"] == true {
                "picture file"
            } else if s["rows"] == true {
                "rows: cells split by |, rows by ; or lines"
            } else {
                "text"
            };
            let example = if s["file"] == true { Value::Null } else { s["en"].clone() };
            (k.clone(), json!({"is": kind, "example": example}))
        })
        .collect();
    json!({"name": name, "about": t.about, "size": t.spec["size"], "slots": slots})
}

/// The template as a plain spec, its slots filled with `set` (`name=value`) and its own examples for the rest.
/// Picture paths start at `cwd`. A slot set to nothing takes out what is only there for it.
pub(super) fn filled(t: &Template, lang: &str, set: &[String], cwd: &Path) -> Result<Value, Vec<String>> {
    let mut mistakes = Vec::new();
    let mut own: BTreeMap<&str, &str> = BTreeMap::new();
    for s in set {
        let Some((k, v)) = s.split_once('=') else {
            mistakes.push(format!("--set {s}: write name=value"));
            continue;
        };
        if t.slots.contains_key(k) || k == "accent" {
            own.insert(k, v);
        } else {
            let known: Vec<&str> = t.slots.keys().map(String::as_str).chain(["accent"]).collect();
            let hint = nearest(k, known.iter().copied()).map(|n| format!(" (did you mean \"{n}\"?)")).unwrap_or_default();
            mistakes.push(format!("--set {k}: the slots are {}{hint}", known.join(", ")));
        }
    }
    let mut slots: BTreeMap<String, Slot> = BTreeMap::new();
    for (k, s) in &t.slots {
        let example = |v: &Value| match v {
            Value::String(t) => t.clone(),
            Value::Array(a) => a.iter().filter_map(Value::as_str).collect::<Vec<_>>().join("\n"),
            _ => String::new(),
        };
        let text = own.get(k.as_str()).map_or_else(|| example(&s[lang]), |v| v.replace("\\n", "\n"));
        let slot = if s["rows"] == true {
            Slot::Rows(rows(&text))
        } else if s["file"] == true && !text.is_empty() {
            let file = cwd.join(&text);
            if !file.is_file() {
                mistakes.push(format!("--set {k}: {}: there is no such file", file.display()));
            }
            Slot::Text(file.to_string_lossy().into_owned())
        } else {
            Slot::Text(text)
        };
        slots.insert(k.clone(), slot);
    }
    slots.insert("dir".into(), Slot::Text(if lang == "ar" { "rtl" } else { "ltr" }.into()));
    let mut spec = t.spec.clone();
    if let Some(a) = own.get("accent") {
        spec["theme"]["colors"]["accent"] = json!(a);
    }
    if mistakes.is_empty() { fill(&spec, lang, &slots, None).ok_or_else(|| vec!["the template is empty".into()]) } else { Err(mistakes) }
}

/// One row of a repeated element, and all the rows it is one of.
type Row<'a> = Option<(usize, &'a [Vec<String>])>;

/// `v` with its language chosen and its slots filled; nothing when its condition says so.
fn fill(v: &Value, lang: &str, slots: &BTreeMap<String, Slot>, row: Row) -> Option<Value> {
    match v {
        Value::String(s) => Some(json!(words(s, slots, row))),
        Value::Array(list) => {
            let mut out = Vec::new();
            for e in list {
                match e.get("repeat").and_then(Value::as_str).and_then(|n| slots.get(n)) {
                    Some(Slot::Rows(all)) => out.extend((0..all.len()).filter_map(|i| fill(e, lang, slots, Some((i, all))))),
                    _ => out.extend(fill(e, lang, slots, row)),
                }
            }
            Some(Value::Array(out))
        }
        Value::Object(o) => {
            if o.len() == 2 && o.contains_key("en") && o.contains_key("ar") {
                return fill(&o[lang], lang, slots, row);
            }
            let empty = |k: &str| {
                let name = o.get(k)?.as_str()?;
                Some(match name.parse::<usize>() {
                    Ok(cell) => row.and_then(|(i, all)| all[i].get(cell.saturating_sub(1))).is_none_or(String::is_empty),
                    Err(_) => slots.get(name).is_none_or(Slot::is_empty),
                })
            };
            if empty("if") == Some(true) || empty("unless") == Some(false) {
                return None;
            }
            let kept = o.iter().filter(|(k, _)| !matches!(k.as_str(), "if" | "unless" | "repeat"));
            Some(Value::Object(kept.filter_map(|(k, v)| Some((k.clone(), fill(v, lang, slots, row)?))).collect()))
        }
        other => Some(other.clone()),
    }
}

/// `{{title}}` is a slot; in a repeated element `{{1}}` is the row's first cell, `{{2%}}` its second as a share of the
/// column's largest, and `{{#}}` its number.
fn words(s: &str, slots: &BTreeMap<String, Slot>, row: Row) -> String {
    let mut out = String::new();
    let mut rest = s;
    while let Some((before, after)) = rest.split_once("{{") {
        let Some((key, tail)) = after.split_once("}}") else { break };
        out.push_str(before);
        out.push_str(&said(key, slots, row));
        rest = tail;
    }
    out.push_str(rest);
    out
}

fn said(key: &str, slots: &BTreeMap<String, Slot>, row: Row) -> String {
    if let Some((i, all)) = row {
        if key == "#" {
            return (i + 1).to_string();
        }
        if let Some(cell) = key.strip_suffix('%').and_then(|k| k.parse::<usize>().ok()) {
            let of = |r: &Vec<String>| r.get(cell.saturating_sub(1)).map_or(0.0, |c| number(c));
            let most = all.iter().map(of).fold(0.0, f64::max);
            return format!("{:.1}%", if most > 0.0 { (of(&all[i]) / most * 100.0).max(1.0) } else { 1.0 });
        }
        if let Ok(cell) = key.parse::<usize>() {
            return all[i].get(cell.saturating_sub(1)).cloned().unwrap_or_default();
        }
    }
    match slots.get(key) {
        Some(Slot::Text(t)) => t.clone(),
        _ => String::new(),
    }
}

/// The number in a cell, in either digits, whatever is written around it.
fn number(cell: &str) -> f64 {
    let plain: String = cell
        .chars()
        .filter_map(|c| match c {
            '٠'..='٩' => char::from_digit(c as u32 - '٠' as u32, 10),
            '٫' => Some('.'),
            '0'..='9' | '.' => Some(c),
            _ => None,
        })
        .collect();
    plain.trim_matches('.').parse().unwrap_or(0.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn template() -> Template {
        serde_json::from_value(json!({
            "about": {"en": "x", "ar": "س"},
            "slots": {"title": {"en": "Hello", "ar": "أهلًا"}, "photo": {"file": true}, "bars": {"rows": true, "en": ["A|10", "B|40"], "ar": ["أ|١٠", "ب|٤٠"]}},
            "spec": {"size": "post", "direction": "{{dir}}", "theme": {"font": {"en": "Inter", "ar": "Cairo"}, "colors": {"accent": "#111111"}}, "elements": [
                {"type": "text", "text": "{{title}}!"},
                {"type": "image", "if": "photo", "src": "{{photo}}"},
                {"type": "shape", "unless": "photo", "fill": "$accent"},
                {"type": "text", "repeat": "bars", "text": "{{#}} {{1}}", "width": "{{2%}}"}
            ]}
        }))
        .unwrap()
    }

    #[test]
    fn slots_languages_conditions_and_rows_are_filled() {
        let here = Path::new(".");
        let ar = filled(&template(), "ar", &[], here).unwrap();
        assert_eq!((ar["direction"].as_str(), ar["theme"]["font"].as_str()), (Some("rtl"), Some("Cairo")));
        let e = ar["elements"].as_array().unwrap();
        assert_eq!(e.len(), 4, "no photo: its place is the shape's, and a row each: {e:?}");
        assert_eq!((e[0]["text"].as_str(), e[2]["width"].as_str(), e[3]["text"].as_str()), (Some("أهلًا!"), Some("25.0%"), Some("2 ب")));
        let set: Vec<String> = ["title=Sale", "bars=X|5", "accent=#ff0000"].map(String::from).to_vec();
        let en = filled(&template(), "en", &set, here).unwrap();
        assert_eq!(en["elements"].as_array().unwrap().len(), 3);
        assert_eq!((en["elements"][0]["text"].as_str(), en["theme"]["colors"]["accent"].as_str()), (Some("Sale!"), Some("#ff0000")));
    }

    #[test]
    fn a_wrong_slot_and_a_missing_file_are_named() {
        let set: Vec<String> = ["titel=x", "photo=no-such.jpg"].map(String::from).to_vec();
        let e = filled(&template(), "en", &set, Path::new(".")).unwrap_err().join("\n");
        assert!(e.contains("did you mean \"title\"") && e.contains("no such file"), "{e}");
    }
}
