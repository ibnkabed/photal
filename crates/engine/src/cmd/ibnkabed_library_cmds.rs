//! IbnKabed build: local libraries of colours, patterns, images and layers
//! (`library.*`, Window › Libraries).
//!
//! A library is a folder under [`Session::libraries`] and an item one file in it, named as the item
//! is: `.color` (JSON), `.pat`, a picture as it came, or `.pcraft` for layers. There is no index, so
//! a file copied into the folder by hand is an item too. An item is used as a copy or, for pictures
//! and layers, as a linked smart object that follows the library's file.

use std::path::{Path, PathBuf};

use photal_doc::{Document, LayerId};
use photal_geom::{Rect, Size};
use serde_json::{Value, json};

use crate::commands::{CommandSpec, always};
use crate::file_cmds::{file_name, read_file, str_param, write_file};
use crate::ibnkabed_shelf as shelf;
use crate::layer_copy_cmds as copy;
use crate::{EngineError, Result, Session};

/// Longest library or item name, in characters.
const MAX_NAME: usize = 100;
/// Most libraries, and most items of one library, that are listed.
const MAX_LISTED: usize = 5000;
/// Characters Windows doesn't take in a file name.
const FORBIDDEN: &str = "<>:\"/\\|?*";
const RESERVED: [&str; 4] = ["CON", "PRN", "AUX", "NUL"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Color,
    Pattern,
    Image,
    Layer,
}

impl Kind {
    fn name(self) -> &'static str {
        match self {
            Kind::Color => "color",
            Kind::Pattern => "pattern",
            Kind::Image => "image",
            Kind::Layer => "layer",
        }
    }

    /// The kind of item a file is, by its extension.
    fn of(ext: &str) -> Option<Kind> {
        Some(match ext.to_ascii_lowercase().as_str() {
            "color" => Kind::Color,
            "pat" => Kind::Pattern,
            "pcraft" => Kind::Layer,
            e if photal_codecs::from_extension(e).is_some() || matches!(e, "psd" | "psb" | "svg" | "pdf") => Kind::Image,
            _ => return None,
        })
    }
}

fn bad(cmd: &str, msg: impl Into<String>) -> EngineError {
    EngineError::BadParams { cmd: cmd.into(), msg: msg.into() }
}

fn io(path: &Path, e: &std::io::Error) -> EngineError {
    EngineError::Other(format!("{}: {e}", path.display()))
}

/// A name that is safe as a file or folder name on every system.
fn checked(cmd: &str, name: &str) -> Result<String> {
    let name = name.trim();
    let stem = name.split('.').next().unwrap_or(name).to_ascii_uppercase();
    let port = |p: &str| stem.strip_prefix(p).is_some_and(|n| n.len() == 1 && n.chars().all(|c| c.is_ascii_digit()));
    let fine = !name.is_empty()
        && name.chars().count() <= MAX_NAME
        && !name.starts_with('.')
        && !name.ends_with('.')
        && !name.chars().any(|c| c.is_control() || FORBIDDEN.contains(c))
        && !RESERVED.contains(&stem.as_str())
        && !port("COM")
        && !port("LPT");
    if fine { Ok(name.to_string()) } else { Err(bad(cmd, format!("a library or item name can't be empty, start or end with a dot, or hold {FORBIDDEN}"))) }
}

fn root(s: &Session) -> Result<PathBuf> {
    s.libraries.clone().ok_or_else(|| EngineError::Other("this session has no libraries folder".into()))
}

/// The folder of the library `p` names, which must exist.
fn library(s: &Session, p: &Value, cmd: &str) -> Result<PathBuf> {
    let name = checked(cmd, str_param(p, "library", cmd)?)?;
    let dir = root(s)?.join(&name);
    if own(s, p).is_some() {
        return Err(bad(cmd, format!("\"{name}\" comes with Photal and is read-only")));
    }
    if dir.is_dir() { Ok(dir) } else { Err(bad(cmd, format!("no library \"{name}\""))) }
}

