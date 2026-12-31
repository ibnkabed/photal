//! IbnKabed build: a document as an SVG. Shapes, paths, strokes, linear and radial gradients, live type
//! (as outlines, so Arabic joins and marks are exact), groups, clips, masks, blend modes, shadows and glows stay vectors.
//! What SVG has no equal for (a bevel, a satin, a pattern, pixels) is embedded as a picture over the vector shape, and is
//! named in the notes; [`SvgOptions::flat`] leaves such effects out instead. No script, no outside link, nothing twice.

use std::collections::HashMap;
use std::fmt::Write as _;

use base64::Engine as _;
use photal_color::{BlendMode, Color, ColorMode, PixelFormat};
use photal_doc::effects::{Effect, FxPaint, Glow, GlowSource, Gradient, Shadow, StrokeFx, StrokePosition};
use photal_doc::{
    Document, Fill, FillRule, GradientStyle, Layer, LayerContent, LayerMask, LineCap, LineJoin, Path, PathOp, ShapeStroke, SmartSource, StrokeAlign, TextLayer,
};
use photal_geom::{Affine, Point, Rect};

use crate::{ExportResult, IoError};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SvgOptions {
    /// Type stays text, with its font's name, for whoever edits it; otherwise it is outlines.
    pub live_text: bool,
    /// Effects that would have to be pictures are left out: a clean mark.
    pub flat: bool,
}

/// The engine's blur of an effect `size` pixels large (`compose/effects/blur.rs`).
const SIGMA: f64 = 0.4;
/// Smart objects inside smart objects stop here.
const MAX_DEPTH: usize = 4;

pub(crate) fn export(doc: &Document, opts: SvgOptions, ctl: &photal_raster::Interrupt) -> Result<ExportResult, IoError> {
    let (w, h) = (doc.size.width, doc.size.height);
    let mut out =
        Writer { doc, opts, defs: String::new(), known: HashMap::new(), notes: Vec::new(), next: 0, depth: 0, digits: if w.max(h) <= 64 { 3 } else { 2 } };
    let body = if doc.mode == ColorMode::Rgb {
        out.stack(&doc.layers, ctl)?
    } else {
        out.notes.push(format!("a {:?} document is written as one picture", doc.mode));
        out.flattened(doc.layers.len())
    };
    let defs = if out.defs.is_empty() { String::new() } else { format!("<defs>{}</defs>", out.defs) };
    let svg = format!("<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{w}\" height=\"{h}\" viewBox=\"0 0 {w} {h}\">{defs}{body}</svg>\n");
    out.notes.dedup();
    Ok(ExportResult { bytes: svg.into_bytes(), warnings: out.notes })
}

struct Writer<'a> {
    doc: &'a Document,
    opts: SvgOptions,
    defs: String,
    /// What a definition says, to the id it was given: nothing is written twice.
    known: HashMap<String, String>,
    notes: Vec<String>,
    next: usize,
    depth: usize,
    digits: i32,
}

/// The vectors of a layer's own content.
enum Drawn {
    /// Marks to be filled as they say themselves, and the outline that stands for their area when one path does.
    Vector {
        body: String,
        outline: Option<Outline>,
        opaque: bool,
    },
    Picture(String),
    Nothing,
}

/// One path that is a layer's whole area.
#[derive(Clone)]
struct Outline {
    data: String,
    even_odd: bool,
    /// The pixels it lies in, for gradients laid out over the layer.
    bounds: Rect,
}

/// Text that is safe in XML: markup is escaped, and characters XML forbids are left out.
fn escaped(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\t' | '\n' | '\r' => out.push(' '),
            c if c < ' ' || matches!(c, '\u{fffe}' | '\u{ffff}') => {}
            c => out.push(c),
        }
    }
    out
}

/// The CSS name of a blend mode, when SVG has it.
fn blend_name(b: BlendMode) -> Option<&'static str> {
    Some(match b {
        BlendMode::Normal | BlendMode::PassThrough => "",
        BlendMode::Darken => "darken",
        BlendMode::Multiply => "multiply",
        BlendMode::ColorBurn => "color-burn",
        BlendMode::Lighten => "lighten",
        BlendMode::Screen => "screen",
        BlendMode::ColorDodge => "color-dodge",
        BlendMode::Overlay => "overlay",
        BlendMode::SoftLight => "soft-light",
        BlendMode::HardLight => "hard-light",
        BlendMode::Difference => "difference",
        BlendMode::Exclusion => "exclusion",
        BlendMode::Hue => "hue",
        BlendMode::Saturation => "saturation",
        BlendMode::Color => "color",
        BlendMode::Luminosity => "luminosity",
        _ => return None,
    })
}

fn hex(c: [f32; 3]) -> String {
    let b = c.map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8);
    if b.iter().all(|v| v >> 4 == v & 15) {
        format!("#{:x}{:x}{:x}", b[0] & 15, b[1] & 15, b[2] & 15)
    } else {
        format!("#{:02x}{:02x}{:02x}", b[0], b[1], b[2])
    }
}

fn finite(p: &Path) -> bool {
    p.subpaths.iter().flat_map(|s| &s.knots).all(|k| [k.anchor, k.in_ctrl, k.out_ctrl].iter().all(|p| p.x.is_finite() && p.y.is_finite()))
}

/// Whether anything about how the layer blends is beyond SVG.
fn special_blending(l: &Layer) -> bool {
    l.excluded_channels != 0 || l.blend_if != Default::default() || l.advanced != Default::default()
}

