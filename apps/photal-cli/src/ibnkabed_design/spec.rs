//! IbnKabed build: the `design` spec. JSON in, a checked [`Spec`] out; every mistake is reported
//! at once, with its JSON path and what is allowed there, because the reader is a model that will correct its file.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use photal_doc::vector::{Knot, Path as Outlines, PathOp, Subpath};
use serde_json::{Map, Value};

use super::finish::{FINISHES, is_metal};

/// Canvas presets: name, width, height, ppi, smallest readable text in pixels.
pub(super) const SIZES: &[(&str, f64, f64, f64, f64)] = &[
    ("youtube-thumbnail", 1280.0, 720.0, 72.0, 40.0),
    ("youtube-banner", 2560.0, 1440.0, 72.0, 32.0),
    ("story", 1080.0, 1920.0, 72.0, 28.0),
    ("post", 1080.0, 1080.0, 72.0, 26.0),
    ("portrait", 1080.0, 1350.0, 72.0, 26.0),
    ("landscape", 1920.0, 1080.0, 72.0, 24.0),
    ("slide", 1920.0, 1080.0, 72.0, 24.0),
    ("og", 1200.0, 630.0, 72.0, 24.0),
    ("x-post", 1600.0, 900.0, 72.0, 28.0),
    ("cover", 1600.0, 2400.0, 72.0, 32.0),
    ("a4", 2480.0, 3508.0, 300.0, 29.0),
    ("a4-landscape", 3508.0, 2480.0, 300.0, 29.0),
    ("a3", 3508.0, 4961.0, 300.0, 38.0),
    ("card", 1050.0, 600.0, 300.0, 25.0),
    ("app-icon", 1024.0, 1024.0, 72.0, 80.0),
    ("app-store-iphone", 1290.0, 2796.0, 72.0, 36.0),
    ("app-store-ipad", 2048.0, 2732.0, 72.0, 36.0),
    ("play-store-phone", 1080.0, 1920.0, 72.0, 30.0),
    ("play-feature", 1024.0, 500.0, 72.0, 26.0),
];

const BLENDS: &[&str] = &[
    "normal",
    "multiply",
    "screen",
    "overlay",
    "soft-light",
    "hard-light",
    "darken",
    "lighten",
    "color-dodge",
    "color-burn",
    "linear-dodge",
    "linear-burn",
    "difference",
    "exclusion",
    "hue",
    "saturation",
    "color",
    "luminosity",
];
pub(super) const SHAPES: &[&str] = &["rect", "ellipse", "circle", "line", "triangle", "polygon", "star"];
const ANCHORS: &[(&str, i8, i8)] = &[
    ("top-left", -1, -1),
    ("top", 0, -1),
    ("top-right", 1, -1),
    ("left", -1, 0),
    ("center", 0, 0),
    ("right", 1, 0),
    ("bottom-left", -1, 1),
    ("bottom", 0, 1),
    ("bottom-right", 1, 1),
];
pub(super) const ISSUES: &[&str] = &["overflow", "canvas", "contrast", "overlap", "margin", "upscale", "font", "glyph", "small"];

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Len {
    Px(f64),
    Pct(f64),
}