/// The items of `dir` by name: `(name, kind, file)`.
fn items(dir: &Path) -> Vec<(String, Kind, PathBuf)> {
    let mut found: Vec<_> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let path = e.path();
            let kind = Kind::of(path.extension()?.to_str()?)?;
            let name = path.file_stem()?.to_str()?.to_string();
            path.is_file().then_some((name, kind, path))
        })
        .take(MAX_LISTED)
        .collect();
    found.sort_by_key(|(name, _, path)| (name.to_lowercase(), path.clone()));
    found
}

/// The item `p` names (`item`, and `kind` when two kinds share the name).
fn item(dir: &Path, p: &Value, cmd: &str) -> Result<(String, Kind, PathBuf)> {
    let name = str_param(p, "item", cmd)?;
    let kind = p.get("kind").and_then(Value::as_str);
    items(dir).into_iter().find(|(n, k, _)| n == name && kind.is_none_or(|w| w == k.name())).ok_or_else(|| bad(cmd, format!("no item \"{name}\"")))
}

fn read_color(path: &Path) -> Option<[f64; 4]> {
    let v: Value = serde_json::from_slice(&read_file(path.to_str()?).ok()?).ok()?;
    let c = v.get("rgba")?.as_array()?;
    let at = |i: usize| c.get(i).and_then(Value::as_f64).filter(|n| (0.0..=1.0).contains(n));
    Some([at(0)?, at(1)?, at(2)?, at(3)?])
}

fn list(s: &mut Session, _: &Value) -> Result<Value> {
    let root = root(s)?;
    let mut dirs: Vec<PathBuf> = std::fs::read_dir(&root).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.is_dir()).take(MAX_LISTED).collect();
    dirs.sort_by_key(|p| p.to_string_lossy().to_lowercase());
    let mut libraries: Vec<Value> = dirs
        .iter()
        .filter_map(|d| {
            let name = d.file_name()?.to_str().filter(|n| !n.starts_with('.'))?;
            let items: Vec<Value> = items(d)
                .into_iter()
                .map(|(name, kind, path)| {
                    let mut v = json!({"name": name, "kind": kind.name(), "path": path.to_string_lossy()});
                    if kind == Kind::Color {
                        v["color"] = json!(read_color(&path));
                    }
                    v
                })
                .collect();
            Some(json!({"name": name, "items": items}))
        })
        .collect();
    let own = own_libraries(&libraries);
    libraries.extend(own);
    Ok(json!({"folder": root.to_string_lossy(), "libraries": libraries}))
}

// ------------------------------------------------------------ what comes with Photal

/// The read-only libraries that come with Photal: the name shown, and the icon set it is (none for the textures).
const OWN: [(&str, Option<&str>); 3] = [("Phosphor", Some("phosphor")), ("Tabler", Some("tabler")), ("Textures", None)];
/// Most icons one search hands back.
const MAX_FOUND: usize = 1000;

/// The own library `p` names, unless the user has one of that name.
fn own(s: &Session, p: &Value) -> Option<Option<&'static str>> {
    let name = p.get("library")?.as_str()?;
    let set = OWN.iter().find(|(n, _)| *n == name)?.1;
    let taken = s.libraries.as_ref().is_some_and(|r| r.join(name).is_dir());
    (!taken).then_some(set)
}

/// The own libraries as `library.list` tells them: the icons are thousands, so they are searched, not listed.
fn own_libraries(taken: &[Value]) -> Vec<Value> {
    OWN.iter()
        .filter(|(name, _)| !taken.iter().any(|l| l["name"] == *name))
        .filter_map(|(name, set)| match set {
            Some(set) => {
                let known = shelf::sets().get(*set)?;
                let mut weights: Vec<&str> = known.icons.values().flat_map(|a| a.weights.iter().map(String::as_str)).collect();
                weights.sort_unstable();
                weights.dedup();
                Some(json!({"name": name, "readOnly": true, "icons": known.icons.len(), "weights": weights, "items": []}))
            }
            None => {
                let items: Vec<Value> =
                    shelf::textures().into_iter().map(|(n, path)| json!({"name": n, "kind": "image", "path": path.to_string_lossy()})).collect();
                (!items.is_empty()).then(|| json!({"name": name, "readOnly": true, "items": items}))
            }
        })
        .collect()
}