impl Writer<'_> {
    /// A number as short as it can be.
    fn n(&self, v: f64) -> String {
        let k = 10f64.powi(self.digits);
        let v = (v * k).round() / k;
        if v == 0.0 {
            return "0".into();
        }
        let s = format!("{v}");
        if let Some(rest) = s.strip_prefix("0.") {
            format!(".{rest}")
        } else if let Some(rest) = s.strip_prefix("-0.") {
            format!("-.{rest}")
        } else {
            s
        }
    }

    /// A fraction such as an opacity.
    fn f(&self, v: f64) -> String {
        let s = format!("{}", (v.clamp(0.0, 1.0) * 1000.0).round() / 1000.0);
        s.strip_prefix("0.").map_or(s.clone(), |r| format!(".{r}"))
    }

    fn id(&mut self) -> String {
        let mut n = self.next;
        self.next += 1;
        let mut s = String::new();
        loop {
            s.insert(0, char::from(b'a' + (n % 26) as u8));
            if n < 26 {
                return s;
            }
            n = n / 26 - 1;
        }
    }

    /// The id of a definition written as `make(id)`; the same one is given again for the same `key`.
    fn define(&mut self, key: String, make: impl FnOnce(&str) -> String) -> String {
        if let Some(id) = self.known.get(&key) {
            return id.clone();
        }
        let id = self.id();
        let text = make(&id);
        self.defs.push_str(&text);
        self.known.insert(key, id.clone());
        id
    }

    // ------------------------------------------------------------ outlines

    fn point(&self, out: &mut String, p: (f64, f64)) {
        let (x, y) = (self.n(p.0), self.n(p.1));
        if out.ends_with(|c: char| c.is_ascii_digit() || c == '.') && !x.starts_with('-') {
            out.push(' ');
        }
        out.push_str(&x);
        if !y.starts_with('-') {
            out.push(' ');
        }
        out.push_str(&y);
    }

    fn data(&self, subpaths: &[photal_doc::Subpath]) -> String {
        let mut out = String::new();
        for s in subpaths.iter().filter(|s| s.knots.len() > 1) {
            let start = s.knots[0].anchor;
            out.push('M');
            self.point(&mut out, (start.x, start.y));
            let near = |a: Point, b: Point| (a.x - b.x).abs() < 1e-9 && (a.y - b.y).abs() < 1e-9;
            let segments = s.segments();
            let last = segments.len().saturating_sub(1);
            for (i, [a, c1, c2, b]) in segments.into_iter().enumerate() {
                if near(a, c1) && near(c2, b) {
                    // The closing side is what Z draws.
                    if !(s.closed && i == last) {
                        out.push('L');
                        self.point(&mut out, (b.x, b.y));
                    }
                } else {
                    out.push('C');
                    for p in [c1, c2, b] {
                        self.point(&mut out, (p.x, p.y));
                    }
                }
            }
            if s.closed {
                out.push('Z');
            }
        }
        out
    }

    fn rule(even_odd: bool) -> &'static str {
        if even_odd { " fill-rule=\"evenodd\"" } else { "" }
    }

    /// The path as one outline, when its parts need no arithmetic.
    fn outline(&self, p: &Path) -> Option<Outline> {
        let parts = p.components();
        let (even_odd, one) = (p.fill_rule == FillRule::EvenOdd, parts.len() == 1);
        let apart = |p: &Path| {
            let boxes: Vec<_> = parts.iter().filter_map(|r| Path::new(p.subpaths.get(r.clone())?.to_vec()).control_bounds()).collect();
            boxes.iter().enumerate().all(|(i, a)| boxes.iter().skip(i + 1).all(|b| a.2 <= b.0 || b.2 <= a.0 || a.3 <= b.1 || b.3 <= a.1))
        };
        let adds = parts.iter().all(|r| p.effective_op(r.start) == PathOp::Combine);
        if p.inverted || parts.is_empty() || !finite(p) || !(one || (adds && apart(p))) {
            return None;
        }
        let b = p.control_bounds()?;
        Some(Outline {
            data: self.data(&p.subpaths),
            even_odd,
            bounds: Rect::new(b.0.floor() as i32, b.1.floor() as i32, b.2.ceil() as i32, b.3.ceil() as i32),
        })
    }

    /// The area of any path in white on black, for a mask: parts are added and cut in their order.
    fn area(&mut self, p: &Path) -> Option<String> {
        if !finite(p) {
            return None;
        }
        let canvas = self.canvas();
        let mut out = if p.inverted { format!("<path fill=\"#fff\" d=\"{canvas}\"/>") } else { String::new() };
        let even_odd = Self::rule(p.fill_rule == FillRule::EvenOdd);
        for r in p.components() {
            let d = self.data(p.subpaths.get(r.clone())?);
            let colour = |white: bool| if white != p.inverted { "#fff" } else { "#000" };
            match p.effective_op(r.start) {
                PathOp::Combine | PathOp::Join => write!(out, "<path fill=\"{}\"{even_odd} d=\"{d}\"/>", colour(true)).ok()?,
                PathOp::Subtract => write!(out, "<path fill=\"{}\"{even_odd} d=\"{d}\"/>", colour(false)).ok()?,
                PathOp::Intersect if !p.inverted => {
                    let clip = self.clip(&d, !even_odd.is_empty());
                    out = format!("<g clip-path=\"url(#{clip})\">{out}</g>");
                }
                _ => return None,
            }
        }
        Some(out)
    }

    fn canvas(&self) -> String {
        format!("M0 0H{}V{}H0Z", self.doc.size.width, self.doc.size.height)
    }

    fn clip(&mut self, data: &str, even_odd: bool) -> String {
        let rule = if even_odd { " clip-rule=\"evenodd\"" } else { "" };
        self.define(format!("clip {rule} {data}"), |id| format!("<clipPath id=\"{id}\"><path{rule} d=\"{data}\"/></clipPath>"))
    }

    /// A mask over the whole canvas; `alpha` reads the content's cover, otherwise its light.
    fn mask(&mut self, body: &str, alpha: bool) -> String {
        let kind = if alpha { " style=\"mask-type:alpha\" mask-type=\"alpha\"" } else { "" };
        let (w, h) = (self.doc.size.width, self.doc.size.height);
        self.define(format!("mask {alpha} {body}"), |id| {
            format!(
                "<mask id=\"{id}\"{kind} maskUnits=\"userSpaceOnUse\" x=\"0\" y=\"0\" width=\"{w}\" height=\"{h}\" color-interpolation=\"sRGB\">{body}</mask>"
            )
        })
    }

    // ------------------------------------------------------------ paints

    /// `fill="…" fill-opacity="…"` of a flat colour.
    fn flat(&self, kind: &str, c: &Color, opacity: f32) -> String {
        let rgb = c.to_rgb();
        let mut s = String::new();
        let h = hex([rgb[0], rgb[1], rgb[2]]);
        if kind != "fill" || h != "#000" {
            let _ = write!(s, " {kind}=\"{h}\"");
        }
        if c.alpha * opacity < 0.9995 {
            let _ = write!(s, " {kind}-opacity=\"{}\"", self.f(f64::from(c.alpha * opacity)));
        }
        s
    }

    /// The gradient's stops as SVG blends them: straight between its own, with more where the engine's curve bends.
    fn stops(&self, at: &dyn Fn(f32) -> [f32; 4], own: &[f32]) -> String {
        let mut places: Vec<f32> = own.iter().copied().chain([0.0, 1.0]).filter(|t| (0.0..=1.0).contains(t)).collect();
        places.sort_by(f32::total_cmp);
        places.dedup_by(|a, b| (*a - *b).abs() < 1e-5);
        let mut all = vec![places[0]];
        fn between(at: &dyn Fn(f32) -> [f32; 4], a: f32, b: f32, depth: u32, all: &mut Vec<f32>) {
            let m = (a + b) / 2.0;
            // Just inside, because two colours may stand at one place.
            let e = (b - a) * 1e-3;
            let (ca, cb, cm) = (at(a + e), at(b - e), at(m));
            if depth > 0 && (0..4).any(|i| ((ca[i] + cb[i]) / 2.0 - cm[i]).abs() > 1.2 / 255.0) {
                between(at, a, m, depth - 1, all);
                all.push(m);
                between(at, m, b, depth - 1, all);
            }
        }
        for p in places.windows(2) {
            between(at, p[0], p[1], 4, &mut all);
            all.push(p[1]);
        }
        let mut out: Vec<(f32, [f32; 4])> = Vec::new();
        for t in all {
            for t2 in [t - 1e-5, t + 1e-5] {
                let c = at(t2.clamp(0.0, 1.0));
                if out.last().is_none_or(|(p, l)| (*p - t).abs() > 1e-6 || (0..4).any(|i| (l[i] - c[i]).abs() > 1.0 / 255.0)) {
                    out.push((t, c));
                }
            }
        }
        out.iter()
            .map(|(t, c)| {
                let o = if c[3] < 0.9995 { format!(" stop-opacity=\"{}\"", self.f(f64::from(c[3]))) } else { String::new() };
                format!("<stop offset=\"{}\" stop-color=\"{}\"{o}/>", self.f(f64::from(*t)), hex([c[0], c[1], c[2]]))
            })
            .collect()
    }

    /// `fill="url(#…)"` of a gradient laid out in `frame`; nothing for the styles SVG lacks.
    #[allow(clippy::too_many_arguments)]
    fn gradient(
        &mut self,
        kind: &str,
        style: GradientStyle,
        angle: f32,
        scale: f32,
        offset: (f32, f32),
        frame: Rect,
        own: &[f32],
        at: &dyn Fn(f32) -> [f32; 4],
        opacity: f32,
    ) -> Option<String> {
        if !matches!(style, GradientStyle::Linear | GradientStyle::Reflected | GradientStyle::Radial)
            || ![angle, scale, offset.0, offset.1].iter().all(|v| v.is_finite())
        {
            return None;
        }
        let (angle, scale, offset) = photal_compose::fill_layout::gradient_layout(style, angle, scale, offset, frame);
        let (w, h) = (f64::from(frame.width().max(1)), f64::from(frame.height().max(1)));
        let (cx, cy) = (f64::from(frame.x0) + w / 2.0 + f64::from(offset.0) * w, f64::from(frame.y0) + h / 2.0 + f64::from(offset.1) * h);
        let (chord, len) = photal_compose::effects::gradient_units(angle, w as f32, h as f32);
        let k = f64::from(scale.max(1e-3));
        let stops = self.stops(at, own);
        let text = if style == GradientStyle::Radial {
            let r = self.n(f64::from(len) * k / 2.0);
            format!("<radialGradient id=\"@\" gradientUnits=\"userSpaceOnUse\" cx=\"{}\" cy=\"{}\" r=\"{r}\">{stops}</radialGradient>", self.n(cx), self.n(cy))
        } else {
            let (s, c) = f64::from(angle).to_radians().sin_cos();
            // The engine reads the pixel's corner, half a pixel before its middle.
            let half = f64::from(chord) * k / 2.0;
            let late = 0.5 * (c - s);
            let spot = |t: f64| (self.n(cx + c * (t + late)), self.n(cy - s * (t + late)));
            let (a, b) = if style == GradientStyle::Reflected { (spot(0.0), spot(half)) } else { (spot(-half), spot(half)) };
            let spread = if style == GradientStyle::Reflected { " spreadMethod=\"reflect\"" } else { "" };
            format!(
                "<linearGradient id=\"@\" gradientUnits=\"userSpaceOnUse\" x1=\"{}\" y1=\"{}\" x2=\"{}\" y2=\"{}\"{spread}>{stops}</linearGradient>",
                a.0, a.1, b.0, b.1
            )
        };
        let id = self.define(text.clone(), |id| text.replacen('@', id, 1));
        let o = if opacity < 0.9995 { format!(" {kind}-opacity=\"{}\"", self.f(f64::from(opacity))) } else { String::new() };
        Some(format!(" {kind}=\"url(#{id})\"{o}"))
    }

    /// The attributes that paint with `fill`; nothing when it has no equal (a pattern, an angle or diamond gradient).
    fn paint(&mut self, kind: &str, fill: &Fill, bounds: Rect, opacity: f32) -> Option<String> {
        match fill {
            Fill::Solid(c) => Some(self.flat(kind, c, opacity)),
            Fill::Gradient { stops, angle, scale, style, opacity_stops, offset, align, reverse, .. } => {
                let frame = if *align { bounds } else { Rect::from_xywh(0, 0, self.doc.size.width, self.doc.size.height) };
                let turn = |t: f32| if *reverse { 1.0 - t } else { t };
                let own: Vec<f32> = stops.iter().map(|s| turn(s.0)).chain(opacity_stops.iter().map(|s| turn(s.0))).collect();
                // One row of pixels tells the engine's own colours at any place.
                let flat = Fill::Gradient {
                    stops: stops.clone(),
                    angle: 0.0,
                    scale: 1.0,
                    style: GradientStyle::Linear,
                    reverse: *reverse,
                    opacity_stops: opacity_stops.clone(),
                    midpoints: if let Fill::Gradient { midpoints, .. } = fill { midpoints.clone() } else { Vec::new() },
                    offset: (0.0, 0.0),
                    dither: false,
                    align: true,
                };
                let paint = photal_vector::Paint::from_fill(&flat, (0.0, 0.0, 4096.0, 4096.0), (0.0, 0.0, 4096.0, 4096.0));
                let at = |t: f32| paint.at(f64::from(t) * 4096.0 + 0.5, 0.5);
                self.gradient(kind, *style, *angle, *scale, *offset, frame, &own, &at, opacity)
            }
            Fill::Pattern { .. } => None,
        }
    }

    fn overlay_paint(&mut self, kind: &str, g: &Gradient, bounds: Rect, opacity: f32) -> Option<String> {
        let frame = if g.align { bounds } else { Rect::from_xywh(0, 0, self.doc.size.width, self.doc.size.height) };
        let turn = |t: f32| if g.reverse { 1.0 - t } else { t };
        let own: Vec<f32> = g.stops.iter().map(|s| turn(s.0)).chain(g.opacity_stops.iter().map(|s| turn(s.0))).collect();
        let at = |t: f32| photal_compose::effects::sample_gradient(g, turn(t));
        self.gradient(kind, g.style, g.angle, g.scale, g.offset, frame, &own, &at, opacity)
    }

    // ------------------------------------------------------------ pictures

    /// `layers` of the document drawn by the engine itself, as an `<image>` of just the pixels that show.
    fn picture(&mut self, layers: Vec<Layer>) -> String {
        let mut d = self.doc.clone();
        d.layers = layers;
        let rgba = photal_compose::flatten_to_surface(&d, PixelFormat::RGBA8, None);
        self.image(&pixels(&rgba, self.doc.bounds()), self.doc.size.width, self.doc.size.height, "")
    }

    /// Straight RGBA bytes of the canvas as an `<image>`: cut to what shows, PNG or JPEG, whichever is smaller.
    fn image(&mut self, px: &[u8], w: u32, h: u32, extra: &str) -> String {
        let (wu, mut b) = (w as usize, (w as usize, h as usize, 0usize, 0usize));
        for (i, _) in px.as_chunks::<4>().0.iter().enumerate().filter(|(_, p)| p[3] > 0) {
            let (x, y) = (i % wu, i / wu);
            b = (b.0.min(x), b.1.min(y), b.2.max(x + 1), b.3.max(y + 1));
        }
        if b.0 >= b.2 {
            return String::new();
        }
        // One even colour over a whole rectangle, like a background, is a rectangle.
        let first = &px[(b.1 * wu + b.0) * 4..][..4];
        if (b.1..b.3).all(|y| px[(y * wu + b.0) * 4..(y * wu + b.2) * 4].as_chunks::<4>().0.iter().all(|p| p == first)) {
            let c = Color::rgba(f32::from(first[0]) / 255.0, f32::from(first[1]) / 255.0, f32::from(first[2]) / 255.0, f32::from(first[3]) / 255.0);
            return format!("<path{}{extra} d=\"M{} {}H{}V{}H{}Z\"/>", self.flat("fill", &c, 1.0), b.0, b.1, b.2, b.3, b.0);
        }
        let (cw, ch) = (b.2 - b.0, b.3 - b.1);
        let cut: Vec<u8> = (b.1..b.3).flat_map(|y| px[(y * wu + b.0) * 4..(y * wu + b.2) * 4].iter().copied()).collect();
        let Some((uri, cover)) = data_uri(&cut, cw as u32, ch as u32) else { return String::new() };
        let size = format!("width=\"{cw}\" height=\"{ch}\"");
        let mask = cover.map_or_else(String::new, |c| {
            let m = self.define(format!("cover {c}"), |id| format!("<mask id=\"{id}\"><image {size} href=\"{c}\"/></mask>"));
            format!(" mask=\"url(#{m})\"")
        });
        let id = self.define(format!("{uri}{mask}"), |id| format!("<image id=\"{id}\" {size}{mask} href=\"{uri}\"/>"));
        let at = |k: &str, v: usize| if v == 0 { String::new() } else { format!(" {k}=\"{v}\"") };
        format!("<use href=\"#{id}\"{}{}{extra}/>", at("x", b.0), at("y", b.1))
    }

    /// Everything up to the first `n` layers of the document as one picture.
    fn flattened(&mut self, n: usize) -> String {
        let layers: Vec<Layer> = self.doc.layers.iter().take(n).cloned().collect();
        self.picture(layers)
    }

    // ------------------------------------------------------------ layers

    /// The document's own layers. One that changes what lies under it in a way SVG lacks takes all under it into a picture.
    fn stack(&mut self, layers: &[Layer], ctl: &photal_raster::Interrupt) -> Result<String, IoError> {
        let blocked = layers.iter().rposition(|l| l.visible && needs_backdrop(l));
        let mut out = String::new();
        let mut from = 0;
        if let Some(i) = blocked {
            // What is clipped to it goes with it.
            from = (i + 1..layers.len()).find(|j| !layers[*j].clipped).unwrap_or(layers.len());
            self.notes.push(format!("\"{}\" and all under it are one picture: SVG has no equal for it", layers[i].name));
            out = self.flattened(from);
        }
        out.push_str(&self.siblings(&layers[from..], ctl)?);
        Ok(out)
    }

    fn siblings(&mut self, layers: &[Layer], ctl: &photal_raster::Interrupt) -> Result<String, IoError> {
        let mut out = String::new();
        let mut i = 0;
        while i < layers.len() {
            ctl.check().map_err(|_| IoError::Cancelled)?;
            let end = (i + 1..layers.len()).find(|j| !layers[*j].clipped).unwrap_or(layers.len());
            if layers[i].visible {
                let base = self.layer(&layers[i], ctl)?;
                let over: Vec<&Layer> = layers[i + 1..end].iter().filter(|l| l.visible).collect();
                if over.is_empty() || base.is_empty() {
                    out.push_str(&base);
                } else {
                    let mut inside = String::new();
                    for l in over {
                        inside.push_str(&self.layer(l, ctl)?);
                    }
                    let held = self.held_in(&layers[i], &inside, ctl)?;
                    // They blend with their base before it meets what is under it.
                    if layers[i].blend == BlendMode::Normal && !inside.contains("mix-blend-mode") {
                        let _ = write!(out, "{base}{held}");
                    } else {
                        let _ = write!(out, "<g style=\"isolation:isolate\">{base}{held}</g>");
                    }
                }
            }
            i = end;
        }
        Ok(out)
    }

    /// `inside`, seen only within the cover of `base`.
    fn held_in(&mut self, base: &Layer, inside: &str, ctl: &photal_raster::Interrupt) -> Result<String, IoError> {
        let whole = base.mask.is_none() && base.vector_mask.is_none() && base.opacity >= 0.9995;
        if whole
            && let LayerContent::Shape(s) = &base.content
            && !s.has_soft_mask()
            && s.stroke.is_none()
            && let Some(o) = self.outline(&s.path)
        {
            let clip = self.clip(&o.data, o.even_odd);
            return Ok(format!("<g clip-path=\"url(#{clip})\">{inside}</g>"));
        }
        let mut plain = base.clone();
        plain.effects.enabled = false;
        plain.blend = BlendMode::Normal;
        let cover = self.layer(&plain, ctl)?;
        let mask = self.mask(&cover, true);
        Ok(format!("<g mask=\"url(#{mask})\">{inside}</g>"))
    }

    /// One layer with its effects, masks, opacity and blend mode.
    fn layer(&mut self, l: &Layer, ctl: &photal_raster::Interrupt) -> Result<String, IoError> {
        let mut body = match &l.content {
            LayerContent::Group(g) => {
                let mut inside = self.siblings(&g.children, ctl)?;
                if let Some(a) = &g.artboard {
                    let r = a.rect;
                    let d = format!("M{} {}H{}V{}H{}Z", r.x0, r.y0, r.x1, r.y1, r.x0);
                    let clip = self.clip(&d, false);
                    inside = format!("<g clip-path=\"url(#{clip})\">{inside}</g>");
                }
                if effects(l).next().is_some() && !inside.is_empty() {
                    self.styled(l, Drawn::Vector { body: inside, outline: None, opaque: false })
                } else {
                    inside
                }
            }
            _ => {
                let drawn = self.content(l);
                self.styled(l, drawn)
            }
        };
        if body.is_empty() {
            return Ok(body);
        }
        if let Some(m) = l.vector_mask.as_ref().filter(|m| m.enabled) {
            body = self.within(&body, &m.path, m.density, m.feather);
        }
        if let Some(m) = l.mask.as_ref().filter(|m| m.enabled) {
            let shade = self.shade(m);
            let mask = self.mask(&shade, false);
            body = format!("<g mask=\"url(#{mask})\">{body}</g>");
        }
        let mut attributes = String::new();
        if l.opacity < 0.9995 {
            let _ = write!(attributes, " opacity=\"{}\"", self.f(f64::from(l.opacity)));
        }
        if let Some(name) = blend_name(l.blend).filter(|n| !n.is_empty()) {
            let _ = write!(attributes, " style=\"mix-blend-mode:{name}\"");
        } else if l.is_group() && l.blend != BlendMode::PassThrough && body.contains("mix-blend-mode") {
            attributes.push_str(" style=\"isolation:isolate\"");
        }
        Ok(if attributes.is_empty() { body } else { format!("<g{attributes}>{body}</g>") })
    }

    fn within(&mut self, body: &str, path: &Path, density: f32, feather: f32) -> String {
        if density >= 0.9995
            && feather <= 0.0
            && let Some(o) = self.outline(path)
        {
            let clip = self.clip(&o.data, o.even_odd);
            return format!("<g clip-path=\"url(#{clip})\">{body}</g>");
        }
        let Some(area) = self.area(path) else { return body.to_string() };
        let ground = if density < 0.9995 {
            let v = (1.0 - density).clamp(0.0, 1.0);
            format!("<path fill=\"{}\" d=\"{}\"/>", hex([v; 3]), self.canvas())
        } else {
            String::new()
        };
        let soft = if feather > 0.0 {
            let blur = self.filter(&format!("<feGaussianBlur stdDeviation=\"{}\"/>", self.n(f64::from(feather))));
            format!("<g filter=\"url(#{blur})\">{area}</g>")
        } else {
            area
        };
        let mask = self.mask(&format!("{ground}{soft}"), false);
        format!("<g mask=\"url(#{mask})\">{body}</g>")
    }

    /// A pixel mask as a grey picture over the canvas.
    fn shade(&mut self, m: &LayerMask) -> String {
        let bounds = self.doc.bounds();
        let mut values = Vec::new();
        m.values_into(bounds, &mut values);
        let first = values.first().copied().unwrap_or(1.0);
        if values.iter().all(|v| (*v - first).abs() < 1.0 / 512.0) {
            return format!("<path fill=\"{}\" d=\"{}\"/>", hex([first; 3]), self.canvas());
        }
        let px: Vec<u8> = values
            .iter()
            .flat_map(|v| {
                let b = (v.clamp(0.0, 1.0) * 255.0).round() as u8;
                [b, b, b, 255]
            })
            .collect();
        let picture = self.image(&px, bounds.width(), bounds.height(), "");
        if m.feather > 0.0 {
            let blur = self.filter(&format!("<feGaussianBlur stdDeviation=\"{}\"/>", self.n(f64::from(m.feather))));
            return format!("<g filter=\"url(#{blur})\">{picture}</g>");
        }
        picture
    }

    // ------------------------------------------------------------ content

    fn content(&mut self, l: &Layer) -> Drawn {
        let vectors = match &l.content {
            LayerContent::Shape(s) => self.shape(s, l.fill_opacity),
            LayerContent::Fill(f) => {
                let d = self.canvas();
                let bounds = self.doc.bounds();
                self.paint("fill", f, bounds, l.fill_opacity).map(|p| Drawn::Vector {
                    body: format!("<path{p} d=\"{d}\"/>"),
                    outline: Some(Outline { data: d, even_odd: false, bounds }),
                    opaque: l.fill_opacity >= 0.9995 && matches!(f, Fill::Solid(c) if c.alpha >= 1.0),
                })
            }
            LayerContent::Text(t) => self.text(t, l.fill_opacity),
            LayerContent::Smart(s) if s.smart_filters.iter().all(|f| !f.visible) && s.warp.is_none() && s.perspective.is_none() && s.stack_mode.is_none() => {
                self.inner_svg(&s.source, &s.transform, l.fill_opacity)
            }
            _ => None,
        };
        if let Some(v) = vectors {
            return v;
        }
        let picture = self.own_pixels(l);
        if picture.is_empty() {
            return Drawn::Nothing;
        }
        if !matches!(l.content, LayerContent::Raster(_) | LayerContent::Smart(_)) {
            self.notes.push(format!("\"{}\" is a picture: SVG has no equal for its fill or its type", l.name));
        }
        Drawn::Picture(picture)
    }

    /// The layer's content alone, drawn by the engine.
    fn own_pixels(&mut self, l: &Layer) -> String {
        let mut own = bare(l);
        own.effects.enabled = false;
        self.picture(vec![own])
    }

    fn shape(&mut self, s: &photal_doc::ShapeLayer, opacity: f32) -> Option<Drawn> {
        if s.path.is_empty() {
            return Some(Drawn::Nothing);
        }
        if s.has_soft_mask() || !finite(&s.path) {
            return None;
        }
        let b = s.path.control_bounds()?;
        let bounds = Rect::new(b.0.floor() as i32, b.1.floor() as i32, b.2.ceil() as i32, b.3.ceil() as i32);
        let one = self.outline(&s.path);
        let mut body = String::new();
        let mut opaque = false;
        let fill = match &s.fill {
            Some(f) => Some(self.paint("fill", f, bounds, opacity)?),
            None => None,
        };
        let stroke = match s.stroke.as_ref().filter(|k| k.width > 0.0 && k.opacity > 0.0) {
            Some(k) => Some((k, self.paint("stroke", &k.paint, bounds, k.opacity * opacity)?)),
            None => None,
        };
        let Some(o) = one else {
            // United, cut or crossed parts: painted through a mask of their area. A stroke would follow the united outline.
            if stroke.is_some() {
                return None;
            }
            let area = self.area(&s.path)?;
            let mask = self.mask(&area, false);
            let d = self.canvas();
            let body = fill.map(|p| format!("<path mask=\"url(#{mask})\"{p} d=\"{d}\"/>")).unwrap_or_default();
            return Some(Drawn::Vector { body, outline: None, opaque: false });
        };
        let rule = Self::rule(o.even_odd);
        let closed = s.path.subpaths.iter().all(|p| p.closed);
        if let (Some(f), Some((k, st))) = (&fill, &stroke)
            && (k.align == StrokeAlign::Center || !closed)
        {
            let line = self.line(k, 1.0)?;
            body = format!("<path{f}{rule}{st}{line} d=\"{}\"/>", o.data);
        } else {
            if let Some(f) = &fill {
                let _ = write!(body, "<path{f}{rule} d=\"{}\"/>", o.data);
            }
            if let Some((k, st)) = &stroke {
                let sided = closed && k.align != StrokeAlign::Center;
                let line = self.line(k, if sided { 2.0 } else { 1.0 })?;
                let held = match (sided, k.align) {
                    (true, StrokeAlign::Inside) => format!(" clip-path=\"url(#{})\"", self.clip(&o.data, o.even_odd)),
                    (true, StrokeAlign::Outside) => format!(" mask=\"url(#{})\"", self.outside(&o)),
                    _ => String::new(),
                };
                let _ = write!(body, "<path fill=\"none\"{st}{line}{held} d=\"{}\"/>", o.data);
            }
        }
        if let Some(Fill::Solid(c)) = &s.fill {
            opaque = c.alpha * opacity >= 0.9995;
        }
        // A stroke that reaches past the fill makes the area more than the outline.
        let outline = (stroke.as_ref().is_none_or(|(k, _)| closed && k.align == StrokeAlign::Inside) && s.fill.is_some()).then_some(o);
        Some(Drawn::Vector { body, outline, opaque })
    }

    /// Everything but the outline.
    fn outside(&mut self, o: &Outline) -> String {
        let body = format!("<path fill=\"#fff\" d=\"{}\"/><path{} d=\"{}\"/>", self.canvas(), Self::rule(o.even_odd), o.data);
        self.mask(&body, false)
    }

    fn line(&self, k: &ShapeStroke, times: f64) -> Option<String> {
        if k.validate().is_err() {
            return None;
        }
        let mut s = String::new();
        let width = f64::from(k.width) * times;
        if (width - 1.0).abs() > 1e-6 {
            let _ = write!(s, " stroke-width=\"{}\"", self.n(width));
        }
        match k.cap {
            LineCap::Butt => {}
            LineCap::Round => s.push_str(" stroke-linecap=\"round\""),
            LineCap::Square => s.push_str(" stroke-linecap=\"square\""),
        }
        match k.join {
            LineJoin::Miter if (k.miter_limit - 4.0).abs() > 0.01 => {
                let _ = write!(s, " stroke-miterlimit=\"{}\"", self.n(f64::from(k.miter_limit)));
            }
            LineJoin::Miter => {}
            LineJoin::Round => s.push_str(" stroke-linejoin=\"round\""),
            LineJoin::Bevel => s.push_str(" stroke-linejoin=\"bevel\""),
        }
        if !k.dashes.is_empty() {
            let d: Vec<String> = k.dashes.iter().map(|d| self.n(f64::from(d * k.width))).collect();
            let _ = write!(s, " stroke-dasharray=\"{}\"", d.join(" "));
            if k.dash_offset != 0.0 {
                let _ = write!(s, " stroke-dashoffset=\"{}\"", self.n(f64::from(k.dash_offset * k.width)));
            }
        }
        Some(s)
    }

    // ------------------------------------------------------------ type

    fn text(&mut self, t: &TextLayer, opacity: f32) -> Option<Drawn> {
        if t.text.trim().is_empty() {
            return Some(Drawn::Nothing);
        }
        if !t.transform.m.iter().all(|v| v.is_finite()) || matches!(t.shape, photal_doc::text::TextShape::Path { .. }) || t.warp.is_some() {
            return None;
        }
        let layout = {
            let mut engine = photal_text::shared().lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            engine.layout(t, self.doc.resolution_dpi)
        };
        if layout.styles.iter().any(|s| s.underline || s.strikethrough) {
            return None;
        }
        let glyphs = photal_text::render::glyph_outlines(&layout, &t.transform, None);
        if glyphs.is_empty() {
            return None;
        }
        let grow = t.transform.m[0].hypot(t.transform.m[1]);
        // One path for each colour in a row, and for the thickening of a face without its bold.
        let mut parts: Vec<(usize, f64, String)> = Vec::new();
        let mut b = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
        let same = |a: usize, c: usize| layout.styles.get(a).map(|s| s.color) == layout.styles.get(c).map(|s| s.color);
        for g in &glyphs {
            let placed = layout.glyphs.get(g.glyph_index)?;
            let face = layout.faces.get(placed.face as usize)?;
            let bold = face.embolden || layout.styles.get(g.style as usize).is_some_and(|s| s.faux_bold);
            let thick = if bold { f64::from(photal_text::render::faux_bold_radius(face.size_px)) * 2.0 * grow } else { 0.0 };
            let d = self.glyph(&g.elements, &mut b)?;
            match parts.last_mut() {
                Some(p) if same(p.0, g.style as usize) && (p.1 - thick).abs() < 1e-6 => p.2.push_str(&d),
                _ => parts.push((g.style as usize, thick, d)),
            }
        }
        if b.0 > b.2 {
            return Some(Drawn::Nothing);
        }
        let spare = parts.iter().map(|p| p.1).fold(0.0, f64::max) / 2.0;
        let bounds = Rect::new((b.0 - spare).floor() as i32, (b.1 - spare).floor() as i32, (b.2 + spare).ceil() as i32, (b.3 + spare).ceil() as i32);
        let colour = |i: usize| layout.styles.get(i).map_or(Color::BLACK, |s| s.color);
        let opaque = opacity >= 0.9995 && parts.iter().all(|p| colour(p.0).alpha >= 1.0);
        let mut body = String::new();
        let live = self.opts.live_text && t.orientation == photal_doc::text::Orientation::Horizontal;
        if live {
            body = self.live(t, &layout, opacity);
        } else {
            for (style, thick, d) in &parts {
                let fill = self.flat("fill", &colour(*style), opacity);
                let line = if *thick > 0.0 {
                    format!("{} stroke-width=\"{}\" stroke-linejoin=\"round\"", self.flat("stroke", &colour(*style), opacity), self.n(*thick))
                } else {
                    String::new()
                };
                let _ = write!(body, "<path{fill}{line} d=\"{d}\"/>");
            }
        }
        let mut data: String = parts.iter().map(|p| p.2.as_str()).collect();
        // Underlines and strikes, which live type writes as its own.
        if !live {
            for r in &layout.decorations {
                let mut d = String::from("M");
                for (i, (x, y)) in [(r.x0, r.y0), (r.x1, r.y0), (r.x1, r.y1), (r.x0, r.y1)].into_iter().enumerate() {
                    if i > 0 {
                        d.push('L');
                    }
                    let p = t.transform.apply(photal_geom::Point { x: f64::from(x), y: f64::from(y) });
                    self.point(&mut d, (p.x, p.y));
                }
                d.push('Z');
                let _ = write!(body, "<path{} d=\"{d}\"/>", self.flat("fill", &colour(r.style as usize), opacity));
                data.push_str(&d);
            }
        }
        Some(Drawn::Vector { body, outline: (spare == 0.0).then_some(Outline { data, even_odd: false, bounds }), opaque })
    }

    fn glyph(&self, elements: &[photal_text::render::PathEl], b: &mut (f64, f64, f64, f64)) -> Option<String> {
        use photal_text::render::PathEl;
        let mut out = String::new();
        let mut reach = |p: &[f64; 2]| {
            *b = (b.0.min(p[0]), b.1.min(p[1]), b.2.max(p[0]), b.3.max(p[1]));
            p[0].is_finite() && p[1].is_finite()
        };
        for e in elements {
            let (letter, points): (char, Vec<&[f64; 2]>) = match e {
                PathEl::MoveTo(p) => ('M', vec![p]),
                PathEl::LineTo(p) => ('L', vec![p]),
                PathEl::QuadTo(c, p) => ('Q', vec![c, p]),
                PathEl::CurveTo(a, c, p) => ('C', vec![a, c, p]),
                PathEl::Close => {
                    out.push('Z');
                    continue;
                }
            };
            out.push(letter);
            for p in points {
                if !reach(p) {
                    return None;
                }
                self.point(&mut out, (p[0], p[1]));
            }
        }
        Some(out)
    }

    /// The type as `<text>`: a line each at its place, in the font's own name.
    fn live(&self, t: &TextLayer, layout: &photal_text::TextLayout, opacity: f32) -> String {
        let m = t.transform.m.map(|v| self.n(v));
        let mut out = format!("<g transform=\"matrix({})\">", m.join(" "));
        for (i, line) in layout.lines.iter().enumerate() {
            let mut clusters: Vec<_> = layout.clusters.iter().filter(|c| c.line == i).collect();
            clusters.sort_by_key(|c| c.range.start);
            if clusters.is_empty() {
                continue;
            }
            let left = clusters.iter().map(|c| c.x).fold(f32::MAX, f32::min);
            let right = clusters.iter().map(|c| c.x + c.advance).fold(f32::MIN, f32::max);
            let rtl = clusters.iter().filter(|c| c.rtl).count() * 2 > clusters.len();
            let mut runs: Vec<(usize, String)> = Vec::new();
            for c in &clusters {
                let style =
                    layout.glyph_ranges.iter().position(|r| c.range.contains(&r.start)).and_then(|i| layout.glyphs.get(i)).map_or(0, |g| g.style as usize);
                let words = t.text.get(c.range.clone()).unwrap_or_default();
                match runs.last_mut() {
                    Some(r) if r.0 == style => r.1.push_str(words),
                    _ => runs.push((style, words.to_string())),
                }
            }
            let (x, dir) = if rtl { (right, " direction=\"rtl\"") } else { (left, "") };
            let _ = write!(out, "<text x=\"{}\" y=\"{}\"{dir} xml:space=\"preserve\">", self.n(f64::from(x)), self.n(f64::from(line.baseline)));
            for (style, words) in runs {
                let Some(s) = layout.styles.get(style) else { continue };
                let size = layout.glyphs.iter().find(|g| g.style as usize == style).and_then(|g| layout.faces.get(g.face as usize)).map_or(16.0, |f| f.size_px);
                let mut slant = if s.italic { " font-style=\"italic\"" } else { "" }.to_string();
                match (s.underline, s.strikethrough) {
                    (true, true) => slant.push_str(" text-decoration=\"underline line-through\""),
                    (true, false) => slant.push_str(" text-decoration=\"underline\""),
                    (false, true) => slant.push_str(" text-decoration=\"line-through\""),
                    _ => {}
                }
                let _ = write!(
                    out,
                    "<tspan font-family=\"{}\" font-size=\"{}\" font-weight=\"{}\"{slant}{}>{}</tspan>",
                    escaped(&s.font_family),
                    self.n(f64::from(size)),
                    s.weight,
                    self.flat("fill", &s.color, opacity),
                    escaped(words.trim_end_matches(['\n', '\r']))
                );
            }
            out.push_str("</text>");
        }
        out.push_str("</g>");
        out
    }

    // ------------------------------------------------------------ a picture that is itself vectors

    /// An SVG inside a smart object stays vectors: its own layers, at the smart object's place.
    fn inner_svg(&mut self, source: &SmartSource, m: &Affine, opacity: f32) -> Option<Drawn> {
        let SmartSource::Embedded { bytes, .. } = source else { return None };
        if self.depth >= MAX_DEPTH || !crate::svg::is_svg(bytes) || !m.m.iter().all(|v| v.is_finite()) {
            return None;
        }
        let inner = crate::svg::import_svg("inside.svg", bytes).ok()?;
        let mut moved = inner.document.layers;
        if !inner.warnings.is_empty() || !moved.iter_mut().all(|l| place(l, m)) {
            return None;
        }
        self.depth += 1;
        let quiet = photal_raster::Interrupt::default();
        let body = self.siblings(&moved, &quiet);
        self.depth -= 1;
        let mut body = body.ok()?;
        if opacity < 0.9995 {
            body = format!("<g opacity=\"{}\">{body}</g>", self.f(f64::from(opacity)));
        }
        Some(Drawn::Vector { body, outline: None, opaque: false })
    }

    // ------------------------------------------------------------ effects

    fn filter(&mut self, body: &str) -> String {
        let (w, h) = (self.doc.size.width, self.doc.size.height);
        self.define(format!("filter {body}"), |id| {
            format!("<filter id=\"{id}\" filterUnits=\"userSpaceOnUse\" x=\"0\" y=\"0\" width=\"{w}\" height=\"{h}\" color-interpolation-filters=\"sRGB\">{body}</filter>")
        })
    }

    /// Pixels stay pixels: what covers them is drawn into them, and only what falls outside them is a filter.
    fn styled_pixels(&mut self, l: &Layer, mut body: String, all: &[&Effect]) -> String {
        let source = body.clone();
        let cast = |e: &Effect| match e {
            Effect::DropShadow(s) => blend_name(s.common.blend).is_some() && s.noise <= 0.0,
            Effect::OuterGlow(g) => blend_name(g.common.blend).is_some() && matches!(g.paint, FxPaint::Color(_)) && g.noise <= 0.0,
            _ => false,
        };
        let mut under = String::new();
        for e in all {
            match e {
                Effect::DropShadow(s) if cast(e) => {
                    let f = self.drop_shadow(s, s.knocks_out);
                    under.insert_str(0, &self.over(&source, &f, s.common.blend, 1.0));
                }
                Effect::OuterGlow(g) if cast(e) => {
                    let f = self.outer_glow(g, true);
                    under.push_str(&self.over(&source, &f, g.common.blend, 1.0));
                }
                _ => {}
            }
        }
        if all.iter().any(|e| !cast(e)) {
            let mut whole = bare(l);
            whole.effects.items.retain(|e| !cast(e));
            body = self.picture(vec![whole]);
        }
        format!("{under}{body}")
    }

    /// The content with the layer's effects around and over it.
    fn styled(&mut self, l: &Layer, drawn: Drawn) -> String {
        let (mut body, outline, opaque, vector) = match drawn {
            Drawn::Vector { body, outline, opaque } => (body, outline, opaque, true),
            Drawn::Picture(p) => (p, None, false, false),
            Drawn::Nothing => return String::new(),
        };
        let all: Vec<&Effect> = effects(l).collect();
        if all.is_empty() {
            return body;
        }
        // The area everything is cast from: the content as it is, whatever covers it after.
        let source = body.clone();
        if !vector && !self.opts.flat {
            return self.styled_pixels(l, body, &all);
        }
        let mut picture = Vec::new();
        // Colours first, so that a covered fill is written once, in its last colour.
        for e in &all {
            match e {
                Effect::ColorOverlay { common, color } if blend_name(common.blend).is_some() => {
                    let whole = common.opacity * color.alpha >= 0.9995 && matches!(common.blend, BlendMode::Normal);
                    if let Some(o) = outline.as_ref().filter(|_| whole && opaque) {
                        body = format!("<path{}{} d=\"{}\"/>", self.flat("fill", color, 1.0), Self::rule(o.even_odd), o.data);
                    } else {
                        let flood = self.flood(color, 1.0);
                        let f = self.filter(&format!("{flood}<feComposite operator=\"in\" in2=\"SourceAlpha\"/>"));
                        let over = self.over(&source, &f, common.blend, common.opacity);
                        body = if whole { over } else { format!("{body}{over}") };
                    }
                }
                Effect::GradientOverlay { common, gradient, interpolation: None, .. } if blend_name(common.blend).is_some() => {
                    let painted = outline.as_ref().and_then(|o| Some((o.clone(), self.overlay_paint("fill", gradient, o.bounds, common.opacity)?)));
                    match painted {
                        Some((o, p)) => {
                            let path = format!("<path{p}{} d=\"{}\"/>", Self::rule(o.even_odd), o.data);
                            let plain = matches!(common.blend, BlendMode::Normal);
                            let solid = plain
                                && opaque
                                && common.opacity >= 0.9995
                                && gradient.opacity_stops.iter().all(|s| s.1 >= 1.0)
                                && gradient.stops.iter().all(|s| s.1.alpha >= 1.0);
                            if solid {
                                body = path;
                            } else {
                                let style =
                                    if plain { String::new() } else { format!(" style=\"mix-blend-mode:{}\"", blend_name(common.blend).unwrap_or_default()) };
                                let _ = write!(body, "<g{style}>{path}</g>");
                            }
                        }
                        None => picture.push(*e),
                    }
                }
                Effect::PatternOverlay { .. } | Effect::Satin(_) | Effect::BevelEmboss(_) | Effect::ColorOverlay { .. } | Effect::GradientOverlay { .. } => {
                    picture.push(*e)
                }
                _ => {}
            }
        }
        for e in &all {
            match e {
                Effect::InnerShadow(s) if blend_name(s.common.blend).is_some() && s.noise <= 0.0 => {
                    let f = self.inner_shadow(s);
                    let _ = write!(body, "{}", self.over(&source, &f, s.common.blend, 1.0));
                }
                Effect::InnerGlow(g)
                    if blend_name(g.common.blend).is_some() && matches!(g.paint, FxPaint::Color(_)) && g.noise <= 0.0 && g.source == GlowSource::Edge =>
                {
                    let f = self.inner_glow(g);
                    let _ = write!(body, "{}", self.over(&source, &f, g.common.blend, 1.0));
                }
                Effect::InnerShadow(_) | Effect::InnerGlow(_) => picture.push(*e),
                _ => {}
            }
        }
        let mut under = String::new();
        for e in &all {
            match e {
                Effect::DropShadow(s) if blend_name(s.common.blend).is_some() && s.noise <= 0.0 => {
                    let f = self.drop_shadow(s, s.knocks_out && !opaque);
                    under.insert_str(0, &self.over(&source, &f, s.common.blend, 1.0));
                }
                Effect::OuterGlow(g) if blend_name(g.common.blend).is_some() && matches!(g.paint, FxPaint::Color(_)) && g.noise <= 0.0 => {
                    let f = self.outer_glow(g, !opaque);
                    under.push_str(&self.over(&source, &f, g.common.blend, 1.0));
                }
                Effect::DropShadow(_) | Effect::OuterGlow(_) => picture.push(*e),
                Effect::Stroke(s) => match self.stroke_fx(s, outline.as_ref(), &source) {
                    Some((true, line)) => under.push_str(&line),
                    Some((false, line)) => body.push_str(&line),
                    None => picture.push(*e),
                },
                _ => {}
            }
        }
        if !picture.is_empty() {
            let names: Vec<&str> = picture.iter().map(|e| e.label()).collect();
            if self.opts.flat {
                self.notes.push(format!("\"{}\": {} left out", l.name, names.join(", ")));
            } else {
                body.push_str(&self.effects_alone(l, &picture));
                self.notes.push(format!(
                    "\"{}\": {} {} a picture over its {}",
                    l.name,
                    names.join(", "),
                    if names.len() == 1 { "is" } else { "are" },
                    if vector { "vector shape" } else { "pixels" }
                ));
            }
        }
        format!("{under}{body}")
    }

    /// `source` again through a filter, blended as asked.
    fn over(&mut self, source: &str, filter: &str, blend: BlendMode, opacity: f32) -> String {
        let name = blend_name(blend).unwrap_or_default();
        let style = if name.is_empty() { String::new() } else { format!(" style=\"mix-blend-mode:{name}\"") };
        let o = if opacity < 0.9995 { format!(" opacity=\"{}\"", self.f(f64::from(opacity))) } else { String::new() };
        // The colours of the source do not matter here, only its cover: written once, used by every effect.
        let id = self.define(format!("cover {source}"), |id| format!("<g id=\"{id}\">{source}</g>"));
        format!("<g{style}{o} filter=\"url(#{filter})\"><use href=\"#{id}\"/></g>")
    }

    fn flood(&self, c: &Color, opacity: f32) -> String {
        let rgb = c.to_rgb();
        let o = c.alpha * opacity;
        let o = if o < 0.9995 { format!(" flood-opacity=\"{}\"", self.f(f64::from(o))) } else { String::new() };
        format!("<feFlood flood-color=\"{}\"{o}/>", hex([rgb[0], rgb[1], rgb[2]]))
    }

    /// Light falls from the document's angle, or the effect's own.
    fn far(&self, s: &Shadow) -> (f64, f64) {
        let angle = if s.use_global_light { self.doc.global_light.angle } else { s.angle };
        let a = f64::from(angle).to_radians();
        ((-a.cos() * f64::from(s.distance)).round(), (a.sin() * f64::from(s.distance)).round())
    }

    /// The cover grown by the spread, softened by the rest of the size.
    fn soft(&self, size: f32, spread: f32, from: &str) -> String {
        let grow = f64::from(size) * f64::from(spread.clamp(0.0, 1.0));
        let blur = (f64::from(size) - grow) * SIGMA;
        let mut s = String::new();
        let mut of = format!(" in=\"{from}\"");
        if grow > 0.05 {
            let _ = write!(s, "<feMorphology operator=\"dilate\" radius=\"{}\"{of}/>", self.n(grow));
            of.clear();
        }
        if blur > 0.05 || s.is_empty() {
            let _ = write!(s, "<feGaussianBlur stdDeviation=\"{}\"{of}/>", self.n(blur));
        }
        s
    }

    fn drop_shadow(&mut self, s: &Shadow, knocked: bool) -> String {
        let (dx, dy) = self.far(s);
        let mut f = self.soft(s.size, s.spread, "SourceAlpha");
        if (dx, dy) != (0.0, 0.0) {
            let _ = write!(f, "<feOffset dx=\"{}\" dy=\"{}\"/>", self.n(dx), self.n(dy));
        }
        self.tinted(f, &s.color, s.common.opacity, if knocked { Some("out") } else { None })
    }

    fn outer_glow(&mut self, g: &Glow, knocked: bool) -> String {
        let f = self.soft(g.size, g.spread, "SourceAlpha");
        let FxPaint::Color(c) = &g.paint else { return self.filter(&f) };
        self.tinted(f, &c.clone(), g.common.opacity, if knocked { Some("out") } else { None })
    }

    /// The softened cover in one colour; `held` keeps it in or out of the source.
    fn tinted(&mut self, soft: String, c: &Color, opacity: f32, held: Option<&str>) -> String {
        let mut f = soft;
        f = match f.rfind("/>") {
            Some(i) => format!("{} result=\"s\"/>", &f[..i]),
            None => f,
        };
        let _ = write!(f, "{}<feComposite operator=\"in\" in2=\"s\"/>", self.flood(c, opacity));
        if let Some(way) = held {
            let _ = write!(f, "<feComposite operator=\"{way}\" in2=\"SourceAlpha\"/>");
        }
        self.filter(&f)
    }

    fn inner_shadow(&mut self, s: &Shadow) -> String {
        let (dx, dy) = self.far(s);
        let mut f = String::from("<feFlood result=\"b\"/><feComposite operator=\"out\" in=\"b\" in2=\"SourceAlpha\" result=\"i\"/>");
        f.push_str(&self.soft(s.size, s.spread, "i"));
        if (dx, dy) != (0.0, 0.0) {
            let _ = write!(f, "<feOffset dx=\"{}\" dy=\"{}\"/>", self.n(dx), self.n(dy));
        }
        self.tinted(f, &s.color, s.common.opacity, Some("in"))
    }

    fn inner_glow(&mut self, g: &Glow) -> String {
        let mut f = String::from("<feFlood result=\"b\"/><feComposite operator=\"out\" in=\"b\" in2=\"SourceAlpha\" result=\"i\"/>");
        f.push_str(&self.soft(g.size, g.spread, "i"));
        let FxPaint::Color(c) = &g.paint else { return self.filter(&f) };
        self.tinted(f, &c.clone(), g.common.opacity, Some("in"))
    }

    /// A stroke effect as a line on the outline; true when it goes under the content.
    fn stroke_fx(&mut self, s: &StrokeFx, outline: Option<&Outline>, source: &str) -> Option<(bool, String)> {
        let name = blend_name(s.common.blend)?;
        let style = if name.is_empty() { String::new() } else { format!(" style=\"mix-blend-mode:{name}\"") };
        let size = f64::from(s.size);
        let Some(o) = outline else {
            // Around a picture or a group only a plain outside line has an equal: its cover grown.
            let FxPaint::Color(c) = &s.paint else { return None };
            if s.position != StrokePosition::Outside {
                return None;
            }
            let f = format!("<feMorphology operator=\"dilate\" radius=\"{}\" in=\"SourceAlpha\"/>", self.n(size));
            let f = self.tinted(f, &c.clone(), s.common.opacity, Some("out"));
            return Some((false, self.over(source, &f, s.common.blend, 1.0)));
        };
        let paint = match &s.paint {
            FxPaint::Color(c) => self.flat("stroke", c, s.common.opacity),
            FxPaint::Gradient(g) => {
                let r = if s.position == StrokePosition::Outside { size.ceil() as i32 } else { 0 };
                let b = Rect::new(o.bounds.x0 - r, o.bounds.y0 - r, o.bounds.x1 + r, o.bounds.y1 + r);
                self.overlay_paint("stroke", g, b, s.common.opacity)?
            }
            _ => return None,
        };
        let width = |k: f64| format!(" stroke-width=\"{}\" stroke-linejoin=\"round\"", self.n(size * k));
        Some(match s.position {
            StrokePosition::Center => (false, format!("<path fill=\"none\"{paint}{}{style} d=\"{}\"/>", width(1.0), o.data)),
            StrokePosition::Inside => {
                let w = width(2.0);
                let clip = self.clip(&o.data, o.even_odd);
                (false, format!("<path fill=\"none\"{paint}{w} clip-path=\"url(#{clip})\"{style} d=\"{}\"/>", o.data))
            }
            StrokePosition::Outside => {
                let w = width(2.0);
                let mask = self.outside(o);
                (false, format!("<path fill=\"none\"{paint}{w} mask=\"url(#{mask})\"{style} d=\"{}\"/>", o.data))
            }
        })
    }

    /// What `wanted` effects add over the layer without them, as the least cover that gives the same colours.
    fn effects_alone(&mut self, l: &Layer, wanted: &[&Effect]) -> String {
        let area = self.doc.bounds();
        let mut with = bare(l);
        with.mask = None;
        with.vector_mask = None;
        let mut without = with.clone();
        without.effects.items.retain(|e| !wanted.contains(&e));
        let draw = |l: Layer| {
            let mut d = self.doc.clone();
            d.layers = vec![l];
            pixels(&photal_compose::flatten_to_surface(&d, PixelFormat::RGBA8, None), area)
        };
        let (a, b) = (draw(without), draw(with));
        let mut px = Vec::with_capacity(a.len());
        for (p, q) in a.as_chunks::<4>().0.iter().zip(b.as_chunks::<4>().0) {
            if p == q {
                px.extend([0; 4]);
                continue;
            }
            let (pa, qa) = (f32::from(p[3]) / 255.0, f32::from(q[3]) / 255.0);
            // In colour times cover: q = p (1 - k) + c.
            let prem = |v: &[u8; 4], i: usize| f32::from(v[i]) / 255.0 * f32::from(v[3]) / 255.0;
            let mut k = if pa < 0.999 { ((qa - pa) / (1.0 - pa)).clamp(0.0, 1.0) } else { 0.0 };
            for i in 0..3 {
                let (u, v) = (prem(p, i), prem(q, i));
                // The colour laid on may be at most white and at least black.
                let need = if v > u {
                    if pa > u { (v - u) / (1.0 - u).max(1e-4) } else { 0.0 }
                } else if u > 0.0 {
                    (u - v) / u
                } else {
                    0.0
                };
                k = k.max(need.clamp(0.0, 1.0));
            }
            let k8 = (k * 255.0).ceil().min(255.0);
            let k = k8 / 255.0;
            for i in 0..3 {
                let c = if k > 0.0 { (prem(q, i) - prem(p, i) * (1.0 - k)) / k } else { 0.0 };
                px.push((c.clamp(0.0, 1.0) * 255.0).round() as u8);
            }
            px.push(k8 as u8);
        }
        self.image(&px, area.width(), area.height(), "")
    }
}

