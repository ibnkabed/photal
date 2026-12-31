//! IbnKabed build: `photal-cli design`, a poster, cover, thumbnail, card, slide or store shot from a
//! JSON spec: laid out, drawn as live layers, looked over, and saved flat and editable. Reference: `docs/guide/design.md`.

use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};

use clap::Args;
use photal_automation::{Headless, files};
use photal_engine::ibnkabed_shelf as shelf;
use photal_io::ExportOptions;
use serde_json::{Value, json};

use crate::error::{CliError, Result};
use crate::ibnkabed_pixels as px;

mod build;
mod check;
mod finish;
mod layout;
mod ready;
mod spec;
mod text;

use layout::{Layout, Placed, Type};
use spec::{Dir, Element, Kind, Spec, Text};
use text::{Prepared, Setter, Shaped};

const HELP: &str = r##"THE SPEC
  {
    "size": "portrait",                       a preset (--list sizes) or [width, height] in pixels
    "direction": "rtl",                       where "start" is, and which way rows run (default ltr)
    "margin": 70,                             the safe area (default 5% of the short side)
    "theme": {
      "font": "Cairo",                        or a list: each letter takes the first family that has it
      "colors": {"accent": "#ffb347", "text": "#ffffff"},
      "text": {"title": {"weight": 800, "fit": [60, 180], "lineHeight": 1.25}}
    },
    "background": {"image": "photo.jpg", "focus": "bottom", "scrim": {"linear": ["#00000000", "#000000cc"]}},
    "elements": [
      {"type": "text", "style": "title", "text": ["قصة ", {"text": "نجاح", "color": "$accent"}],
       "at": "top", "width": "fill", "maxLines": 2},
      {"type": "group", "layout": "row", "gap": 24, "padding": [20, 36], "fill": "#ffffff22", "radius": "full",
       "at": "bottom-right", "elements": [
         {"type": "icon", "src": "star.svg", "size": 40, "color": "$accent"},
         {"type": "text", "text": "ابدأ الآن", "size": 40, "weight": 700}]}
    ],
    "variants": [{"name": "story", "size": "story", "elements": {"title": {"maxLines": 3}}}]
  }

  Elements   text, image, icon (SVG), shape, group (a flex row or column, nested as deep as needed)
  Place      "at": top-left ... center ... bottom-right, with "offset": [x, y]; or "box": [x, y, w, h];
             inside a group the group places it ("width"/"height": "fill" or "grow" share what is left)
  Lengths    120, "8%", "24pt", "10mm"    Colours  "#rrggbb", "#rrggbbaa", "$name", "$name/60" (60% opacity)
  Icons      a shape's "path": "M... Z" draws any outline; "finish": "satin", "card", "gold", "inset"... makes it look made
             (`photal-cli guide icons` is the way every icon is made)
  Gradients  {"linear": ["#a", "#b"], "angle": 180} or {"radial": [...], "center": [50, 40]}, wherever a fill goes

A mistake in the spec names its JSON path and what is allowed there. One JSON line is printed: the files, each element's
box, chosen size and lines, and "issues" (overflow, canvas, contrast, overlap, margin, upscale, font, glyph, small).
Look at the picture too (--preview makes a small one). Full reference with examples: `photal-cli guide design`"##;