fn search(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "library.search";
    let set = own(s, p).flatten().ok_or_else(|| bad(cmd, "`library` is Phosphor or Tabler"))?;
    let query = p.get("query").and_then(Value::as_str).unwrap_or_default();
    let weight = p.get("weight").and_then(Value::as_str).filter(|w| !w.is_empty());
    let limit = p.get("limit").and_then(Value::as_u64).map_or(200, |n| usize::try_from(n).unwrap_or(MAX_FOUND)).min(MAX_FOUND);
    let found = shelf::search(query, Some(set), weight);
    let items: Vec<Value> = found.iter().take(limit).map(|i| json!({"name": i.name, "kind": "image", "weight": i.weight, "item": i.src()})).collect();
    Ok(json!({"items": items, "found": found.len()}))
}

/// Places an icon as the vector picture it is, or a texture as a picture.
fn place_own(s: &mut Session, set: Option<&str>, p: &Value, cmd: &str) -> Result<Value> {
    s.active().ok_or(EngineError::NoDocument)?;
    let name = str_param(p, "item", cmd)?;
    if set.is_some() {
        let icon = shelf::icon(name).map_err(|e| bad(cmd, e))?;
        let bytes = shelf::svg(&icon).map_err(EngineError::Other)?;
        return crate::file_cmds::place_bytes(s, &format!("{}.svg", icon.name), bytes, None, &json!({}));
    }
    let (_, path) = shelf::textures().into_iter().find(|(n, _)| n == name).ok_or_else(|| bad(cmd, format!("no texture \"{name}\"")))?;
    let file = path.to_string_lossy().to_string();
    let bytes = read_file(&file)?;
    crate::file_cmds::place_bytes(s, &file, bytes, None, &json!({}))
}

fn new(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "library.new";
    let name = checked(cmd, str_param(p, "name", cmd)?)?;
    let dir = root(s)?.join(&name);
    if dir.exists() {
        return Err(bad(cmd, format!("there is already a library \"{name}\"")));
    }
    std::fs::create_dir_all(&dir).map_err(|e| io(&dir, &e))?;
    Ok(json!({"library": name}))
}

/// The selected layers in a document of their own, cropped to what they hold.
fn layers_document(s: &Session, cmd: &str) -> Result<(Document, String)> {
    let st = s.active().ok_or(EngineError::NoDocument)?;
    let src = st.doc.clone();
    if !copy::layered(src.mode) {
        return Err(EngineError::Other(format!("layers of a {:?} document can't go to a library", src.mode)));
    }
    let ids: Vec<LayerId> = crate::layer_multi_cmds::top_level(&src, &st.selected_layers());
    let layers: Vec<_> = ids.iter().filter_map(|id| src.layer(*id)).collect();
    let name = layers.first().ok_or_else(|| bad(cmd, "no layer is selected"))?.name.clone();
    let bounds = layers.iter().filter_map(|l| crate::layer_multi_cmds::layer_bounds(l)).fold(Rect::EMPTY, |a, b| a.union(&b));
    let bounds = if bounds.is_empty() { src.bounds() } else { bounds };
    let mut doc = Document::new(name.clone(), Size { width: bounds.width(), height: bounds.height() }, src.mode, src.depth);
    doc.icc_profile = src.icc_profile.clone();
    doc.resolution_dpi = src.resolution_dpi;
    doc.text_styles.clone_from(&src.text_styles);
    doc.patterns.clone_from(&src.patterns);
    doc.global_light = src.global_light;
    // A Background arrives as an ordinary layer, as it does in another document.
    doc.layers = layers
        .into_iter()
        .map(|l| {
            let mut l = l.duplicate();
            if src.is_background(l.id) || l.locks != Default::default() {
                l.locks = Default::default();
            }
            l
        })
        .collect();
    let dest = doc.clone();
    copy::translate_copies(&mut doc, &dest, -bounds.x0, -bounds.y0);
    Ok((doc, name))
}