/// Straight 8-bit RGBA of `r`.
fn pixels(s: &photal_raster::Surface, r: Rect) -> Vec<u8> {
    let mut out = vec![[0u8; 4]; r.width() as usize * r.height() as usize];
    s.read_rgba8_into(r, &mut out);
    out.into_flattened()
}

fn effects(l: &Layer) -> impl Iterator<Item = &Effect> {
    l.effects.items.iter().filter(move |e| l.effects.enabled && e.enabled())
}

/// The layer alone on nothing: full, in normal blending.
fn bare(l: &Layer) -> Layer {
    let mut b = l.clone();
    (b.visible, b.clipped, b.opacity, b.blend) = (true, false, 1.0, if l.is_group() { BlendMode::PassThrough } else { BlendMode::Normal });
    b.mask = None;
    b.vector_mask = None;
    b
}

/// Whether the layer reads what is under it in a way SVG has no word for.
fn needs_backdrop(l: &Layer) -> bool {
    matches!(l.content, LayerContent::Adjustment(_))
        || blend_name(l.blend).is_none()
        || special_blending(l)
        || l.children().is_some_and(|c| c.iter().any(|l| l.visible && needs_backdrop(l)))
}

/// Moves a layer of vectors by `m`; false when it holds something that cannot be.
fn place(l: &mut Layer, m: &Affine) -> bool {
    if l.mask.is_some() || effects(l).next().is_some() {
        return false;
    }
    if let Some(v) = &mut l.vector_mask {
        v.path = v.path.transform(m);
    }
    let grow = (m.m[0].hypot(m.m[1]) * m.m[2].hypot(m.m[3])).sqrt();
    let even = (m.m[0].hypot(m.m[1]) - m.m[2].hypot(m.m[3])).abs() < grow * 1e-3;
    match &mut l.content {
        LayerContent::Group(g) => g.children.iter_mut().all(|c| place(c, m)),
        LayerContent::Shape(s) => {
            let plain = |f: &Fill| matches!(f, Fill::Solid(_));
            if !s.fill.iter().chain(s.stroke.iter().map(|k| &k.paint)).all(plain) || (s.stroke.is_some() && !even) {
                return false;
            }
            s.path = s.path.transform(m);
            if let Some(k) = &mut s.stroke {
                k.width = (f64::from(k.width) * grow) as f32;
            }
            s.live = None;
            s.cache = None;
            true
        }
        _ => false,
    }
}