/// A design (poster, cover, card, social post, thumbnail, slide) from a JSON spec: laid out, checked, saved editable and flat (IbnKabed build)
#[derive(Args)]
#[command(after_long_help = HELP, after_help = "`design --help` shows the spec by example; `photal-cli guide design` prints the full reference")]
pub(crate) struct DesignArgs {
    /// The design, a JSON file (its own folder is where its relative paths start)
    #[arg(long, required_unless_present_any = ["list", "template", "find_icon"])]
    pub(crate) spec: Option<PathBuf>,
    /// Start from a ready template (`--list templates`) instead of a spec
    #[arg(long, value_name = "NAME", conflicts_with = "spec")]
    pub(crate) template: Option<String>,
    /// With --template: `slot=value`; repeat for more. `accent=#c2410c` changes its colour, an empty value leaves a part out
    #[arg(long, value_name = "SLOT=VALUE")]
    pub(crate) set: Vec<String>,
    /// With --template: the language of its layout and examples
    #[arg(long, value_parser = ["en", "ar"], default_value = "en")]
    pub(crate) lang: String,
    /// With --template: write the filled spec, to work on from there
    #[arg(long, value_name = "FILE")]
    pub(crate) spec_out: Option<PathBuf>,
    /// Find icons by a word, English or Arabic, and draw them with --out or --preview (`""` for all)
    #[arg(long, value_name = "WORDS")]
    pub(crate) find_icon: Option<String>,
    /// With --find-icon: only this weight (thin, light, regular, bold, fill, duotone; outline, filled)
    #[arg(long)]
    pub(crate) weight: Option<String>,
    /// The picture to write: PNG, JPEG, WebP, SVG (vectors), PDF, TIFF by its extension. Variants add `-name`
    #[arg(long)]
    pub(crate) out: Option<PathBuf>,
    /// Also save the design with its layers: `.psd` or `.pcraft`. Variants add `-name`
    #[arg(long)]
    pub(crate) save: Option<PathBuf>,
    /// Also write a small copy to look at (PNG or JPEG, long side 800)
    #[arg(long)]
    pub(crate) preview: Option<PathBuf>,
    /// Fail (exit 1) when the checker finds an issue; the files are still written
    #[arg(long)]
    pub(crate) check: bool,
    /// Make only this variant (`main` is the design itself); repeat for more
    #[arg(long)]
    pub(crate) only: Vec<String>,
    /// Print what a spec can name instead: sizes, shapes, fonts (with whether each has Arabic), templates, textures (with --out, a sheet to look at)
    #[arg(long, value_parser = ["sizes", "shapes", "fonts", "templates", "textures"])]
    pub(crate) list: Option<String>,
    /// Type in an SVG: outlines (the default, the same everywhere) or live (editable text, needs its font)
    #[arg(long, value_name = "outline|live", value_parser = ["outline", "live"])]
    pub(crate) svg_text: Option<String>,
    /// Leave out of an SVG the effects that could only be pictures: a clean vector mark
    #[arg(long)]
    pub(crate) svg_flat: bool,
}

impl DesignArgs {
    /// Nothing asked yet, for a caller of our own.
    pub(crate) fn empty() -> Self {
        Self {
            spec: None,
            template: None,
            set: Vec::new(),
            lang: "en".into(),
            spec_out: None,
            find_icon: None,
            weight: None,
            out: None,
            save: None,
            preview: None,
            check: false,
            only: Vec::new(),
            list: None,
            svg_text: None,
            svg_flat: false,
        }
    }
}

fn err(m: impl Into<String>) -> CliError {
    CliError::Other(m.into())
}

/// The engine's own custom shapes, by name.
fn presets(h: &mut Headless) -> Result<Vec<String>> {
    let r = h.command_run("shape.presets.list", json!({})).map_err(|source| CliError::Command { id: "shape.presets.list".into(), source })?;
    let groups = r["groups"].as_array().cloned().unwrap_or_default();
    Ok(groups.iter().flat_map(|g| g["shapes"].as_array().cloned().unwrap_or_default()).filter_map(|s| s["name"].as_str().map(str::to_string)).collect())
}

fn list(what: &str, out: &mut dyn Write) -> Result {
    let v = match what {
        "sizes" => Value::Object(spec::SIZES.iter().map(|s| (s.0.to_string(), json!({"size": [s.1, s.2], "ppi": s.3, "minText": s.4}))).collect()),
        "shapes" => json!({"shapes": spec::SHAPES, "presets": presets(&mut Headless::trusted_local())?}),
        _ => {
            let mut engine = photal_text::shared().lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            let (mut arabic, mut latin) = (Vec::new(), Vec::new());
            for f in engine.fonts.families() {
                let has = engine.fonts.charmap(&f, 400, false);
                if has.contains(&'ع') {
                    arabic.push(f)
                } else if has.contains(&'A') {
                    latin.push(f)
                }
            }
            json!({"arabic_and_latin": arabic, "latin_only": latin})
        }
    };
    writeln!(out, "{v}")?;
    Ok(())
}

/// A picture's size as the engine will place it.
fn measure(path: &Path) -> std::result::Result<[f64; 2], String> {
    let o = files::open(path).map_err(|e| e.to_string())?;
    Ok([f64::from(o.document.size.width), f64::from(o.document.size.height)])
}

struct Typing<'a, 'e> {
    setter: Setter<'e>,
    texts: &'a BTreeMap<usize, Prepared>,
}

impl Type for Typing<'_, '_> {
    fn shape(&mut self, id: usize, t: &Text, width: f64, height: Option<f64>) -> Shaped {
        match self.texts.get(&id) {
            Some(p) => self.setter.shape(t, p, width, height),
            None => Shaped { size: 1.0, text: String::new(), lines: 0, width: 0.0, height: 0.0, baseline: 0.0, leading: 1.0, overflow: false },
        }
    }
}