/// The bytes of the item `kind` made from the session, its own name and its file extension.
fn content(s: &Session, kind: &str, p: &Value, cmd: &str) -> Result<(Vec<u8>, String, String)> {
    Ok(match kind {
        "color" => {
            let c = crate::commands::color_param(cmd, p, "color", s.tools.foreground)?;
            let hex = c.map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8);
            let name = format!("{:02X}{:02X}{:02X}", hex[0], hex[1], hex[2]);
            (json!({"rgba": c.map(|v| v.clamp(0.0, 1.0))}).to_string().into_bytes(), name, "color".into())
        }
        "pattern" => {
            let key = str_param(p, "pattern", cmd)?;
            let pat = crate::pattern_cmds::resolve(s, key).ok_or_else(|| bad(cmd, format!("no pattern \"{key}\"")))?;
            let name = pat.name.clone();
            (photal_io::pattern_map::write_pat(&[pat]).map_err(EngineError::Other)?, name, "pat".into())
        }
        "image" => {
            let path = str_param(p, "path", cmd)?;
            let file = file_name(path);
            let (stem, ext) = file.rsplit_once('.').ok_or_else(|| bad(cmd, "the picture's file has no extension"))?;
            if Kind::of(ext) != Some(Kind::Image) {
                return Err(bad(cmd, format!("`.{ext}` is not a picture")));
            }
            (read_file(path)?, stem.to_string(), ext.to_ascii_lowercase())
        }
        "layer" => {
            let (doc, name) = layers_document(s, cmd)?;
            let bytes = photal_format::save_to_bytes(&doc, &Default::default()).map_err(|e| EngineError::Other(e.to_string()))?;
            (bytes, name, "pcraft".into())
        }
        other => return Err(bad(cmd, format!("`kind` is color, pattern, image or layer, not \"{other}\""))),
    })
}

/// A name of its own for a new item: a taken one gets a number, so nothing is written over.
fn free_name(dir: &Path, name: &str) -> String {
    let taken: std::collections::HashSet<String> = items(dir).into_iter().map(|(n, ..)| n.to_lowercase()).collect();
    let numbered = (2..).map(|i| format!("{name} {i}"));
    std::iter::once(name.to_string()).chain(numbered).find(|n| !taken.contains(&n.to_lowercase())).unwrap_or_else(|| name.to_string())
}

fn add(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "library.add";
    let dir = library(s, p, cmd)?;
    let kind = str_param(p, "kind", cmd)?;
    let (bytes, own, ext) = content(s, kind, p, cmd)?;
    let name = match p.get("name").and_then(Value::as_str).filter(|n| !n.trim().is_empty()) {
        Some(n) => checked(cmd, n)?,
        // The item's own name may hold what a file name can't.
        None => {
            let safe: String = own.chars().map(|c| if c.is_control() || FORBIDDEN.contains(c) { '-' } else { c }).take(MAX_NAME).collect();
            checked(cmd, safe.trim_matches(['.', ' '])).unwrap_or_else(|_| kind.to_string())
        }
    };
    let name = free_name(&dir, &name);
    let path = dir.join(format!("{name}.{ext}"));
    write_file(&path.to_string_lossy(), &bytes)?;
    Ok(json!({"item": name, "kind": kind, "path": path.to_string_lossy()}))
}

/// Puts a copy of the layers of `file` in the active document, centred on its canvas.
fn place_layers(s: &mut Session, name: &str, file: &str) -> Result<Value> {
    let dest = s.active().ok_or(EngineError::NoDocument)?.doc.clone();
    if !copy::layered(dest.mode) {
        return Err(EngineError::Other(format!("layers can't be placed in a {:?} document", dest.mode)));
    }
    let mut from = photal_format::load_from_bytes(&read_file(file)?).map_err(|e| EngineError::Other(format!("{file}: {e}")))?;
    from.layers = from.layers.iter().map(photal_doc::Layer::duplicate).collect();
    let (dx, dy) = ((dest.size.width as i32 - from.size.width as i32) / 2, (dest.size.height as i32 - from.size.height as i32) / 2);
    copy::adapt_copies(s, &mut from, &dest)?;
    copy::translate_copies(&mut from, &dest, dx, dy);
    let patterns: Vec<_> = from.patterns.iter().filter(|p| !dest.patterns.iter().any(|d| d.id == p.id)).cloned().collect();
    let styles = std::mem::take(&mut from.text_styles);
    let new = s.edit(&format!("Place {name}"), |doc, active| {
        doc.patterns.extend(patterns);
        copy::land_text_styles(doc, styles);
        let (mut above, mut place, mut new) = (*active, crate::layer_place::Place::AutoEditable, Vec::new());
        for l in from.layers {
            let id = crate::layer_place::insert_new(doc, above, l, place);
            place = crate::layer_place::Place::Above;
            above = Some(id);
            new.push(id);
        }
        *active = above;
        crate::layer_multi_cmds::check_group_depth(doc, "Place")?;
        Ok(new)
    })?;
    let last = new.last().copied();
    crate::layer_multi_cmds::reselect(s, new.clone(), last);
    Ok(json!({"layers": new.iter().map(|l| l.0).collect::<Vec<_>>()}))
}

