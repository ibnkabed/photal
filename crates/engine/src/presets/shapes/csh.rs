//! Photoshop custom shape sets: import one whole before changing the persistent library, and
//! (IbnKabed build) export the library, a group or named shapes as one.

use std::collections::{HashMap, HashSet};

use serde_json::{Value, json};

use super::{CommandSpec, Group, Session, ShapePreset, all_groups, always, bad, fit, lookup};
use crate::Result;

const CMD: &str = "shape.presets.importCsh";
const EXPORT: &str = "shape.presets.exportCsh";
/// The reference rectangle's longer side in a written set; Photoshop scales the shape anyway.
const EXPORT_SIDE: f64 = 1000.0;

pub(super) fn export_spec() -> CommandSpec {
    CommandSpec {
        id: EXPORT,
        label: "Export Shapes…",
        menu: &[],
        shortcut: None,
        params: r#"{"path":str? (.csh; without it the file comes back as base64 `data`),"group":str?,"shapes":[name]?} → {count,bytes,path|data}; the whole library, one group or the named shapes"#,
        enabled: always,
        run: export,
        journal: false,
    }
}

/// `preset` as a set stores it: its path as fractions of its own bounds.
fn record(preset: &ShapePreset) -> Result<photal_psd::csh::CshShape> {
    let Some((x0, y0, x1, y1)) = preset.path.control_bounds().filter(|b| [b.0, b.1, b.2, b.3].iter().all(|v| v.is_finite())) else {
        return Err(bad(EXPORT, format!("shape {:?} has no path", preset.name)));
    };
    let (w, h) = (x1 - x0, y1 - y0);
    let scale = EXPORT_SIDE / w.max(h).max(1.0e-6);
    // A straight line has no height (or width) of its own: it still needs a pixel of rectangle.
    let (width, height) = (((w * scale).round() as u32).max(1), ((h * scale).round() as u32).max(1));
    let path = fit(&preset.path, [0.0, 0.0, f64::from(width), f64::from(height)], false);
    let path = photal_io::vector_map::path_to_records(&path, width, height);
    let id = preset.id.clone().unwrap_or_else(|| made_id(&preset.name, &path.to_bytes()));
    Ok(photal_psd::csh::CshShape { name: preset.name.clone(), id, bounds: [0, 0, height as i32, width as i32], path })
}

/// An identity for a shape drawn here, the same each time the same shape is written.
fn made_id(name: &str, path: &[u8]) -> String {
    let hash = |seed: u64| name.bytes().chain(path.iter().copied()).fold(seed, |h, b| (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3));
    let (a, b) = (hash(0xcbf2_9ce4_8422_2325), hash(0x8422_2325_cbf2_9ce4));
    format!("{:08x}-{:04x}-4{:03x}-a{:03x}-{:012x}", a >> 32, (a >> 16) & 0xffff, a & 0xfff, b >> 52, b & 0xffff_ffff_ffff)
}

fn export(s: &mut Session, p: &Value) -> Result<Value> {
    let group = match p.get("group") {
        None | Some(Value::Null) => None,
        Some(v) => Some(v.as_str().ok_or_else(|| bad(EXPORT, "`group` must be a string"))?),
    };
    let chosen: Vec<ShapePreset> = match (p.get("shapes"), group) {
        (Some(v), _) => {
            let names = v.as_array().and_then(|l| l.iter().map(Value::as_str).collect::<Option<Vec<_>>>());
            let names = names.ok_or_else(|| bad(EXPORT, "`shapes` must be a list of shape names"))?;
            names.into_iter().map(|n| lookup(s, n, group, EXPORT)).collect::<Result<_>>()?
        }
        (None, Some(g)) => all_groups(s).into_iter().find(|x| x.name == g).ok_or_else(|| bad(EXPORT, format!("no shape group \"{g}\"")))?.items,
        (None, None) => all_groups(s).into_iter().flat_map(|g| g.items).collect(),
    };
    if chosen.is_empty() {
        return Err(bad(EXPORT, "no shapes to export"));
    }
    let shapes = chosen.iter().map(record).collect::<Result<Vec<_>>>()?;
    let bytes = photal_psd::csh::write(&shapes).map_err(|e| bad(EXPORT, e.to_string()))?;
    let mut out = json!({"count": shapes.len(), "bytes": bytes.len()});
    match p.get("path") {
        Some(v) => {
            let path = v.as_str().filter(|x| !x.trim().is_empty()).ok_or_else(|| bad(EXPORT, "`path` must be a non-empty string"))?;
            crate::file_cmds::write_file(path, &bytes)?;
            out["path"] = json!(path);
        }
        None => out["data"] = json!(photal_paint::tile::b64_encode(&bytes)),
    }
    Ok(out)
}

pub(super) fn spec() -> CommandSpec {
    CommandSpec {
        id: CMD,
        label: "Import Shapes",
        menu: &[],
        shortcut: None,
        params: r#"{"path":str (.csh) | "data":str (base64),"group":str?} → {group,count,names}; appends a uniquely named group, never replaces existing presets"#,
        enabled: always,
        run: import,
        journal: true,
    }
}