/// Each text with the direction it takes from what holds it.
fn texts<'s>(list: &'s [Element], own: Option<Dir>, out: &mut Vec<(&'s Element, &'s Text, Option<Dir>)>) {
    for e in list {
        let dir = e.dir.or(own);
        match &e.kind {
            Kind::Text(t) => out.push((e, t, dir)),
            Kind::Group(g) => texts(&g.children, dir, out),
            _ => {}
        }
    }
}

fn arrange(s: &Spec) -> (BTreeMap<usize, Prepared>, BTreeMap<usize, Placed>) {
    let mut engine = photal_text::shared().lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let mut setter = Setter::new(&mut engine);
    let mut all = Vec::new();
    texts(&s.elements, None, &mut all);
    let ready: BTreeMap<usize, Prepared> = all.into_iter().map(|(e, t, dir)| (e.id, setter.prepare(t, e.dir, dir.unwrap_or(s.dir)))).collect();
    let mut typing = Typing { setter, texts: &ready };
    let mut l = Layout { kind: &mut typing, out: BTreeMap::new() };
    l.spec(s);
    let placed = l.out;
    (ready, placed)
}

/// `poster.png` and `story` make `poster-story.png`.
fn named(path: &Path, variant: &str) -> PathBuf {
    if variant.is_empty() {
        return path.to_path_buf();
    }
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    let ext = path.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
    path.with_file_name(format!("{stem}-{variant}{ext}"))
}

/// Writes the design, and tells what the file could not hold as it is.
fn write(h: &Headless, path: &Path, a: &DesignArgs) -> Result<Vec<String>> {
    let st = h.session.active().ok_or_else(|| err("the design was not made"))?;
    if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(dir)?;
    }
    let svg = photal_io::SvgOptions { live_text: a.svg_text.as_deref() == Some("live"), flat: a.svg_flat };
    let told = files::save(&st.doc, path, None, &ExportOptions { svg, ..Default::default() }, None)?;
    Ok(if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("svg")) { told } else { Vec::new() })
}

fn one(s: &Spec, name: &str, a: &DesignArgs, folder: &crate::ibnkabed_pixels::Folder) -> Result<Value> {
    let (ready, placed) = arrange(s);
    let mut h = Headless::trusted_local();
    let mut b = build::Builder { h: &mut h, spec: s, placed: &placed, texts: &ready, drawn: build::Drawn::default(), folder, textures: BTreeMap::new() };
    b.all()?;
    let drawn = b.drawn;
    let side = s.size[0].max(s.size[1]) as u32;
    let flat = px::decode_rgba(&h.render_png(None, side)?)?;
    let mut written = serde_json::Map::new();
    let mut notes: Vec<String> = Vec::new();
    for (key, path) in [("out", &a.out), ("save", &a.save)] {
        if let Some(p) = path {
            let p = named(p, name);
            notes.extend(write(&h, &p, a)?);
            written.insert(key.into(), json!(p.display().to_string()));
        }
    }
    if let Some(p) = &a.preview {
        let p = named(p, name);
        let k = (800.0 / f64::from(flat.width().max(flat.height()))).min(1.0);
        let small = |v: u32| (f64::from(v) * k).round().max(1.0) as u32;
        px::save(&image::imageops::resize(&flat, small(flat.width()), small(flat.height()), image::imageops::FilterType::Lanczos3), &p)?;
        written.insert("preview".into(), json!(p.display().to_string()));
    }
    let doc = &h.session.active().ok_or_else(|| err("the design was not made"))?.doc;
    let (issues, inks) = check::Checker { spec: s, placed: &placed, texts: &ready, drawn: &drawn, doc, image: &flat }.all();
    let whole = |r: [f64; 4]| r.map(|v| v.round() as i64);
    let elements: Vec<Value> = s
        .all()
        .iter()
        .filter_map(|e| {
            let p = placed.get(&e.id)?;
            let mut v = json!({"name": e.name, "type": e.type_name(), "box": whole([p.rect.x, p.rect.y, p.rect.w, p.rect.h])});
            if let Some(t) = &p.shaped {
                v["size"] = json!(check::round1(t.size));
                v["lines"] = json!(t.lines);
                if let Some(b) = inks.get(&e.id) {
                    v["ink"] = json!(whole([b[0], b[1], b[2] - b[0], b[3] - b[1]]));
                }
            }
            Some(v)
        })
        .collect();
    Ok(
        json!({"name": if name.is_empty() { "main" } else { name }, "size": whole([s.size[0], s.size[1], 0.0, 0.0])[..2], "files": written, "elements": elements, "issues": issues, "notes": notes}),
    )
}