fn place(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "library.place";
    if let Some(set) = own(s, p) {
        return place_own(s, set, p, cmd);
    }
    let (name, kind, path) = item(&library(s, p, cmd)?, p, cmd)?;
    let linked = p.get("linked").and_then(Value::as_bool).unwrap_or(false);
    let file = path.to_string_lossy().to_string();
    match kind {
        Kind::Color | Kind::Pattern if linked => Err(bad(cmd, "only a picture or layers can be linked")),
        Kind::Color => {
            let c = read_color(&path).ok_or_else(|| EngineError::Other(format!("{file} holds no colour")))?;
            s.tools.foreground = c.map(|v| v as f32);
            Ok(json!({"foreground": c}))
        }
        Kind::Pattern => {
            let ids: Vec<String> = photal_io::pattern_map::read_pat(&read_file(&file)?)
                .map_err(EngineError::Other)?
                .into_iter()
                .map(|pat| {
                    let id = pat.id.clone();
                    s.patterns.upsert(pat);
                    id
                })
                .collect();
            Ok(json!({"patterns": ids}))
        }
        Kind::Layer if !linked => place_layers(s, &name, &file),
        Kind::Layer | Kind::Image => {
            s.active().ok_or(EngineError::NoDocument)?;
            let bytes = read_file(&file)?;
            crate::file_cmds::place_bytes(s, &file, bytes, linked.then(|| file.clone()), &json!({}))
        }
    }
}

fn rename(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "library.rename";
    let dir = library(s, p, cmd)?;
    let name = checked(cmd, str_param(p, "name", cmd)?)?;
    let (from, to) = if p.get("item").is_some_and(|v| !v.is_null()) {
        let (_, _, path) = item(&dir, p, cmd)?;
        let ext = path.extension().and_then(|e| e.to_str()).unwrap_or_default().to_string();
        let to = dir.join(format!("{name}.{ext}"));
        (path, to)
    } else {
        let to = dir.with_file_name(&name);
        (dir, to)
    };
    // A change of letter case alone is the same file on Windows.
    if to.exists() && to.to_string_lossy().to_lowercase() != from.to_string_lossy().to_lowercase() {
        return Err(bad(cmd, format!("\"{name}\" is taken")));
    }
    std::fs::rename(&from, &to).map_err(|e| io(&from, &e))?;
    Ok(json!({"name": name}))
}

fn remove(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "library.remove";
    let dir = library(s, p, cmd)?;
    if p.get("item").is_some_and(|v| !v.is_null()) {
        let (name, _, path) = item(&dir, p, cmd)?;
        std::fs::remove_file(&path).map_err(|e| io(&path, &e))?;
        return Ok(json!({"removed": name}));
    }
    // Only an empty library goes: `remove_dir` refuses a folder that holds anything.
    std::fs::remove_dir(&dir).map_err(|_| EngineError::Other("a library is removed once it is empty".into()))?;
    Ok(json!({"removed": dir.file_name().and_then(|n| n.to_str())}))
}