/// Parse and convert the complete set before applying any library changes.
/// Group and shape names are resolved against the live library on apply, not the worker's
/// snapshot, so edits made while the job runs do not introduce duplicate addressable names.
/// Conversion fits each path into a 100-by-100 reference box while preserving its aspect ratio.
fn import(s: &mut Session, p: &Value) -> Result<Value> {
    let group = p
        .get("group")
        .map(|v| v.as_str().map(str::trim).filter(|n| !n.is_empty()).map(str::to_owned).ok_or_else(|| bad(CMD, "`group` must be a non-empty string")))
        .transpose()?;
    let params = p.clone();
    crate::jobs::run(
        s,
        "Import Shapes",
        false,
        move |ctx| {
            ctx.check()?;
            let (bytes, stem) = crate::preset_import_cmds::file_bytes_limited(&params, CMD, ".csh file", photal_psd::csh::MAX_FILE_BYTES as u64)?;
            let shapes = photal_psd::csh::parse(&bytes).map_err(|e| bad(CMD, e.to_string()))?;
            if shapes.is_empty() {
                return Err(bad(CMD, "the CSH set contains no shapes"));
            }
            let mut items = Vec::with_capacity(shapes.len());
            for shape in shapes {
                ctx.check()?;
                let [top, left, bottom, right] = shape.bounds;
                // The parser validates ordering; widen before subtraction for signed bounds.
                let width = u32::try_from(i64::from(right) - i64::from(left)).map_err(|_| bad(CMD, "shape width exceeds supported bounds"))?;
                let height = u32::try_from(i64::from(bottom) - i64::from(top)).map_err(|_| bad(CMD, "shape height exceeds supported bounds"))?;
                let path = photal_io::vector_map::path_from_records(&shape.path, width, height);
                if path.is_empty() {
                    return Err(bad(CMD, format!("shape {:?} has no path", shape.name)));
                }
                let path = fit(&path, [0.0, 0.0, 100.0, 100.0], true);
                // Photoshop stores some preset names as `$$$/…/Key=Shown`. The Shapes panel
                // renders the stored name, so keep the text after `=`.
                let shown = photal_doc::pattern::display_name(&shape.name);
                let name = if shown.trim().is_empty() { "Shape".to_owned() } else { shown.to_owned() };
                // Keep opaque IDs unchanged. An anonymous preset remains usable by name;
                // repeated IDs are checked against geometry when a filter resolves them.
                let id = (!shape.id.is_empty()).then_some(shape.id);
                items.push(ShapePreset { name, path, id });
            }
            let group = group.unwrap_or_else(|| if stem.is_empty() { "Imported Shapes".into() } else { stem });
            Ok((group, items))
        },
        |s, (group, mut items)| {
            let group = super::super::gradients::unique_group(&s.presets.shapes, &group);
            let mut taken: HashSet<String> = s.presets.shapes.iter().flat_map(|g| g.items.iter().map(|i| i.name.clone())).collect();
            taken.extend(s.edit_state.custom_shapes.iter().map(|c| c.name.clone()));
            let mut suffixes: HashMap<String, usize> = HashMap::new();
            for item in &mut items {
                let base = item.name.clone();
                let suffix = suffixes.entry(base.clone()).or_insert(2);
                while !taken.insert(item.name.clone()) {
                    item.name = format!("{base} {suffix}");
                    *suffix += 1;
                }
            }
            let names: Vec<String> = items.iter().map(|i| i.name.clone()).collect();
            let result = json!({"group": group, "count": items.len(), "names": names});
            s.presets.shapes.push(Group::new(&group, items));
            s.presets_changed();
            Ok(result)
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_exported_library_imports_with_the_same_outlines() {
        let mut s = Session::new();
        let before: Vec<ShapePreset> = all_groups(&s).into_iter().flat_map(|g| g.items).collect();
        let r = s.execute(EXPORT, json!({})).unwrap();
        assert_eq!(r["count"], before.len());
        let r = s.execute(CMD, json!({"data": r["data"], "group": "Back"})).unwrap();
        assert_eq!(r["count"], before.len());
        let back = s.presets.shapes.iter().find(|g| g.name == "Back").unwrap().items.clone();
        for (a, b) in back.iter().zip(&before) {
            assert!(a.name.starts_with(&b.name), "{} vs {}", a.name, b.name);
            assert_eq!(a.path.subpaths.len(), b.path.subpaths.len(), "{}", b.name);
            let (x, y) = (fit(&a.path, [0.0, 0.0, 100.0, 100.0], true), fit(&b.path, [0.0, 0.0, 100.0, 100.0], true));
            let (p, q) = (x.control_bounds().unwrap(), y.control_bounds().unwrap());
            for (m, n) in [(p.0, q.0), (p.1, q.1), (p.2, q.2), (p.3, q.3)] {
                assert!((m - n).abs() < 0.2, "{}: {p:?} {q:?}", b.name);
            }
        }
        let one = s.execute(EXPORT, json!({"shapes": [before[0].name]})).unwrap();
        assert_eq!(one["count"], 1);
        assert!(s.execute(EXPORT, json!({"shapes": ["no such shape"]})).is_err());
        assert!(s.execute(EXPORT, json!({"group": "no such group"})).is_err());
    }
}