/// A picture inside the file: a PNG, or, where that is clearly smaller, a JPEG with its cover as a grey PNG beside it.
fn data_uri(rgba: &[u8], w: u32, h: u32) -> Option<(String, Option<String>)> {
    use photal_codecs::{ChannelLayout, EncodeOptions, Format, Image, encode};
    let uri = |kind: &str, b: &[u8]| format!("data:image/{kind};base64,{}", base64::engine::general_purpose::STANDARD.encode(b));
    let px = rgba.as_chunks::<4>().0;
    let png = encode(&Image::from_u8(w, h, ChannelLayout::Rgba, rgba.to_vec()).ok()?, Format::Png, &EncodeOptions::default()).ok()?;
    let opaque = px.iter().all(|p| p[3] == 255);
    let photo = || -> Option<(Vec<u8>, Option<Vec<u8>>)> {
        // Under a clear pixel lies the picture's mean, which costs the JPEG least.
        let seen = px.iter().filter(|p| p[3] > 0).count().max(1) as u64;
        let mean = [0, 1, 2].map(|i| (px.iter().filter(|p| p[3] > 0).map(|p| u64::from(p[i])).sum::<u64>() / seen) as u8);
        let rgb: Vec<u8> = px.iter().flat_map(|p| if p[3] == 0 { mean } else { [p[0], p[1], p[2]] }).collect();
        let jpeg =
            encode(&Image::from_u8(w, h, ChannelLayout::Rgb, rgb).ok()?, Format::Jpeg, &EncodeOptions { jpeg_quality: 92, ..Default::default() }).ok()?;
        if opaque {
            return Some((jpeg, None));
        }
        let cover = Image::from_u8(w, h, ChannelLayout::Gray, px.iter().map(|p| p[3]).collect()).ok()?;
        Some((jpeg, Some(encode(&cover, Format::Png, &EncodeOptions::default()).ok()?)))
    };
    // Small pictures and drawings stay exact.
    let smaller = photo().filter(|(j, c)| j.len() + c.as_ref().map_or(0, Vec::len) < png.len() / 2 && png.len() > 20_000);
    Some(match smaller {
        Some((j, c)) => (uri("jpeg", &j), c.map(|c| uri("png", &c))),
        None => (uri("png", &png), None),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use photal_color::SampleType;
    use photal_geom::Size;

    fn shape(name: &str, path: Path, fill: Fill) -> Layer {
        Layer::new(name, LayerContent::Shape(photal_doc::ShapeLayer { path, fill: Some(fill), ..Default::default() }))
    }

    fn mark() -> Document {
        let mut doc = Document::new("mark", Size { width: 120, height: 90 }, ColorMode::Rgb, SampleType::U8);
        let mut over = shape("over", photal_vector::shapes::ellipse(40.0, 20.0, 60.0, 60.0), Fill::Solid(Color::rgb(0.1, 0.4, 0.9)));
        over.opacity = 0.6;
        over.blend = BlendMode::Multiply;
        doc.layers =
            vec![shape("</svg><script>alert(1)</script>", photal_vector::shapes::rect(10.0, 12.0, 70.0, 50.0), Fill::Solid(Color::rgb(0.9, 0.3, 0.1))), over];
        doc
    }

    fn bevel() -> Effect {
        use photal_doc::effects::FxCommon;
        Effect::BevelEmboss(photal_doc::Bevel {
            enabled: true,
            style: photal_doc::BevelStyle::InnerBevel,
            technique: photal_doc::BevelTechnique::Smooth,
            depth: 1.0,
            up: true,
            size: 5.0,
            soften: 0.0,
            angle: 120.0,
            altitude: 30.0,
            use_global_light: false,
            gloss_contour: photal_doc::Contour::Linear,
            gloss_anti_alias: false,
            highlight: FxCommon::new(BlendMode::Screen, 0.75),
            highlight_color: Color::WHITE,
            shadow: FxCommon::new(BlendMode::Multiply, 0.75),
            shadow_color: Color::BLACK,
            contour: None,
            texture: None,
        })
    }

    fn written(doc: &Document, opts: SvgOptions) -> String {
        String::from_utf8(export(doc, opts, &photal_raster::Interrupt::NONE).unwrap().bytes).unwrap()
    }

    fn error(a: &Document, b: &Document) -> f64 {
        let draw = |d: &Document| pixels(&photal_compose::flatten_to_surface(d, PixelFormat::RGBA8, None), a.bounds());
        // Seen on white: the colour under a clear pixel says nothing.
        let seen = |v: Vec<u8>| {
            v.as_chunks::<4>().0.iter().flat_map(|p| [0, 1, 2].map(|i| 255.0 + (f64::from(p[i]) - 255.0) * f64::from(p[3]) / 255.0)).collect::<Vec<f64>>()
        };
        let (x, y) = (seen(draw(a)), seen(draw(b)));
        x.iter().zip(&y).map(|(p, q)| (p - q).abs()).sum::<f64>() / x.len() as f64
    }

    #[test]
    fn a_plain_mark_is_vectors_alone_and_draws_the_same() {
        let doc = mark();
        let svg = written(&doc, Default::default());
        assert!(!svg.contains("<image") && !svg.contains("<script") && svg.len() < 700, "{svg}");
        let back = crate::import("mark.svg", svg.as_bytes()).unwrap().document;
        // A shape made here has not been drawn yet, so the pixels are looked at, and what was read is written once more.
        let seen = pixels(&photal_compose::flatten_to_surface(&back, PixelFormat::RGBA8, None), back.bounds());
        let at = |x: usize, y: usize| &seen[(y * 120 + x) * 4..][..4];
        assert_eq!((at(20, 20), at(2, 2)[3]), (&[230, 77, 26, 255][..], 0));
        // 0.6 of blue multiplied onto the orange.
        let both = [0.9, 0.3, 0.1].iter().zip([0.1, 0.4, 0.9]).map(|(u, o): (&f64, f64)| ((u * 0.4 + u * o * 0.6) * 255.0).round());
        assert!(at(70, 50).iter().zip(both).all(|(p, q)| (f64::from(*p) - q).abs() <= 2.0), "{:?}", at(70, 50));
        let again = crate::import("again.svg", written(&back, Default::default()).as_bytes()).unwrap().document;
        assert!(error(&back, &again) < 1.0, "{}", error(&back, &again));
    }

    #[test]
    fn type_with_markup_in_it_stays_type() {
        let mut doc = mark();
        let mut t = TextLayer { text: "<b onload=\"x\">&\u{1}مرحبا".into(), ..Default::default() };
        t.font_family = "a\"/><script>".into();
        t.transform = Affine::translate(4.0, 40.0);
        doc.layers.push(Layer::new("t", LayerContent::Text(t)));
        for live_text in [false, true] {
            let svg = written(&doc, SvgOptions { live_text, flat: false });
            assert!(!svg.contains("<script") && !svg.contains("<b ") && !svg.contains('\u{1}'), "{svg}");
            crate::import("t.svg", svg.as_bytes()).unwrap();
        }
    }

    #[test]
    fn a_bevel_is_a_picture_over_its_shape_unless_flat() {
        let mut doc = mark();
        doc.layers[0].effects.items = vec![bevel()];
        let r = export(&doc, Default::default(), &photal_raster::Interrupt::NONE).unwrap();
        assert!(String::from_utf8_lossy(&r.bytes).contains("<image") && !r.warnings.is_empty(), "{:?}", r.warnings);
        assert!(!written(&doc, SvgOptions { live_text: false, flat: true }).contains("<image"));
    }
}