pub fn specs() -> Vec<CommandSpec> {
    let spec = |id, label, params, run| CommandSpec { id, label, menu: &[], shortcut: None, params, enabled: always, run, journal: false };
    vec![
        spec(
            "library.list",
            "Libraries",
            r##"{} → {folder, libraries:[{name, items:[{name, kind:"color|pattern|image|layer", path, color?}], readOnly?, icons? (how many; library.search finds them), weights?}]} (IbnKabed build)"##,
            list,
        ),
        spec(
            "library.search",
            "Search the Icons",
            r##"{"library":"Phosphor|Tabler","query":str? (English or Arabic; none: all),"weight":str?,"limit":int=200 (at most 1000)} → {items:[{name, weight, item (for library.place)}], found} (IbnKabed build)"##,
            search,
        ),
        spec("library.new", "New Library", r##"{"name":str}"##, new),
        spec(
            "library.add",
            "Add to Library",
            r##"{"library":str,"kind":"color|pattern|image|layer","name":str?,"color":"#rrggbb"?=foreground,"pattern":id|name? (kind pattern),"path":str? (kind image: the picture's file)} → {item, kind, path} (kind layer: the selected layers)"##,
            add,
        ),
        spec(
            "library.place",
            "Use from Library",
            r##"{"library":str,"item":str,"kind":str? (when two items share the name),"linked":bool=false (a picture or layers as a linked smart object)}"##,
            place,
        ),
        spec("library.rename", "Rename in Library", r##"{"library":str,"item":str? (default: the library itself),"kind":str?,"name":str}"##, rename),
        spec("library.remove", "Remove from Library", r##"{"library":str,"item":str? (default: the library itself, once empty),"kind":str?}"##, remove),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session() -> (Session, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        let mut s = Session::new();
        s.libraries = Some(dir.path().join("Libraries"));
        s.execute("library.new", json!({"name": "هوية"})).unwrap();
        s.execute("file.new", json!({"width": 80, "height": 60})).unwrap();
        (s, dir)
    }

    fn names(s: &mut Session) -> Vec<(String, String)> {
        let v = s.execute("library.list", json!({})).unwrap();
        let items = v["libraries"][0]["items"].as_array().unwrap().clone();
        items.iter().map(|i| (i["name"].as_str().unwrap().into(), i["kind"].as_str().unwrap().into())).collect()
    }

    /// A 20 × 10 red box at (5, 5) on a layer of its own.
    fn boxed(s: &mut Session, name: &str) {
        s.execute("layer.new.layer", json!({"name": name})).unwrap();
        s.edit("box", |doc, active| {
            let surface = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
            surface.fill_rect(Rect::from_xywh(5, 5, 20, 10), &[1.0, 0.0, 0.0, 1.0]);
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn a_colour_goes_in_and_comes_back() {
        let (mut s, _dir) = session();
        s.execute("library.add", json!({"library": "هوية", "kind": "color", "color": "#3366cc"})).unwrap();
        s.execute("library.add", json!({"library": "هوية", "kind": "color", "color": "#3366cc"})).unwrap();
        assert_eq!(names(&mut s), [("3366CC".into(), "color".into()), ("3366CC 2".into(), "color".into())], "nothing is written over");
        s.execute("library.place", json!({"library": "هوية", "item": "3366CC"})).unwrap();
        assert!((s.tools.foreground[2] - 0.8).abs() < 1e-3, "{:?}", s.tools.foreground);
        assert!(s.execute("library.place", json!({"library": "هوية", "item": "3366CC", "linked": true})).is_err());
    }

    #[test]
    fn layers_are_placed_as_copies_or_linked() {
        let (mut s, _dir) = session();
        boxed(&mut s, "Logo: main");
        s.execute("library.add", json!({"library": "هوية", "kind": "layer"})).unwrap();
        assert_eq!(names(&mut s), [("Logo- main".into(), "layer".into())]);
        s.execute("file.new", json!({"width": 40, "height": 30})).unwrap();
        s.execute("library.place", json!({"library": "هوية", "item": "Logo- main"})).unwrap();
        let doc = s.active().unwrap().doc.clone();
        let placed = doc.layers.last().unwrap();
        assert_eq!(placed.name, "Logo: main");
        assert_eq!(placed.surface().unwrap().content_bounds(), Rect::from_xywh(10, 10, 20, 10), "centred");
        s.execute("library.place", json!({"library": "هوية", "item": "Logo- main", "linked": true})).unwrap();
        let doc = s.active().unwrap().doc.clone();
        assert!(
            matches!(&doc.layers.last().unwrap().content, photal_doc::LayerContent::Smart(sm) if matches!(sm.source, photal_doc::SmartSource::Linked { .. }))
        );
    }

    #[test]
    fn a_picture_and_a_pattern_go_in() {
        let (mut s, dir) = session();
        let img = photal_codecs::Image::from_u8(8, 8, photal_codecs::ChannelLayout::Rgba, vec![200; 256]).unwrap();
        let file = dir.path().join("photo.PNG");
        std::fs::write(&file, photal_codecs::encode(&img, photal_codecs::Format::Png, &Default::default()).unwrap()).unwrap();
        s.execute("library.add", json!({"library": "هوية", "kind": "image", "path": file.to_string_lossy()})).unwrap();
        let n = s.active().unwrap().doc.layers.len();
        s.execute("library.place", json!({"library": "هوية", "item": "photo"})).unwrap();
        assert_eq!(s.active().unwrap().doc.layers.len(), n + 1);
        s.execute("edit.definePattern", json!({"name": "Dots"})).unwrap();
        s.execute("library.add", json!({"library": "هوية", "kind": "pattern", "pattern": "Dots"})).unwrap();
        s.execute("pattern.delete", json!({"pattern": "Dots"})).unwrap();
        s.execute("library.place", json!({"library": "هوية", "item": "Dots"})).unwrap();
        assert!(s.patterns.items.iter().any(|p| p.name == "Dots"));
        assert!(s.execute("library.add", json!({"library": "هوية", "kind": "image", "path": "a.txt"})).is_err());
    }

    #[test]
    fn names_stay_inside_the_folder() {
        let (mut s, dir) = session();
        for name in ["", "..", "../x", "a/b", "a\\b", "C:x", "nul", "COM1", "x."] {
            assert!(s.execute("library.new", json!({"name": name})).is_err(), "{name:?}");
        }
        std::fs::write(dir.path().join("secret.color"), "{}").unwrap();
        assert!(s.execute("library.remove", json!({"library": "هوية", "item": "../../secret"})).is_err());
        assert!(dir.path().join("secret.color").exists());
        assert!(Session::new().execute("library.list", json!({})).is_err(), "no folder");
    }

    #[test]
    fn items_are_renamed_and_removed_and_a_full_library_stays() {
        let (mut s, _dir) = session();
        s.execute("library.add", json!({"library": "هوية", "kind": "color", "name": "A"})).unwrap();
        s.execute("library.add", json!({"library": "هوية", "kind": "color", "name": "B"})).unwrap();
        assert!(s.execute("library.rename", json!({"library": "هوية", "item": "A", "name": "B"})).is_err(), "taken");
        s.execute("library.rename", json!({"library": "هوية", "item": "A", "name": "Main"})).unwrap();
        s.execute("library.rename", json!({"library": "هوية", "name": "Brand"})).unwrap();
        assert!(s.execute("library.remove", json!({"library": "Brand"})).is_err(), "it holds items");
        assert_eq!(names(&mut s).len(), 2);
        for item in ["B", "Main"] {
            s.execute("library.remove", json!({"library": "Brand", "item": item})).unwrap();
        }
        s.execute("library.remove", json!({"library": "Brand"})).unwrap();
        let left = s.execute("library.list", json!({})).unwrap();
        assert!(left["libraries"].as_array().unwrap().iter().all(|l| l["readOnly"] == true));
    }

    #[test]
    fn what_comes_with_photal_is_searched_placed_and_never_changed() {
        let (mut s, _dir) = session();
        let v = s.execute("library.list", json!({})).unwrap();
        // The icons are fetched, not in Git: a copy without them just lists fewer libraries.
        if !v["libraries"].as_array().unwrap().iter().any(|l| l["name"] == "Phosphor") {
            return;
        }
        let r = s.execute("library.search", json!({"library": "Phosphor", "query": "بريد", "weight": "duotone", "limit": 5})).unwrap();
        assert!(r["found"].as_u64().unwrap() >= r["items"].as_array().unwrap().len() as u64 && r["items"][0]["weight"] == "duotone", "{r}");
        let n = s.active().unwrap().doc.layers.len();
        s.execute("library.place", json!({"library": "Phosphor", "item": r["items"][0]["item"]})).unwrap();
        assert_eq!(s.active().unwrap().doc.layers.len(), n + 1);
        for cmd in ["library.remove", "library.rename", "library.add"] {
            let e = s.execute(cmd, json!({"library": "Phosphor", "item": "x", "name": "y", "kind": "color"})).unwrap_err();
            assert!(e.to_string().contains("read-only"), "{cmd}: {e}");
        }
    }
}