impl Len {
    pub(super) fn of(self, base: f64) -> f64 {
        match self {
            Self::Px(v) => v,
            Self::Pct(p) => base * p / 100.0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Dim {
    Len(Len),
    Fill,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Dir {
    Rtl,
    Ltr,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Align {
    Start,
    Center,
    End,
    Left,
    Right,
    Stretch,
    Baseline,
}

impl Align {
    /// -1 left, 0 centre, 1 right.
    pub(super) fn physical(self, dir: Dir) -> i8 {
        let start = if dir == Dir::Rtl { 1 } else { -1 };
        match self {
            Self::Center => 0,
            Self::Left => -1,
            Self::Right => 1,
            Self::End => -start,
            Self::Start | Self::Stretch | Self::Baseline => start,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Justify {
    Start,
    Center,
    End,
    Between,
    Around,
    Evenly,
}

pub(super) type Rgba = [f64; 4];

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Gradient {
    pub(super) radial: bool,
    pub(super) stops: Vec<(f64, Rgba)>,
    /// Photoshop's angle (0 to the right, 90 up).
    pub(super) angle: f64,
    /// Radial: the centre in percent of the box, and the size in percent of reaching the nearest edge.
    pub(super) center: [f64; 2],
    pub(super) scale: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub(super) enum Paint {
    Solid(Rgba),
    Gradient(Gradient),
}

impl Paint {
    /// The least opaque point of the paint.
    pub(super) fn min_alpha(&self) -> f64 {
        match self {
            Self::Solid(c) => c[3],
            Self::Gradient(g) => g.stops.iter().map(|s| s.1[3]).fold(1.0, f64::min),
        }
    }
}

#[derive(Clone, Debug)]
pub(super) struct Shadow {
    pub(super) x: f64,
    pub(super) y: f64,
    pub(super) blur: f64,
    pub(super) spread: f64,
    pub(super) color: Rgba,
    pub(super) opacity: f64,
}

#[derive(Clone, Debug)]
pub(super) struct Stroke {
    pub(super) width: f64,
    pub(super) color: Rgba,
    pub(super) position: &'static str,
    /// Round ends and corners.
    pub(super) round: bool,
}

#[derive(Clone, Debug)]
pub(super) struct Bevel {
    pub(super) size: f64,
    pub(super) depth: f64,
    pub(super) soften: f64,
    pub(super) highlight: Rgba,
    pub(super) shade: Rgba,
}

/// What gives a layer its body (IbnKabed build, 2026-12-26); `finish.rs` turns it into layer styles.
#[derive(Clone, Debug, Default)]
pub(super) struct Fx {
    /// A material's name, and how deep it is (1 = as designed).
    pub(super) finish: Option<(&'static str, f64)>,
    /// `"shadow": false`: the finish drops none.
    pub(super) no_shadow: bool,
    pub(super) rim: Option<(Rgba, f64)>,
    pub(super) bevel: Option<Bevel>,
    pub(super) inner_shadow: Option<Shadow>,
    pub(super) inner_glow: Option<Shadow>,
    /// Light around it (a text keeps its own in [`Text::glow`]).
    pub(super) glow: Option<Shadow>,
}

/// A free outline from SVG path data, in the engine's own form.
#[derive(Clone, Debug)]
pub(super) struct Outline {
    pub(super) path: photal_doc::vector::Path,
    /// left, top, width, height
    pub(super) bounds: [f64; 4],
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Size {
    Fixed(f64),
    Fit(f64, f64),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Wrap {
    Balance,
    Greedy,
    None,
}

#[derive(Clone, Debug)]
pub(super) struct Highlight {
    pub(super) color: Rgba,
    pub(super) padding: [f64; 2],
    pub(super) radius: f64,
}

#[derive(Clone, Debug)]
pub(super) struct Run {
    pub(super) text: String,
    pub(super) fonts: Option<Vec<String>>,
    pub(super) weight: Option<u16>,
    pub(super) italic: Option<bool>,
    pub(super) color: Option<Rgba>,
    pub(super) scale: f64,
    pub(super) tracking: Option<f64>,
    pub(super) underline: bool,
    pub(super) strike: bool,
    pub(super) highlight: Option<Highlight>,
}

#[derive(Clone, Debug)]
pub(super) struct Text {
    pub(super) runs: Vec<Run>,
    pub(super) fonts: Vec<String>,
    pub(super) weight: u16,
    pub(super) italic: bool,
    pub(super) size: Size,
    pub(super) line_height: Option<f64>,
    /// 1/1000 em, never put on Arabic.
    pub(super) tracking: f64,
    pub(super) align: Option<Align>,
    pub(super) valign: i8,
    pub(super) max_lines: Option<usize>,
    pub(super) wrap: Wrap,
    pub(super) fill: Paint,
    pub(super) highlight: Option<Highlight>,
    pub(super) glow: Option<Shadow>,
}

#[derive(Clone, Debug)]
pub(super) struct Picture {
    pub(super) src: PathBuf,
    /// The file's own size.
    pub(super) natural: [f64; 2],
    pub(super) vector: bool,
    pub(super) contain: bool,
    pub(super) focus: [f64; 2],
    pub(super) radius: [Len; 4],
    pub(super) mask: Option<Shape>,
    pub(super) tint: Option<Rgba>,
    pub(super) blur: f64,
    pub(super) overlay: Option<Paint>,
}

#[derive(Clone, Debug)]
pub(super) struct Shape {
    pub(super) kind: String,
    pub(super) sides: u64,
    pub(super) ratio: f64,
    pub(super) outline: Option<Outline>,
}

#[derive(Clone, Debug)]
pub(super) struct ShapeBox {
    pub(super) shape: Shape,
    pub(super) fill: Option<Paint>,
    pub(super) radius: [Len; 4],
    pub(super) blur: f64,
}

#[derive(Clone, Debug)]
pub(super) struct Group {
    pub(super) row: bool,
    pub(super) gap: f64,
    /// top, right, bottom, left
    pub(super) padding: [f64; 4],
    pub(super) align: Align,
    pub(super) justify: Justify,
    pub(super) fill: Option<Paint>,
    pub(super) radius: [Len; 4],
    pub(super) clip: bool,
    pub(super) children: Vec<Element>,
}

#[derive(Clone, Debug)]
pub(super) enum Kind {
    Text(Text),
    Picture(Picture),
    Shape(ShapeBox),
    Group(Group),
}

#[derive(Clone, Debug, PartialEq)]
pub(super) enum Pos {
    Box([Len; 4]),
    Anchor { h: i8, v: i8, offset: [Len; 2], bleed: bool },
}

#[derive(Clone, Debug)]
pub(super) struct Element {
    /// Its place in painting order, over the whole spec.
    pub(super) id: usize,
    pub(super) path: String,
    pub(super) name: String,
    pub(super) kind: Kind,
    pub(super) pos: Option<Pos>,
    pub(super) width: Option<Dim>,
    pub(super) height: Option<Dim>,
    pub(super) grow: f64,
    pub(super) opacity: f64,
    pub(super) blend: Option<String>,
    pub(super) rotate: f64,
    pub(super) dir: Option<Dir>,
    pub(super) shadow: Option<Shadow>,
    pub(super) stroke: Option<Stroke>,
    pub(super) fx: Fx,
    /// Seen only where the element right under it is.
    pub(super) clipped: bool,
    pub(super) texture: Option<Texture>,
    pub(super) allow: Vec<String>,
}

impl Element {
    pub(super) fn type_name(&self) -> &'static str {
        match &self.kind {
            Kind::Text(_) => "text",
            Kind::Picture(_) => "image",
            Kind::Shape(_) => "shape",
            Kind::Group(_) => "group",
        }
    }

    /// This element and everything inside it, in painting order.
    pub(super) fn walk<'a>(&'a self, out: &mut Vec<&'a Element>) {
        out.push(self);
        if let Kind::Group(g) = &self.kind {
            g.children.iter().for_each(|c| c.walk(out));
        }
    }
}

#[derive(Clone, Debug)]
pub(super) struct Background {
    pub(super) color: Rgba,
    pub(super) gradient: Option<Gradient>,
    pub(super) picture: Option<Picture>,
    pub(super) scrim: Option<Paint>,
    pub(super) texture: Option<Texture>,
}

#[derive(Clone, Debug)]
pub(super) struct Spec {
    pub(super) size: [f64; 2],
    pub(super) dpi: f64,
    pub(super) min_text: f64,
    pub(super) dir: Dir,
    /// top, right, bottom, left
    pub(super) margin: [f64; 4],
    pub(super) background: Background,
    /// Where the light of every finish comes from, in degrees: 90 is above, 135 the upper left.
    pub(super) light: f64,
    pub(super) elements: Vec<Element>,
}

impl Spec {
    pub(super) fn all(&self) -> Vec<&Element> {
        let mut v = Vec::new();
        self.elements.iter().for_each(|e| e.walk(&mut v));
        v
    }
}

// ---------------------------------------------------------------- reading

/// A seamless texture over a background, a shape or a group's box.
#[derive(Clone, Debug)]
pub(super) struct Texture {
    pub(super) name: String,
    pub(super) src: PathBuf,
    /// Percent of the tile's own size.
    pub(super) scale: f64,
    pub(super) opacity: f64,
    pub(super) blend: Option<String>,
    pub(super) tint: Option<Rgba>,
}

/// The closest of `known` to what was written, when it is close enough to be a slip.
pub(super) fn nearest<'a>(word: &str, known: impl IntoIterator<Item = &'a str>) -> Option<&'a str> {
    let norm = |s: &str| s.to_lowercase().replace([' ', '_', '-'], "");
    let w: Vec<char> = norm(word).chars().collect();
    let distance = |k: &str| {
        let k: Vec<char> = norm(k).chars().collect();
        let mut row: Vec<usize> = (0..=k.len()).collect();
        for (i, a) in w.iter().enumerate() {
            let mut prev = row[0];
            row[0] = i + 1;
            for (j, b) in k.iter().enumerate() {
                let cost = prev + usize::from(a != b);
                prev = row[j + 1];
                row[j + 1] = cost.min(prev + 1).min(row[j] + 1);
            }
        }
        row[k.len()]
    };
    known.into_iter().map(|k| (distance(k), k)).min_by_key(|(d, _)| *d).filter(|(d, _)| *d <= 1 + w.len() / 4).map(|(_, k)| k)
}

/// SVG path data as the engine's knots, with the box its curves fill.
fn outline_of(data: &str) -> Result<Outline, String> {
    use kurbo::{PathEl, Shape as _};
    let made = kurbo::BezPath::from_svg(data).map_err(|e| e.to_string())?;
    let mut subs: Vec<Subpath> = Vec::new();
    for el in made.elements() {
        if let PathEl::MoveTo(p) = el {
            // Holes: every part belongs to the first, as SVG fills them together.
            let op = if subs.is_empty() { PathOp::Combine } else { PathOp::Join };
            subs.push(Subpath { closed: false, knots: vec![Knot::corner(p.x, p.y)], op });
            continue;
        }
        let Some(s) = subs.last_mut() else { return Err("it must start with M".into()) };
        let Some(last) = s.knots.last_mut() else { continue };
        let from = kurbo::Point::new(last.anchor.x, last.anchor.y);
        let (a, b, p) = match el {
            PathEl::LineTo(p) => (from, *p, *p),
            PathEl::QuadTo(c, p) => (from + (*c - from) * (2.0 / 3.0), *p + (*c - *p) * (2.0 / 3.0), *p),
            PathEl::CurveTo(a, b, p) => (*a, *b, *p),
            PathEl::ClosePath => {
                s.closed = true;
                // A last point on the first one is the same knot.
                if let (Some(first), Some(end), true) = (s.knots.first().cloned(), s.knots.last().cloned(), s.knots.len() > 2)
                    && (first.anchor.x - end.anchor.x).hypot(first.anchor.y - end.anchor.y) < 1e-6
                {
                    s.knots.pop();
                    if let Some(k) = s.knots.first_mut() {
                        k.in_ctrl = end.in_ctrl;
                    }
                }
                continue;
            }
            PathEl::MoveTo(_) => continue,
        };
        (last.out_ctrl.x, last.out_ctrl.y) = (a.x, a.y);
        let mut k = Knot::corner(p.x, p.y);
        (k.in_ctrl.x, k.in_ctrl.y) = (b.x, b.y);
        s.knots.push(k);
    }
    subs.retain(|s| s.knots.len() > 1);
    let b = made.bounding_box();
    if subs.is_empty() || !b.is_finite() {
        return Err("it draws nothing".into());
    }
    Ok(Outline { path: Outlines::new(subs), bounds: [b.x0, b.y0, b.width().max(0.01), b.height().max(0.01)] })
}

fn shown(v: &Value) -> String {
    let s = v.to_string();
    if s.chars().count() > 60 { s.chars().take(57).collect::<String>() + "..." } else { s }
}

/// One JSON object being read: it remembers every key asked for, so that what is left over is an unknown key.
struct Obj<'a> {
    map: &'a Map<String, Value>,
    path: String,
    asked: RefCell<Vec<&'static str>>,
}

impl<'a> Obj<'a> {
    fn new(map: &'a Map<String, Value>, path: &str) -> Self {
        Self { map, path: path.to_string(), asked: RefCell::new(Vec::new()) }
    }

    fn get(&self, key: &'static str) -> Option<&'a Value> {
        self.asked.borrow_mut().push(key);
        self.map.get(key).filter(|v| !v.is_null())
    }

    fn at(&self, key: &str) -> String {
        if self.path.is_empty() { key.to_string() } else { format!("{}.{key}", self.path) }
    }
}

/// What the whole reading shares: the mistakes found, the theme and the canvas.
pub(super) struct Reader {
    errors: Vec<String>,
    colors: BTreeMap<String, Rgba>,
    styles: BTreeMap<String, Map<String, Value>>,
    fonts: Vec<String>,
    base: PathBuf,
    short: f64,
    dpi: f64,
    next: usize,
    sizes: BTreeMap<PathBuf, Option<[f64; 2]>>,
}

type Measure<'m> = &'m dyn Fn(&Path) -> Result<[f64; 2], String>;

pub(super) fn hex(s: &str) -> Option<Rgba> {
    let h = s.strip_prefix('#')?;
    if !h.is_ascii() {
        return None;
    }
    let long: String = if h.len() == 3 || h.len() == 4 { h.chars().flat_map(|c| [c, c]).collect() } else { h.to_string() };
    if long.len() != 6 && long.len() != 8 {
        return None;
    }
    let part = |i: usize| long.get(i..i + 2).and_then(|p| u8::from_str_radix(p, 16).ok()).map(|v| f64::from(v) / 255.0);
    Some([part(0)?, part(2)?, part(4)?, if long.len() == 8 { part(6)? } else { 1.0 }])
}

/// A free outline without a place of its own stays where its numbers put it, and its line runs along it with round ends.
fn place_outline(o: &Obj, g: &Outline, pos: &mut Option<Pos>, stroke: Option<&mut Stroke>) {
    if !["at", "box", "width", "height", "offset"].iter().any(|k| o.map.contains_key(*k)) {
        *pos = Some(Pos::Box(g.bounds.map(Len::Px)));
    }
    if let Some(s) = stroke {
        let own = |k: &str| o.map.get("stroke").is_some_and(|v| v.get(k).is_some());
        s.round |= !own("ends");
        if !own("position") {
            s.position = "center";
        }
    }
}

impl Reader {
    fn fail(&mut self, path: &str, message: impl std::fmt::Display) {
        let line = format!("{path}: {message}");
        if !self.errors.contains(&line) {
            self.errors.push(line);
        }
    }

    fn wrong(&mut self, path: &str, v: &Value, wanted: &str) {
        self.fail(path, format!("{} is not {wanted}", shown(v)));
    }

    /// Reports the keys nobody asked for.
    fn finish(&mut self, o: &Obj) {
        let mut asked = o.asked.borrow().clone();
        asked.dedup();
        for key in o.map.keys() {
            if !asked.contains(&key.as_str()) {
                let hint = nearest(key, asked.iter().copied()).map(|k| format!("did you mean \"{k}\"? ")).unwrap_or_default();
                self.fail(&o.at(key), format!("unknown key; {hint}allowed here: {}", asked.join(", ")));
            }
        }
    }

    fn object<'a>(&mut self, v: &'a Value, path: &str) -> Option<Obj<'a>> {
        match v.as_object() {
            Some(m) => Some(Obj::new(m, path)),
            None => {
                self.wrong(path, v, "an object {...}");
                None
            }
        }
    }

    fn num(&mut self, o: &Obj, key: &'static str, lo: f64, hi: f64) -> Option<f64> {
        let v = o.get(key)?;
        match v.as_f64() {
            Some(n) if n >= lo && n <= hi => Some(n),
            _ => {
                self.wrong(&o.at(key), v, &format!("a number from {lo} to {hi}"));
                None
            }
        }
    }

    fn flag(&mut self, o: &Obj, key: &'static str) -> Option<bool> {
        let v = o.get(key)?;
        if v.as_bool().is_none() {
            self.wrong(&o.at(key), v, "true or false");
        }
        v.as_bool()
    }

    fn string<'a>(&mut self, o: &Obj<'a>, key: &'static str) -> Option<&'a str> {
        let v = o.get(key)?;
        if v.as_str().is_none() {
            self.wrong(&o.at(key), v, "a string");
        }
        v.as_str()
    }

    fn choice(&mut self, o: &Obj, key: &'static str, allowed: &[&'static str]) -> Option<&'static str> {
        let v = o.get(key)?;
        let found = v.as_str().and_then(|s| allowed.iter().find(|a| **a == s).copied());
        if found.is_none() {
            let hint = v.as_str().and_then(|s| nearest(s, allowed.iter().copied())).map(|k| format!(" (did you mean \"{k}\"?)")).unwrap_or_default();
            self.wrong(&o.at(key), v, &format!("one of {}{hint}", allowed.join(", ")));
        }
        found
    }

    /// `120`, `"120px"`, `"8%"`, `"24pt"`, `"10mm"`.
    fn length(&mut self, v: &Value, path: &str) -> Option<Len> {
        let read = |s: &str| -> Option<Len> {
            let s = s.trim();
            let cut = s.find(|c: char| !(c.is_ascii_digit() || matches!(c, '.' | '-' | '+'))).unwrap_or(s.len());
            let n = s[..cut].parse::<f64>().ok().filter(|n| n.is_finite())?;
            match s[cut..].trim() {
                "" | "px" => Some(Len::Px(n)),
                "%" => Some(Len::Pct(n)),
                "pt" => Some(Len::Px(n * self.dpi / 72.0)),
                "mm" => Some(Len::Px(n * self.dpi / 25.4)),
                _ => None,
            }
        };
        let got = match v {
            Value::Number(n) => n.as_f64().map(Len::Px),
            Value::String(s) => read(s),
            _ => None,
        };
        if got.is_none() {
            self.wrong(path, v, "a length: 120 (pixels), \"8%\", \"24pt\" or \"10mm\"");
        }
        got
    }

    /// A length whose percent is of the canvas's short side.
    fn px(&mut self, o: &Obj, key: &'static str) -> Option<f64> {
        let v = o.get(key)?;
        let short = self.short;
        self.length(v, &o.at(key)).map(|l| l.of(short))
    }

    fn px_at_least(&mut self, o: &Obj, key: &'static str, least: f64) -> Option<f64> {
        let n = self.px(o, key)?;
        if n < least {
            self.fail(&o.at(key), format!("must be at least {least}"));
            return None;
        }
        Some(n)
    }

    fn dim(&mut self, o: &Obj, key: &'static str) -> Option<Dim> {
        let v = o.get(key)?;
        if v.as_str() == Some("fill") {
            return Some(Dim::Fill);
        }
        let l = self.length(v, &format!("{} (or \"fill\")", o.at(key)))?;
        if matches!(l, Len::Px(n) | Len::Pct(n) if n <= 0.0) {
            self.fail(&o.at(key), "must be more than 0");
            return None;
        }
        Some(Dim::Len(l))
    }

    fn lengths<const N: usize>(&mut self, v: &Value, path: &str) -> Option<[Len; N]> {
        let Some(a) = v.as_array().filter(|a| a.len() == N) else {
            self.wrong(path, v, &format!("an array of {N} lengths"));
            return None;
        };
        let mut out = [Len::Px(0.0); N];
        for (i, x) in a.iter().enumerate() {
            out[i] = self.length(x, &format!("{path}[{i}]"))?;
        }
        Some(out)
    }

    /// One length for all four, `[vertical, horizontal]`, or `[top, right, bottom, left]`.
    fn sides(&mut self, o: &Obj, key: &'static str) -> Option<[f64; 4]> {
        let v = o.get(key)?;
        let (path, short) = (o.at(key), self.short);
        let four = match v.as_array().map(Vec::len) {
            Some(2) => self.lengths::<2>(v, &path).map(|[a, b]| [a, b, a, b]),
            Some(4) => self.lengths::<4>(v, &path),
            Some(_) => {
                self.wrong(&path, v, "one length, [vertical, horizontal] or [top, right, bottom, left]");
                None
            }
            None => self.length(v, &path).map(|l| [l; 4]),
        }?;
        Some(four.map(|l| l.of(short).max(0.0)))
    }

    /// A corner radius: a length, `"full"` (a pill or circle), or four, clockwise from the top left. Percent is of the element's short side.
    fn radius(&mut self, o: &Obj) -> [Len; 4] {
        let Some(v) = o.get("radius") else { return [Len::Px(0.0); 4] };
        let path = o.at("radius");
        if v.as_str() == Some("full") {
            return [Len::Pct(50.0); 4];
        }
        let got = if v.is_array() { self.lengths::<4>(v, &path) } else { self.length(v, &path).map(|l| [l; 4]) };
        got.unwrap_or([Len::Px(0.0); 4])
    }

    fn color(&mut self, v: &Value, path: &str) -> Option<Rgba> {
        let Some(s) = v.as_str() else {
            self.wrong(path, v, "a colour: \"#rrggbb\", \"#rrggbbaa\" or \"$name\" from theme.colors");
            return None;
        };
        if let Some(name) = s.strip_prefix('$') {
            // `$accent/60` is the theme's colour at 60 % opacity.
            let (name, part) = name.split_once('/').map_or((name, None), |(n, p)| (n, Some(p)));
            let share = match part.map(|p| p.trim_end_matches('%').parse::<f64>()) {
                None => 1.0,
                Some(Ok(p)) if (0.0..=100.0).contains(&p) => p / 100.0,
                Some(_) => {
                    self.fail(path, format!("\"{s}\": the opacity after / is a number from 0 to 100"));
                    return None;
                }
            };
            return match self.colors.get(name) {
                Some(c) => Some([c[0], c[1], c[2], c[3] * share]),
                None => {
                    let known: Vec<String> = self.colors.keys().map(|k| format!("${k}")).collect();
                    self.fail(
                        path,
                        format!("\"{s}\" is not in theme.colors, which has: {}", if known.is_empty() { "nothing".into() } else { known.join(", ") }),
                    );
                    None
                }
            };
        }
        let got = match s {
            "white" => Some([1.0; 4]),
            "black" => Some([0.0, 0.0, 0.0, 1.0]),
            "transparent" => Some([0.0; 4]),
            _ => hex(s),
        };
        if got.is_none() {
            self.wrong(path, v, "a colour: \"#rrggbb\", \"#rrggbbaa\", white, black, transparent or \"$name\" from theme.colors");
        }
        got
    }

    fn color_key(&mut self, o: &Obj, key: &'static str) -> Option<Rgba> {
        let v = o.get(key)?;
        self.color(v, &o.at(key))
    }

    /// The gradient keys of an object, when it has them.
    fn gradient(&mut self, o: &Obj) -> Option<Gradient> {
        let linear = o.get("linear");
        let radial = o.get("radial");
        let angle = self.num(o, "angle", -360.0, 360.0).unwrap_or(180.0);
        let center = o.get("center").and_then(|v| self.spot(v, &o.at("center"))).unwrap_or([0.5, 0.5]);
        let scale = self.num(o, "scale", 1.0, 1000.0).unwrap_or(100.0);
        let (list, is_radial) = match (linear, radial) {
            (Some(l), None) => (l, false),
            (None, Some(r)) => (r, true),
            (Some(_), Some(_)) => {
                self.fail(&o.path, "has both \"linear\" and \"radial\": keep one");
                return None;
            }
            _ => return None,
        };
        let path = o.at(if is_radial { "radial" } else { "linear" });
        let Some(items) = list.as_array().filter(|a| a.len() >= 2) else {
            self.wrong(&path, list, "a list of two or more stops: [\"#000\", \"#fff\"] or [[0, \"#000\"], [100, \"#fff\"]] (percent)");
            return None;
        };
        let mut stops = Vec::new();
        for (i, item) in items.iter().enumerate() {
            let here = format!("{path}[{i}]");
            let (at, c) = match item.as_array() {
                Some(pair) if pair.len() == 2 => match pair[0].as_f64().filter(|p| (0.0..=100.0).contains(p)) {
                    Some(p) => (p / 100.0, &pair[1]),
                    None => {
                        self.wrong(&here, &pair[0], "a position from 0 to 100");
                        continue;
                    }
                },
                _ => (i as f64 / (items.len() - 1) as f64, item),
            };
            if let Some(c) = self.color(c, &here) {
                stops.push((at, c));
            }
        }
        stops.sort_by(|a, b| a.0.total_cmp(&b.0));
        // A stop of no opacity takes its neighbour's colour, so a fade to "transparent" does not pass through grey.
        for i in 0..stops.len() {
            if stops[i].1[3] == 0.0
                && let Some(n) = [i.wrapping_sub(1), i + 1].into_iter().filter_map(|j| stops.get(j)).find(|s| s.1[3] > 0.0).map(|s| s.1)
            {
                stops[i].1 = [n[0], n[1], n[2], 0.0];
            }
        }
        // CSS counts clockwise from up; the engine counts the other way from the right.
        Some(Gradient { radial: is_radial, stops, angle: 90.0 - angle, center, scale })
    }

    fn paint(&mut self, v: &Value, path: &str) -> Option<Paint> {
        if v.is_object() {
            let o = self.object(v, path)?;
            let g = self.gradient(&o);
            if g.is_none() && !o.map.contains_key("linear") && !o.map.contains_key("radial") {
                self.fail(path, "a gradient needs \"linear\" or \"radial\", a list of colours");
            }
            self.finish(&o);
            return g.map(Paint::Gradient);
        }
        self.color(v, path).map(Paint::Solid)
    }

    fn paint_key(&mut self, o: &Obj, key: &'static str) -> Option<Paint> {
        let v = o.get(key)?;
        self.paint(v, &o.at(key))
    }

    /// A point in a picture or box: an anchor's name or `[x%, y%]`, as 0..1.
    fn spot(&mut self, v: &Value, path: &str) -> Option<[f64; 2]> {
        if let Some((_, h, y)) = v.as_str().and_then(|s| ANCHORS.iter().find(|a| a.0 == s)) {
            return Some([(f64::from(*h) + 1.0) / 2.0, (f64::from(*y) + 1.0) / 2.0]);
        }
        let read = |x: &Value| x.as_f64().or_else(|| x.as_str().and_then(|s| s.trim_end_matches('%').parse().ok())).filter(|n| (0.0..=100.0).contains(n));
        if let Some([x, y]) = v.as_array().map(Vec::as_slice)
            && let (Some(x), Some(y)) = (read(x), read(y))
        {
            return Some([x / 100.0, y / 100.0]);
        }
        self.wrong(path, v, "[x, y] in percent, like [50, 30], or a place like \"top\", \"center\", \"bottom-left\"");
        None
    }

    fn shadow(&mut self, o: &Obj, key: &'static str, glow: bool) -> Option<Shadow> {
        let v = o.get(key)?;
        let (path, s) = (o.at(key), self.short);
        let made = |y: f64, blur: f64, opacity: f64| Shadow { x: 0.0, y: s * y, blur: s * blur, spread: 0.0, color: [0.0, 0.0, 0.0, 1.0], opacity };
        let named = |n: &str| match n {
            "soft" => Some(made(0.008, 0.03, 20.0)),
            "medium" => Some(made(0.014, 0.045, 32.0)),
            "strong" => Some(made(0.022, 0.06, 50.0)),
            _ => None,
        };
        let plain = if glow { Shadow { color: [1.0; 4], ..made(0.0, 0.03, 75.0) } } else { made(0.014, 0.045, 32.0) };
        match v {
            Value::Bool(true) => Some(plain),
            Value::Bool(false) => None,
            Value::String(n) if !glow && named(n).is_some() => named(n),
            Value::Object(m) => {
                let o = Obj::new(m, &path);
                let got = Shadow {
                    x: if glow { 0.0 } else { self.px(&o, "x").unwrap_or(plain.x) },
                    y: if glow { 0.0 } else { self.px(&o, "y").unwrap_or(plain.y) },
                    blur: self.px_at_least(&o, "blur", 0.0).unwrap_or(plain.blur),
                    spread: self.num(&o, "spread", 0.0, 100.0).unwrap_or(0.0),
                    color: self.color_key(&o, "color").unwrap_or(plain.color),
                    opacity: self.num(&o, "opacity", 0.0, 100.0).unwrap_or(plain.opacity),
                };
                self.finish(&o);
                Some(got)
            }
            _ => {
                let names = if glow { "" } else { "\"soft\", \"medium\", \"strong\", " };
                let keys = if glow { "blur, spread, color, opacity" } else { "x, y, blur, spread, color, opacity" };
                self.wrong(&path, v, &format!("{names}true or an object with {keys}"));
                None
            }
        }
    }

    fn stroke(&mut self, o: &Obj, outside: bool) -> Option<Stroke> {
        let v = o.get("stroke")?;
        let o = self.object(v, &o.at("stroke"))?;
        let got = Stroke {
            width: self.px_at_least(&o, "width", 0.1).unwrap_or(2.0),
            color: self.color_key(&o, "color").unwrap_or([0.0, 0.0, 0.0, 1.0]),
            position: self.choice(&o, "position", &["inside", "center", "outside"]).unwrap_or(if outside { "outside" } else { "inside" }),
            round: self.choice(&o, "ends", &["square", "round"]) == Some("round"),
        };
        self.finish(&o);
        Some(got)
    }

    /// The keys that give an element a body: `finish` and its single parts.
    fn fx(&mut self, o: &Obj, text: bool) -> Fx {
        let mut fx = Fx { no_shadow: o.map.get("shadow").and_then(Value::as_bool) == Some(false), ..Fx::default() };
        let unit = self.short / 1024.0;
        if let Some(v) = o.get("finish") {
            let path = o.at("finish");
            let known = |s: &str| FINISHES.iter().find(|f| **f == s).copied();
            match v {
                Value::Object(m) => {
                    let p = Obj::new(m, &path);
                    let name = self.choice(&p, "name", FINISHES);
                    let depth = self.num(&p, "depth", 5.0, 400.0).unwrap_or(100.0) / 100.0;
                    if name.is_none() && !m.contains_key("name") {
                        self.fail(&path, format!("needs \"name\": one of {}", FINISHES.join(", ")));
                    }
                    self.finish(&p);
                    fx.finish = name.map(|n| (n, depth));
                }
                _ => match v.as_str().and_then(known) {
                    Some(n) => fx.finish = Some((n, 1.0)),
                    None => {
                        let hint =
                            v.as_str().and_then(|s| nearest(s, FINISHES.iter().copied())).map(|k| format!(" (did you mean \"{k}\"?)")).unwrap_or_default();
                        self.wrong(&path, v, &format!("one of {}{hint}, or {{\"name\", \"depth\"}} with the depth in percent", FINISHES.join(", ")));
                    }
                },
            }
        }
        if let Some(v) = o.get("rim") {
            let path = o.at("rim");
            fx.rim = if v.is_object() {
                self.object(v, &path).map(|p| {
                    let got = (self.color_key(&p, "color").unwrap_or([1.0; 4]), self.px_at_least(&p, "width", 0.2).unwrap_or(3.0 * unit));
                    self.finish(&p);
                    got
                })
            } else {
                self.color(v, &path).map(|c| (c, 3.0 * unit))
            };
        }
        if let Some(v) = o.get("bevel") {
            let path = o.at("bevel");
            let plain = Bevel { size: 9.0 * unit, depth: 70.0, soften: 4.0 * unit, highlight: [1.0, 1.0, 1.0, 0.6], shade: [0.0, 0.0, 0.0, 0.4] };
            fx.bevel = match v {
                Value::Bool(true) => Some(plain),
                Value::Bool(false) => None,
                _ => self.object(v, &path).map(|p| {
                    let got = Bevel {
                        size: self.px_at_least(&p, "size", 0.0).unwrap_or(plain.size).min(250.0),
                        depth: self.num(&p, "depth", 1.0, 1000.0).unwrap_or(plain.depth),
                        soften: self.px_at_least(&p, "soften", 0.0).unwrap_or(plain.soften).min(16.0),
                        highlight: self.color_key(&p, "highlight").unwrap_or(plain.highlight),
                        shade: self.color_key(&p, "shade").unwrap_or(plain.shade),
                    };
                    self.finish(&p);
                    got
                }),
            };
        }
        fx.inner_shadow = self.shadow(o, "innerShadow", false);
        fx.inner_glow = self.shadow(o, "innerGlow", true);
        if !text {
            fx.glow = self.shadow(o, "glow", true);
        }
        fx
    }

    /// A free outline: SVG path data, in the canvas's own pixels.
    fn outline(&mut self, v: &Value, path: &str) -> Option<Outline> {
        let Some(s) = v.as_str() else {
            self.wrong(path, v, "SVG path data in canvas pixels, like \"M100 100 H400 V300 Z\"");
            return None;
        };
        match outline_of(s) {
            Ok(o) => Some(o),
            Err(e) => {
                self.fail(path, format!("{} is not SVG path data: {e}", shown(v)));
                None
            }
        }
    }

    fn highlight(&mut self, o: &Obj, size: f64) -> Option<Highlight> {
        let v = o.get("highlight")?;
        let path = o.at("highlight");
        if !v.is_object() {
            return self.color(v, &path).map(|color| Highlight { color, padding: [size * 0.2, size * 0.14], radius: size * 0.12 });
        }
        let o = self.object(v, &path)?;
        let pad = self.sides(&o, "padding").map_or([size * 0.2, size * 0.14], |p| [p[0], p[1]]);
        let got = Highlight {
            color: self.color_key(&o, "color").unwrap_or([1.0, 0.85, 0.2, 1.0]),
            padding: pad,
            radius: self.px_at_least(&o, "radius", 0.0).unwrap_or(size * 0.12),
        };
        self.finish(&o);
        Some(got)
    }

    fn font_list(&mut self, o: &Obj) -> Option<Vec<String>> {
        let v = o.get("font")?;
        let list = match v {
            Value::String(s) => vec![s.clone()],
            Value::Array(a) => a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect(),
            _ => Vec::new(),
        };
        if list.is_empty() || v.as_array().is_some_and(|a| a.len() != list.len()) {
            self.wrong(&o.at("font"), v, "a family name, or a list like [\"Poppins\", \"Cairo\"] where each letter takes the first family that has it");
            return None;
        }
        Some(list)
    }

    fn weight(&mut self, o: &Obj) -> Option<u16> {
        const NAMES: &[(&str, u16)] = &[
            ("thin", 100),
            ("light", 300),
            ("regular", 400),
            ("normal", 400),
            ("medium", 500),
            ("semibold", 600),
            ("bold", 700),
            ("extrabold", 800),
            ("black", 900),
        ];
        let v = o.get("weight")?;
        let got = match v {
            Value::Number(n) => n.as_f64().filter(|n| (100.0..=1000.0).contains(n)).map(|n| n as u16),
            Value::String(s) => NAMES.iter().find(|(n, _)| n == s).map(|(_, w)| *w),
            _ => None,
        };
        if got.is_none() {
            self.wrong(&o.at("weight"), v, "a weight from 100 to 1000, or thin, light, regular, medium, semibold, bold, extrabold, black");
        }
        got
    }

    fn runs(&mut self, v: &Value, path: &str, size: f64) -> Vec<Run> {
        let plain = |t: &str| Run {
            text: t.to_string(),
            fonts: None,
            weight: None,
            italic: None,
            color: None,
            scale: 1.0,
            tracking: None,
            underline: false,
            strike: false,
            highlight: None,
        };
        match v {
            Value::String(s) => vec![plain(s)],
            Value::Array(items) => {
                let mut out = Vec::new();
                for (i, item) in items.iter().enumerate() {
                    let here = format!("{path}[{i}]");
                    if let Some(s) = item.as_str() {
                        out.push(plain(s));
                        continue;
                    }
                    let Some(o) = self.object(item, &here) else { continue };
                    let text = self.string(&o, "text");
                    if text.is_none() {
                        self.fail(&here, "a run needs \"text\"");
                    }
                    out.push(Run {
                        text: text.unwrap_or_default().to_string(),
                        fonts: self.font_list(&o),
                        weight: self.weight(&o),
                        italic: self.flag(&o, "italic"),
                        color: self.color_key(&o, "color"),
                        scale: self.num(&o, "scale", 10.0, 400.0).unwrap_or(100.0) / 100.0,
                        tracking: self.num(&o, "tracking", -200.0, 2000.0),
                        underline: self.flag(&o, "underline").unwrap_or(false),
                        strike: self.flag(&o, "strike").unwrap_or(false),
                        highlight: self.highlight(&o, size),
                    });
                    self.finish(&o);
                }
                out
            }
            _ => {
                self.wrong(path, v, "a string, or a list of strings and runs like {\"text\": \"...\", \"color\": \"$accent\"}");
                Vec::new()
            }
        }
    }

    /// The keys that make a text style; `None` for the size when neither the element nor its style gives one.
    fn text(&mut self, o: &Obj) -> Text {
        let size = match (self.px_at_least(o, "size", 1.0), o.get("fit")) {
            (size, None) => Size::Fixed(size.unwrap_or(self.short * 0.04)),
            (size, Some(v)) => {
                let path = o.at("fit");
                let most = size.unwrap_or(self.short * 0.25);
                match v {
                    Value::Bool(true) => Size::Fit((most * 0.3).max(1.0), most),
                    Value::Array(a) if a.len() == 2 => match self.lengths::<2>(v, &path).map(|l| l.map(|x| x.of(self.short))) {
                        Some([lo, hi]) if lo >= 1.0 && hi >= lo => Size::Fit(lo, hi),
                        Some(_) => {
                            self.wrong(&path, v, "[min, max] with 1 <= min <= max");
                            Size::Fixed(most)
                        }
                        None => Size::Fixed(most),
                    },
                    _ => {
                        self.wrong(&path, v, "[min, max] sizes, or true (then \"size\" is the largest)");
                        Size::Fixed(most)
                    }
                }
            }
        };
        let em = match size {
            Size::Fixed(s) | Size::Fit(_, s) => s,
        };
        let default_color = self.colors.get("text").copied().unwrap_or([0.07, 0.07, 0.07, 1.0]);
        let fonts = self.font_list(o).unwrap_or_else(|| self.fonts.clone());
        Text {
            runs: Vec::new(),
            fonts,
            weight: self.weight(o).unwrap_or(400),
            italic: self.flag(o, "italic").unwrap_or(false),
            size,
            line_height: self.num(o, "lineHeight", 0.5, 4.0),
            tracking: self.num(o, "tracking", -200.0, 2000.0).unwrap_or(0.0),
            align: self.align(o, "align", &["start", "center", "end", "left", "right"]),
            valign: match self.choice(o, "valign", &["top", "center", "bottom"]) {
                Some("top") => -1,
                Some("bottom") => 1,
                _ => 0,
            },
            max_lines: self.num(o, "maxLines", 1.0, 100.0).map(|n| n as usize),
            wrap: match self.choice(o, "wrap", &["balance", "greedy", "none"]) {
                Some("greedy") => Wrap::Greedy,
                Some("none") => Wrap::None,
                _ => Wrap::Balance,
            },
            fill: {
                let fill = self.paint_key(o, "color").unwrap_or(Paint::Solid(default_color));
                if matches!(&fill, Paint::Gradient(g) if g.center != [0.5, 0.5]) {
                    self.fail(&o.at("color"), "a gradient on text is centred on its letters: leave \"center\" out");
                }
                fill
            },
            highlight: self.highlight(o, em),
            glow: self.shadow(o, "glow", true),
        }
    }

    fn align(&mut self, o: &Obj, key: &'static str, allowed: &[&'static str]) -> Option<Align> {
        Some(match self.choice(o, key, allowed)? {
            "center" => Align::Center,
            "end" => Align::End,
            "left" => Align::Left,
            "right" => Align::Right,
            "stretch" => Align::Stretch,
            "baseline" => Align::Baseline,
            _ => Align::Start,
        })
    }

    fn texture(&mut self, o: &Obj) -> Option<Texture> {
        let v = o.get("texture")?;
        let path = o.at("texture");
        let named = Map::from_iter([("name".to_string(), v.clone())]);
        let t = if v.is_string() { Obj::new(&named, &path) } else { self.object(v, &path)? };
        let name = self.string(&t, "name").unwrap_or_default().to_string();
        let scale = self.num(&t, "scale", 1.0, 1000.0).unwrap_or(100.0);
        let opacity = self.num(&t, "opacity", 0.0, 100.0).unwrap_or(100.0) / 100.0;
        let blend = self.choice(&t, "blend", BLENDS).map(str::to_string);
        let tint = self.color_key(&t, "tint");
        self.finish(&t);
        let all = photal_engine::ibnkabed_shelf::textures();
        match all.iter().find(|(n, _)| *n == name) {
            Some((_, src)) => Some(Texture { name, src: src.clone(), scale, opacity, blend, tint }),
            None => {
                let hint = nearest(&name, all.iter().map(|(n, _)| n.as_str())).map(|n| format!(" (did you mean \"{n}\"?)")).unwrap_or_default();
                self.fail(&path, format!("no texture \"{name}\"{hint}: see `design --list textures`"));
                None
            }
        }
    }

    fn direction(&mut self, o: &Obj) -> Option<Dir> {
        self.choice(o, "direction", &["rtl", "ltr"]).map(|d| if d == "rtl" { Dir::Rtl } else { Dir::Ltr })
    }

    fn file(&mut self, name: &str, path: &str, measure: Measure) -> Option<(PathBuf, [f64; 2])> {
        let file = if Path::new(name).is_absolute() { PathBuf::from(name) } else { self.base.join(name) };
        if let Some(known) = self.sizes.get(&file) {
            return known.map(|s| (file, s));
        }
        let got = if file.is_file() { measure(&file) } else { Err("there is no such file".into()) };
        self.sizes.insert(file.clone(), got.as_ref().ok().copied());
        match got {
            Ok(size) => Some((file, size)),
            Err(e) => {
                self.fail(path, format!("{}: {e}", file.display()));
                None
            }
        }
    }

    fn shape_kind(&mut self, v: &Value, path: &str, sides: Option<f64>, ratio: Option<f64>, presets: &[String]) -> Option<Shape> {
        let s = v.as_str().unwrap_or_default();
        let known = SHAPES.iter().find(|k| **k == s).map(|k| (*k).to_string()).or_else(|| presets.iter().find(|p| p.eq_ignore_ascii_case(s)).cloned());
        if known.is_none() {
            let hint =
                nearest(s, SHAPES.iter().copied().chain(presets.iter().map(String::as_str))).map(|k| format!(" (did you mean \"{k}\"?)")).unwrap_or_default();
            self.wrong(path, v, &format!("one of {}, or a preset: {}{hint}", SHAPES.join(", "), presets.join(", ")));
        }
        known.map(|kind| Shape { kind, sides: sides.unwrap_or(5.0) as u64, ratio: ratio.unwrap_or(50.0) / 100.0, outline: None })
    }

    fn picture(&mut self, o: &Obj, src: Option<&str>, src_key: &str, measure: Measure, presets: &[String]) -> Option<Picture> {
        let contain = self.choice(o, "fit", &["cover", "contain"]) == Some("contain");
        let focus = o.get("focus").and_then(|v| self.spot(v, &o.at("focus"))).unwrap_or([0.5, 0.5]);
        let blur = self.px_at_least(o, "blur", 0.0).unwrap_or(0.0);
        let radius = self.radius(o);
        let mask = o.get("mask").and_then(|v| self.shape_kind(v, &o.at("mask"), None, None, presets));
        let tint = self.color_key(o, "tint");
        let overlay = self.paint_key(o, "overlay");
        let (src, natural) = self.file(src?, &o.at(src_key), measure)?;
        let vector = src.extension().is_some_and(|e| e.eq_ignore_ascii_case("svg"));
        Some(Picture { src, natural, vector, contain, focus, radius, mask, tint, blur, overlay })
    }

    /// The shape of a shape element: a named one, a free outline, or a plain box.
    fn shape_or_path(&mut self, o: &Obj, sides: Option<f64>, ratio: Option<f64>, presets: &[String]) -> Option<Shape> {
        let free = o.get("path").map(|v| self.outline(v, &o.at("path")));
        match (o.get("shape"), free) {
            (Some(_), Some(_)) => {
                self.fail(&o.at("path"), "goes without \"shape\": the path is the shape");
                None
            }
            (None, Some(got)) => got.map(|g| Shape { kind: "path".into(), sides: 5, ratio: 0.5, outline: Some(g) }),
            (Some(v), None) => self.shape_kind(v, &o.at("shape"), sides, ratio, presets),
            (None, None) => Some(Shape { kind: "rect".into(), sides: 5, ratio: 0.5, outline: None }),
        }
    }

    fn element(&mut self, v: &Value, path: &str, in_group: bool, measure: Measure, presets: &[String]) -> Option<Element> {
        const TYPES: &[&str] = &["text", "image", "icon", "shape", "group"];
        let raw = self.object(v, path)?;
        let guess = [("text", "text"), ("elements", "group"), ("src", "image"), ("shape", "shape"), ("path", "shape")]
            .iter()
            .find(|(k, _)| raw.map.contains_key(*k))
            .map(|(_, t)| *t);
        let kind = if raw.map.contains_key("type") { self.choice(&raw, "type", TYPES) } else { guess };
        let Some(kind) = kind else {
            if !raw.map.contains_key("type") {
                self.fail(path, format!("needs \"type\": one of {}", TYPES.join(", ")));
            }
            return None;
        };
        // A named text style goes under the element's own keys.
        let mut merged = raw.map.clone();
        if kind == "text"
            && let Some(style) = raw.map.get("style")
        {
            let name = style.as_str().unwrap_or_default().trim_start_matches('$');
            match self.styles.get(name) {
                Some(s) => {
                    for (k, v) in s {
                        merged.entry(k.clone()).or_insert_with(|| v.clone());
                    }
                    // A size of the element's own ends the style's fit.
                    if raw.map.contains_key("size") && !raw.map.contains_key("fit") {
                        merged.remove("fit");
                    }
                }
                None => {
                    let known: Vec<&str> = self.styles.keys().map(String::as_str).collect();
                    let known = if known.is_empty() { "nothing".to_string() } else { known.join(", ") };
                    self.fail(&format!("{path}.style"), format!("{} is not in theme.text, which has: {known}", shown(style)));
                }
            }
        }
        let id = self.next;
        self.next += 1;
        let o = Obj::new(&merged, path);
        o.get("type");
        let name = self.string(&o, "name").map(str::to_string);
        let mut pos = self.position(&o, in_group);
        let mut width = self.dim(&o, "width");
        let mut height = self.dim(&o, "height");
        let grow = self.num(&o, "grow", 0.0, 100.0).unwrap_or(0.0);
        let opacity = self.num(&o, "opacity", 0.0, 100.0).unwrap_or(100.0);
        let blend = self.choice(&o, "blend", BLENDS).map(str::to_string);
        let rotate = self.num(&o, "rotate", -360.0, 360.0).unwrap_or(0.0);
        let dir = self.direction(&o);
        let shadow = self.shadow(&o, "shadow", false);
        let mut stroke = self.stroke(&o, kind == "text");
        let fx = self.fx(&o, kind == "text");
        let clipped = self.flag(&o, "clipped").unwrap_or(false);
        let texture = if matches!(kind, "shape" | "group") { self.texture(&o) } else { None };
        let allow = self.allow(&o);
        let mut auto = format!("{kind} {}", id + 1);
        let kind = match kind {
            "text" => {
                o.get("style");
                let mut t = self.text(&o);
                let em = match t.size {
                    Size::Fixed(s) | Size::Fit(_, s) => s,
                };
                match o.get("text") {
                    Some(v) => t.runs = self.runs(v, &o.at("text"), em),
                    None => self.fail(path, "a text element needs \"text\""),
                }
                let words: String = t.runs.iter().map(|r| r.text.as_str()).collect::<String>().split_whitespace().collect::<Vec<_>>().join(" ");
                if words.is_empty() && o.map.contains_key("text") {
                    self.fail(&o.at("text"), "is empty");
                }
                auto = words.chars().take(28).collect::<String>().trim().to_string();
                Some(Kind::Text(t))
            }
            "image" | "icon" => {
                let src = self.string(&o, "src");
                if src.is_none() {
                    self.fail(path, format!("an {kind} needs \"src\", a picture or SVG file (relative to the spec's folder)"));
                }
                if let Some(v) = o.get("size") {
                    let side = self.length(v, &o.at("size")).map(|l| Dim::Len(Len::Px(l.of(self.short))));
                    width = width.or(side);
                    height = height.or(side);
                }
                let color = if kind == "icon" { self.color_key(&o, "color") } else { None };
                let mut p = self.picture(&o, src, "src", measure, presets);
                if let Some(p) = &mut p {
                    p.tint = p.tint.or(color);
                    p.contain |= kind == "icon";
                    auto = p.src.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or(auto);
                }
                p.map(Kind::Picture)
            }
            "shape" => {
                let sides = self.num(&o, "sides", 3.0, 100.0);
                let ratio = self.num(&o, "ratio", 1.0, 99.0);
                let shape = self.shape_or_path(&o, sides, ratio, presets);
                if let Some(g) = shape.as_ref().and_then(|s| s.outline.as_ref()) {
                    place_outline(&o, g, &mut pos, stroke.as_mut());
                }
                let mut fill = self.paint_key(&o, "fill");
                if fill.is_none() && stroke.is_none() && !o.map.contains_key("fill") && fx.finish.is_some_and(|(n, _)| is_metal(n)) {
                    fill = Some(Paint::Solid([0.85, 0.63, 0.23, 1.0]));
                }
                let blur = self.px_at_least(&o, "blur", 0.0).unwrap_or(0.0);
                let radius = self.radius(&o);
                let thick = self.px_at_least(&o, "thickness", 0.5);
                if let Some(s) = &shape {
                    auto = format!("{} {}", s.kind, id + 1);
                    let boxed = matches!(pos, Some(Pos::Box(_)));
                    if s.kind == "line" {
                        height = height.or(Some(Dim::Len(Len::Px(thick.unwrap_or((self.short * 0.003).max(1.0))))));
                        width = width.or(Some(Dim::Fill));
                    } else if thick.is_some() {
                        self.fail(&o.at("thickness"), "only a \"line\" has a thickness");
                    } else if !boxed && width.is_none() && height.is_none() {
                        self.fail(path, "a shape needs \"width\" and \"height\" (or \"box\")");
                    }
                }
                if fill.is_none() && stroke.is_none() && !o.map.contains_key("fill") && !o.map.contains_key("stroke") {
                    self.fail(path, "a shape needs \"fill\" or \"stroke\", or nothing is drawn");
                }
                shape.map(|shape| Kind::Shape(ShapeBox { shape, fill, radius, blur }))
            }
            _ => {
                let row = self.choice(&o, "layout", &["column", "row"]) == Some("row");
                let gap = self.px_at_least(&o, "gap", 0.0).unwrap_or(0.0);
                let padding = self.sides(&o, "padding").unwrap_or([0.0; 4]);
                let align =
                    self.align(&o, "align", &["start", "center", "end", "stretch", "baseline"]).unwrap_or(if row { Align::Center } else { Align::Start });
                let justify = match self.choice(&o, "justify", &["start", "center", "end", "between", "around", "evenly"]) {
                    Some("center") => Justify::Center,
                    Some("end") => Justify::End,
                    Some("between") => Justify::Between,
                    Some("around") => Justify::Around,
                    Some("evenly") => Justify::Evenly,
                    _ => Justify::Start,
                };
                let fill = self.paint_key(&o, "fill");
                let radius = self.radius(&o);
                let clip = self.flag(&o, "clip").unwrap_or(false);
                if texture.is_some() && fill.is_none() && !o.map.contains_key("fill") {
                    self.fail(&o.at("texture"), "a group's texture lies on its box: give the group a \"fill\"");
                }
                if shadow.is_some() && fill.is_none() && !o.map.contains_key("fill") {
                    self.fail(&o.at("shadow"), "a group's shadow falls from its box: give the group a \"fill\"");
                }
                let children = self.elements(o.get("elements"), &o.at("elements"), true, measure, presets);
                Some(Kind::Group(Group { row, gap, padding, align, justify, fill, radius, clip, children }))
            }
        };
        self.finish(&o);
        Some(Element {
            id,
            path: path.to_string(),
            name: name.unwrap_or(auto),
            kind: kind?,
            pos,
            width,
            height,
            grow,
            opacity: opacity / 100.0,
            blend,
            rotate,
            dir,
            shadow,
            stroke,
            fx,
            clipped,
            texture,
            allow,
        })
    }

    fn allow(&mut self, o: &Obj) -> Vec<String> {
        let Some(v) = o.get("allow") else { return Vec::new() };
        let list: Vec<String> = v.as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect()).unwrap_or_default();
        if v.as_array().is_none_or(|a| a.len() != list.len()) || list.iter().any(|x| !ISSUES.contains(&x.as_str())) {
            self.wrong(&o.at("allow"), v, &format!("a list of the issues this element may have: {}", ISSUES.join(", ")));
        }
        list
    }

    fn position(&mut self, o: &Obj, in_group: bool) -> Option<Pos> {
        let boxed = o.get("box").and_then(|v| self.lengths::<4>(v, &o.at("box")));
        let at = o.get("at").and_then(|v| {
            let found = v.as_str().and_then(|s| ANCHORS.iter().find(|a| a.0 == s));
            if found.is_none() {
                let names: Vec<&str> = ANCHORS.iter().map(|a| a.0).collect();
                self.wrong(&o.at("at"), v, &format!("one of {}", names.join(", ")));
            }
            found
        });
        let offset = o.get("offset").and_then(|v| self.lengths::<2>(v, &o.at("offset")));
        let bleed = self.flag(o, "bleed").unwrap_or(false);
        if boxed.is_some() && (at.is_some() || offset.is_some()) {
            self.fail(&o.at("box"), "goes without \"at\" and \"offset\": it is already the whole place");
        }
        if let Some(b) = boxed {
            return Some(Pos::Box(b));
        }
        if at.is_none() && in_group {
            if offset.is_some() {
                self.fail(&o.at("offset"), "needs \"at\"; inside a group an element without \"at\" is placed by the group");
            }
            return None;
        }
        let (h, v) = at.map_or((0, 0), |a| (a.1, a.2));
        Some(Pos::Anchor { h, v, offset: offset.unwrap_or([Len::Px(0.0); 2]), bleed })
    }

    fn elements(&mut self, v: Option<&Value>, path: &str, in_group: bool, measure: Measure, presets: &[String]) -> Vec<Element> {
        let Some(v) = v else {
            self.fail(path, "is missing: a list of elements");
            return Vec::new();
        };
        let Some(list) = v.as_array() else {
            self.wrong(path, v, "a list of elements");
            return Vec::new();
        };
        let got: Vec<Element> = list.iter().enumerate().filter_map(|(i, e)| self.element(e, &format!("{path}[{i}]"), in_group, measure, presets)).collect();
        if got.first().is_some_and(|e| e.clipped) {
            self.fail(&format!("{path}[0].clipped"), "there is no element under it to be seen in");
        }
        got
    }

    fn background(&mut self, v: Option<&Value>, measure: Measure) -> Background {
        let mut b = Background { color: [1.0; 4], gradient: None, picture: None, scrim: None, texture: None };
        let Some(v) = v else { return b };
        if !v.is_object() {
            b.color = self.color(v, "background").unwrap_or(b.color);
            return b;
        }
        let Some(o) = self.object(v, "background") else { return b };
        b.color = self.color_key(&o, "color").unwrap_or(b.color);
        b.gradient = self.gradient(&o);
        b.scrim = self.paint_key(&o, "scrim");
        b.texture = self.texture(&o);
        let darken = self.num(&o, "darken", 0.0, 100.0);
        if let Some(d) = darken {
            if b.scrim.is_some() {
                self.fail("background.darken", "goes without \"scrim\": keep one");
            }
            b.scrim = Some(Paint::Solid([0.0, 0.0, 0.0, d / 100.0]));
        }
        let src = self.string(&o, "image");
        // Only the keys that make sense for a whole canvas.
        let focus = o.get("focus").and_then(|v| self.spot(v, "background.focus")).unwrap_or([0.5, 0.5]);
        let blur = self.px_at_least(&o, "blur", 0.0).unwrap_or(0.0);
        if let Some((src, natural)) = src.and_then(|s| self.file(s, "background.image", measure)) {
            let vector = src.extension().is_some_and(|e| e.eq_ignore_ascii_case("svg"));
            b.picture = Some(Picture { src, natural, vector, contain: false, focus, radius: [Len::Px(0.0); 4], mask: None, tint: None, blur, overlay: None });
        }
        self.finish(&o);
        b
    }

    fn theme(&mut self, v: Option<&Value>) {
        let Some(o) = v.and_then(|v| self.object(v, "theme")) else { return };
        if let Some(c) = o.get("colors").and_then(|v| self.object(v, "theme.colors")) {
            for (name, v) in c.map {
                if let Some(rgba) = self.color(v, &format!("theme.colors.{name}")) {
                    self.colors.insert(name.clone(), rgba);
                }
            }
        }
        if let Some(f) = self.font_list(&o) {
            self.fonts = f;
        }
        if let Some(t) = o.get("text").and_then(|v| self.object(v, "theme.text")) {
            for (name, v) in t.map {
                let path = format!("theme.text.{name}");
                let Some(s) = self.object(v, &path) else { continue };
                let before = self.errors.len();
                self.text(&s);
                self.shadow(&s, "shadow", false);
                self.stroke(&s, true);
                self.fx(&s, true);
                self.finish(&s);
                // A style with a mistake is reported here once, not again at every element that uses it.
                self.styles.insert(name.clone(), if self.errors.len() == before { s.map.clone() } else { Map::new() });
            }
        }
        self.finish(&o);
    }
}

fn canvas(r: &mut Reader, o: &Obj) -> ([f64; 2], f64, f64) {
    let names = || SIZES.iter().map(|s| s.0).collect::<Vec<_>>().join(", ");
    let own_dpi = r.num(o, "dpi", 1.0, 2400.0);
    let (size, dpi, least) = match o.get("size") {
        None => {
            r.fail("size", format!("is missing: [width, height] or one of {}", names()));
            ([1080.0, 1080.0], 72.0, None)
        }
        Some(v) => match v {
            Value::String(s) => match SIZES.iter().find(|p| p.0 == s) {
                Some(p) => ([p.1, p.2], p.3, Some(p.4)),
                None => {
                    let hint = nearest(s, SIZES.iter().map(|p| p.0)).map(|k| format!(" (did you mean \"{k}\"?)")).unwrap_or_default();
                    r.wrong("size", v, &format!("one of {}{hint}, or [width, height]", names()));
                    ([1080.0, 1080.0], 72.0, None)
                }
            },
            _ => {
                let pair = v.as_array().filter(|a| a.len() == 2).map(|a| [a[0].as_f64().unwrap_or(0.0).round(), a[1].as_f64().unwrap_or(0.0).round()]);
                match pair.filter(|p| p.iter().all(|n| (16.0..=20000.0).contains(n))) {
                    Some(p) => (p, 72.0, None),
                    None => {
                        r.wrong("size", v, &format!("[width, height] in pixels from 16 to 20000, or one of {}", names()));
                        ([1080.0, 1080.0], 72.0, None)
                    }
                }
            }
        },
    };
    let dpi = own_dpi.unwrap_or(dpi);
    let short = size[0].min(size[1]);
    // Print is read at its size on paper (7 pt); a screen picture at about a phone's width.
    let least = least.unwrap_or(if dpi >= 150.0 { 7.0 * dpi / 72.0 } else { (short * 0.022).max(11.0) });
    (size, dpi, least)
}

/// Reads one design. `measure` gives a picture file's size; `presets` are the engine's own shapes.
pub(super) fn read(v: &Value, base: &Path, measure: Measure, presets: &[String]) -> Result<Spec, Vec<String>> {
    let mut r = Reader {
        errors: Vec::new(),
        colors: BTreeMap::new(),
        styles: BTreeMap::new(),
        fonts: vec!["Cairo".into()],
        base: base.to_path_buf(),
        short: 1080.0,
        dpi: 72.0,
        next: 0,
        sizes: BTreeMap::new(),
    };
    let Some(map) = v.as_object() else { return Err(vec!["the spec is not a JSON object {...}".into()]) };
    let o = Obj::new(map, "");
    let (size, dpi, least) = canvas(&mut r, &o);
    r.short = size[0].min(size[1]);
    r.dpi = dpi;
    r.theme(o.get("theme"));
    let dir = r.direction(&o).unwrap_or(Dir::Ltr);
    let margin = r.sides(&o, "margin").unwrap_or([(r.short * 0.05).round(); 4]);
    if margin[1] + margin[3] >= size[0] || margin[0] + margin[2] >= size[1] {
        r.fail("margin", "leaves no room inside the canvas");
    }
    let min_text = r.px_at_least(&o, "minText", 0.0).unwrap_or(least);
    let background = r.background(o.get("background"), measure);
    let light = match r.choice(&o, "light", &["top", "top-left", "top-right"]) {
        Some("top-left") => 120.0,
        Some("top-right") => 60.0,
        _ => 90.0,
    };
    let elements = r.elements(o.get("elements"), "elements", false, measure, presets);
    o.get("variants");
    r.finish(&o);
    if r.errors.is_empty() { Ok(Spec { size, dpi, min_text, dir, margin, background, light, elements }) } else { Err(r.errors) }
}

// ---------------------------------------------------------------- variants

/// Lays `patch` over `base`: objects merge key by key, `null` removes, anything else replaces. Under `elements` the
/// patch is an object of element names, wherever each one is in the tree.
fn merge(base: &mut Value, patch: &Value) {
    match (base, patch) {
        (Value::Object(b), Value::Object(p)) => {
            for (k, v) in p {
                if v.is_null() {
                    b.remove(k);
                } else {
                    merge(b.entry(k.clone()).or_insert(Value::Null), v);
                }
            }
        }
        (b, p) => *b = p.clone(),
    }
}

/// Applies one element's changes by its name; false when nobody has it.
fn patch_named(list: &mut Vec<Value>, name: &str, patch: &Value) -> bool {
    let mut hit = false;
    let is = |e: &Value| e.get("name").and_then(Value::as_str) == Some(name);
    if patch.is_null() {
        let before = list.len();
        list.retain(|e| !is(e));
        hit |= list.len() != before;
    }
    for e in list.iter_mut() {
        if is(e) {
            merge(e, patch);
            hit = true;
        }
        if let Some(Value::Array(children)) = e.get_mut("elements") {
            hit |= patch_named(children, name, patch);
        }
    }
    hit
}

fn names_in(list: &[Value], out: &mut Vec<String>) {
    for e in list {
        out.extend(e.get("name").and_then(Value::as_str).map(str::to_string));
        if let Some(Value::Array(c)) = e.get("elements") {
            names_in(c, out);
        }
    }
}

/// The spec itself and each of its variants: (name, whole spec). The main design's name is empty.
pub(super) fn expand(v: &Value) -> Result<Vec<(String, Value)>, Vec<String>> {
    let mut main = v.clone();
    let variants = main.as_object_mut().and_then(|m| m.remove("variants"));
    let mut out = vec![(String::new(), main.clone())];
    let list = match &variants {
        None => return Ok(out),
        Some(Value::Array(a)) => a,
        Some(o) => return Err(vec![format!("variants: {} is not a list of {{\"name\": ..., \"size\": ...}}", shown(o))]),
    };
    let mut errors = Vec::new();
    for (i, item) in list.iter().enumerate() {
        let Some(patch) = item.as_object() else {
            errors.push(format!("variants[{i}]: {} is not an object", shown(item)));
            continue;
        };
        let name = patch.get("name").and_then(Value::as_str).unwrap_or_default().to_string();
        if name.is_empty() || !name.chars().all(|c| c.is_alphanumeric() || matches!(c, '-' | '_')) || out.iter().any(|o| o.0 == name) {
            errors.push(format!("variants[{i}].name: needs its own name of letters, digits, - and _: it ends the output's file name"));
            continue;
        }
        let mut made = main.clone();
        let mut rest = patch.clone();
        rest.remove("name");
        if let Some(Value::Object(changes)) = rest.get("elements").cloned() {
            rest.remove("elements");
            if let Some(Value::Array(elements)) = made.get_mut("elements") {
                let mut known = Vec::new();
                names_in(elements, &mut known);
                for (who, change) in &changes {
                    if !patch_named(elements, who, change) {
                        let has = if known.is_empty() { "no element has a \"name\"".to_string() } else { format!("the names are: {}", known.join(", ")) };
                        errors.push(format!("variants[{i}].elements.{who}: no element has this name; {has}"));
                    }
                }
            }
        }
        merge(&mut made, &Value::Object(rest));
        out.push((name, made));
    }
    if errors.is_empty() { Ok(out) } else { Err(errors) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn errors(v: Value) -> String {
        read(&v, Path::new("."), &|_| Ok([100.0, 50.0]), &["Heart".into()]).map(|_| String::new()).unwrap_or_else(|e| e.join("\n"))
    }

    #[test]
    fn every_mistake_is_named_with_its_path() {
        let e = errors(json!({
            "size": "youtube-thumbnial", "theme": {"colors": {"accent": "#f80"}, "text": {"title": {"wieght": 700}}},
            "elements": [
                {"type": "text", "text": "Hi", "colour": "#fff", "color": "$acent", "at": "middle"},
                {"type": "group", "elements": [{"type": "shape", "shape": "hart", "width": 10, "height": 10, "fill": "red"}]},
            ]
        }));
        for want in [
            "size: \"youtube-thumbnial\" is not one of",
            "did you mean \"youtube-thumbnail\"?",
            "theme.text.title.wieght: unknown key; did you mean \"weight\"?",
            "elements[0].colour: unknown key; did you mean \"color\"?",
            "elements[0].color: \"$acent\" is not in theme.colors, which has: $accent",
            "elements[0].at: \"middle\" is not one of top-left",
            "elements[1].elements[0].shape: \"hart\" is not one of rect",
            "did you mean \"Heart\"?",
            "elements[1].elements[0].fill: \"red\" is not a colour",
        ] {
            assert!(e.contains(want), "missing {want:?} in:\n{e}");
        }
    }

    #[test]
    fn a_missing_picture_and_missing_keys_are_errors() {
        let e = errors(json!({"size": [100, 100], "elements": [{"type": "image", "src": "no-such-file.png"}, {"type": "text"}, {"x": 1}]}));
        assert!(e.contains("elements[0].src:") && e.contains("no such file"), "{e}");
        assert!(e.contains("elements[1]: a text element needs \"text\""), "{e}");
        assert!(e.contains("elements[2]: needs \"type\""), "{e}");
        assert!(errors(json!({"size": [100, 100]})).contains("elements: is missing"));
    }

    #[test]
    fn lengths_colours_and_styles_are_read() {
        let v = json!({
            "size": "a4", "theme": {"colors": {"ink": "#123456"}, "text": {"title": {"size": "24pt", "weight": "bold", "fit": [10, 200]}}},
            "elements": [{"type": "text", "style": "title", "text": "A", "size": "10%", "color": "$ink/50"}]
        });
        let s = read(&v, Path::new("."), &|_| Ok([1.0, 1.0]), &[]).unwrap();
        let Kind::Text(t) = &s.elements[0].kind else { panic!("text") };
        assert_eq!((t.size, t.weight), (Size::Fixed(248.0), 700), "the element's own size ends the style's fit");
        let Paint::Solid(c) = &t.fill else { panic!("solid") };
        assert!((c[3] - 0.5).abs() < 1e-9 && (c[0] - 18.0 / 255.0).abs() < 1e-9);
        assert_eq!(hex("#fff8"), Some([1.0, 1.0, 1.0, 136.0 / 255.0]));
        assert_eq!(hex("#ggg"), None);
    }

    #[test]
    fn a_fade_to_transparent_keeps_its_colour() {
        let v = json!({"size": [100, 100], "background": {"linear": ["#ff0000", "transparent"], "angle": 90}, "elements": []});
        let g = read(&v, Path::new("."), &|_| Ok([1.0, 1.0]), &[]).unwrap().background.gradient.unwrap();
        assert_eq!(g.stops[1].1, [1.0, 0.0, 0.0, 0.0]);
        assert_eq!(g.angle, 0.0, "CSS 90 runs to the right");
    }

    #[test]
    fn a_variant_changes_elements_by_name() {
        let v = json!({
            "size": "post", "elements": [{"type": "group", "name": "g", "elements": [{"type": "text", "name": "t", "text": "a", "size": 10}, {"name": "x"}]}],
            "variants": [{"name": "story", "size": "story", "elements": {"t": {"size": 20}, "x": null}}]
        });
        let all = expand(&v).unwrap();
        assert_eq!(all.len(), 2);
        assert_eq!(all[1].1["size"], "story");
        assert_eq!(all[1].1["elements"][0]["elements"], json!([{"type": "text", "name": "t", "text": "a", "size": 20}]));
        assert_eq!(all[0].1["elements"][0]["elements"][0]["size"], 10);
        let e = expand(&json!({"elements": [], "variants": [{"name": "a", "elements": {"nobody": {}}}]})).unwrap_err();
        assert!(e[0].contains("variants[0].elements.nobody"), "{e:?}");
    }
}