pub(crate) fn design(a: &DesignArgs, out: &mut dyn Write) -> Result {
    if let Some(words) = &a.find_icon {
        return find_icon(words, a, out);
    }
    match a.list.as_deref() {
        Some("templates") => return list_templates(a, out),
        Some("textures") => return list_textures(a, out),
        Some(what) => return list(what, out),
        None => {}
    }
    if let Some(name) = &a.template {
        return from_template(name, a, out);
    }
    let file = a.spec.as_ref().ok_or_else(|| err("--spec is missing"))?;
    let raw = std::fs::read_to_string(file).map_err(|e| err(format!("could not read {}: {e}", file.display())))?;
    let v: Value = serde_json::from_str(raw.trim_start_matches('\u{feff}')).map_err(|e| err(format!("{}: not valid JSON: {e}", file.display())))?;
    let base = file.parent().filter(|p| !p.as_os_str().is_empty()).map_or_else(|| PathBuf::from("."), Path::to_path_buf);
    let made = make(&v, &base, &file.display().to_string(), a)?;
    told(&made, a, out)
}

/// The answer, and the failure `--check` asks for.
fn told(made: &[Value], a: &DesignArgs, out: &mut dyn Write) -> Result {
    let issues: usize = made.iter().map(|m| m["issues"].as_array().map_or(0, Vec::len)).sum();
    writeln!(out, "{}", json!({"ok": issues == 0, "issues": issues, "designs": made}))?;
    if a.check && issues > 0 {
        return Err(err(format!("--check found {issues} issue(s): see \"issues\" in the output")));
    }
    Ok(())
}

fn from_template(name: &str, a: &DesignArgs, out: &mut dyn Write) -> Result {
    let Some(t) = shelf::template(name) else {
        let known = shelf::TEMPLATES.iter().map(|t| t.0);
        let hint = spec::nearest(name, known.clone()).map(|n| format!(" (did you mean \"{n}\"?)")).unwrap_or_default();
        return Err(err(format!("no template \"{name}\"{hint}: {}", known.collect::<Vec<_>>().join(", "))));
    };
    let here = std::env::current_dir()?;
    let v = ready::filled(&t.map_err(err)?, &a.lang, &a.set, &here).map_err(|list| err(list.join("\n")))?;
    if let Some(p) = &a.spec_out {
        std::fs::write(p, serde_json::to_string_pretty(&v).map_err(|e| err(e.to_string()))?)?;
        if a.out.is_none() && a.save.is_none() && a.preview.is_none() && !a.check {
            writeln!(out, "{}", json!({"ok": true, "spec": p.display().to_string()}))?;
            return Ok(());
        }
    }
    let made = make(&v, &here, &format!("the template {name}"), a)?;
    told(&made, a, out)
}

fn list_templates(a: &DesignArgs, out: &mut dyn Write) -> Result {
    let mut all = Vec::new();
    for (name, _) in shelf::TEMPLATES {
        if let Some(Ok(t)) = shelf::template(name) {
            all.push(ready::about(name, &t));
        }
    }
    let mut said = json!({"templates": all});
    if let Some(file) = a.out.as_ref().or(a.preview.as_ref()) {
        said["sheet"] = json!(template_sheet(a, file)?);
    }
    writeln!(out, "{said}")?;
    Ok(())
}

/// Every template with its own examples, small, on one sheet.
fn template_sheet(a: &DesignArgs, file: &Path) -> Result<String> {
    let folder = crate::ibnkabed_pixels::Folder::new()?;
    let here = std::env::current_dir()?;
    let mut small = Vec::new();
    for (name, _) in shelf::TEMPLATES {
        let Some(Ok(t)) = shelf::template(name) else { continue };
        let v = ready::filled(&t, &a.lang, &a.set, &here).map_err(|list| err(list.join("\n")))?;
        let p = folder.path(&format!("{name}.png"));
        let one = DesignArgs { preview: Some(p.clone()), only: vec!["main".into()], ..DesignArgs::empty() };
        make(&v, &here, name, &one)?;
        small.push((*name, p));
    }
    let (across, cell) = (6usize, 300u32);
    let rows = small.len().div_ceil(across) as u32;
    let mut sheet = image::RgbaImage::from_pixel(across as u32 * (cell + 20) + 20, rows * (cell + 20) + 20, image::Rgba([225, 228, 232, 255]));
    for (i, (_, p)) in small.iter().enumerate() {
        let pic = px::open_rgba(p)?;
        let k = (f64::from(cell) / f64::from(pic.width().max(pic.height()))).min(1.0);
        let side = |v: u32| (f64::from(v) * k).round().max(1.0) as u32;
        let pic = image::imageops::resize(&pic, side(pic.width()), side(pic.height()), image::imageops::FilterType::Lanczos3);
        let (x, y) = ((i % across) as u32 * (cell + 20) + 20 + (cell - pic.width()) / 2, (i / across) as u32 * (cell + 20) + 20 + (cell - pic.height()) / 2);
        image::imageops::overlay(&mut sheet, &pic, i64::from(x), i64::from(y));
    }
    px::save(&sheet, file)?;
    Ok(file.display().to_string())
}

fn list_textures(a: &DesignArgs, out: &mut dyn Write) -> Result {
    let names: Vec<String> = shelf::textures().into_iter().map(|t| t.0).collect();
    if a.out.is_some() || a.preview.is_some() {
        make(&ready::texture_sheet(&names), Path::new("."), "the textures", a)?;
    }
    writeln!(out, "{}", json!({"textures": names}))?;
    Ok(())
}

fn find_icon(words: &str, a: &DesignArgs, out: &mut dyn Write) -> Result {
    if shelf::sets().is_empty() {
        return Err(err("the icons are not on this machine (install Photal again)"));
    }
    let found = shelf::search(words, None, a.weight.as_deref());
    let shown = &found[..found.len().min(ready::SHEET)];
    if !shown.is_empty() && (a.out.is_some() || a.preview.is_some()) {
        make(&ready::icon_sheet(shown), Path::new("."), "the icons", a)?;
    }
    let names: Vec<String> = found.iter().take(200).map(shelf::Icon::src).collect();
    writeln!(out, "{}", json!({"found": found.len(), "listed": names.len(), "drawn": shown.len(), "icons": names}))?;
    Ok(())
}

/// Reads and draws a spec and its variants, with the files `a` asks for. `from` names it in a mistake.
fn make(v: &Value, base: &Path, from: &str, a: &DesignArgs) -> Result<Vec<Value>> {
    if a.out.is_none() && a.save.is_none() && a.preview.is_none() && !a.check {
        return Err(err("nothing to make: give --out, --save, --preview or --check"));
    }
    if let Some(p) = a.save.as_ref().filter(|p| !p.extension().is_some_and(|e| ["psd", "psb", "pcraft"].iter().any(|k| e.eq_ignore_ascii_case(k)))) {
        return Err(err(format!("--save {}: layers are kept in .psd or .pcraft", p.display())));
    }
    let base = std::path::absolute(base).unwrap_or_else(|_| base.to_path_buf());
    let refuse = |list: Vec<String>| err(format!("{} mistake(s) in {from}\n  {}", list.len(), list.join("\n  ")));
    let mut all = spec::expand(v).map_err(refuse)?;
    if !a.only.is_empty() {
        let known: Vec<String> = all.iter().map(|(n, _)| if n.is_empty() { "main".into() } else { n.clone() }).collect();
        if let Some(bad) = a.only.iter().find(|o| !known.contains(o)) {
            return Err(err(format!("--only {bad}: the designs here are {}", known.join(", "))));
        }
        all.retain(|(n, _)| a.only.iter().any(|o| o == n || (n.is_empty() && o == "main")));
    }
    let shapes = presets(&mut Headless::trusted_local())?;
    // Every design is read before the first is drawn, so a mistake costs nothing.
    let mut specs = Vec::new();
    let mut mistakes: Vec<String> = Vec::new();
    let folder = crate::ibnkabed_pixels::Folder::new()?;
    for (name, v) in &mut all {
        let mut wrong = Vec::new();
        ready::icons(v, "", &folder, &mut wrong);
        let read = if wrong.is_empty() { spec::read(v, &base, &measure, &shapes) } else { Err(wrong) };
        match read {
            Ok(s) => specs.push((name, s)),
            Err(list) => {
                // What is wrong in the design itself is wrong in all its variants: said once.
                let fresh: Vec<String> = list.into_iter().filter(|m| !mistakes.contains(m)).collect();
                mistakes.extend(fresh.into_iter().map(|m| if name.is_empty() { m } else { format!("(variant {name}) {m}") }));
            }
        }
    }
    if !mistakes.is_empty() {
        return Err(refuse(mistakes));
    }
    specs.iter().map(|(name, s)| one(s, name, a, &folder)).collect()
}

#[cfg(test)]
mod tests;
