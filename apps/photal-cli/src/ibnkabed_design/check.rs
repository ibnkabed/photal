//! IbnKabed build: looks at a finished `design` the way a careful designer would, on its real
//! pixels: cut or crowded text, weak contrast, covered words, enlarged pictures, missing fonts, text too small to read.

use std::collections::BTreeMap;

use image::RgbaImage;
use photal_color::PixelFormat;
use photal_doc::{Document, LayerContent, LayerId};
use serde_json::{Value, json};

use super::build::Drawn;
use super::layout::{Placed, Rect};
use super::spec::{Element, Kind, Paint, Spec};
use super::text::{Prepared, only_line};

/// A text's coverage on the canvas.
pub(super) struct Ink {
    x: i64,
    y: i64,
    w: usize,
    h: usize,
    cover: Vec<u8>,
}

impl Ink {
    /// The type layer drawn by the text engine alone, wherever it was turned to; then each of its lines, when it has several.
    fn of(doc: &Document, layer: u64) -> Option<(Self, Vec<Self>)> {
        let LayerContent::Text(t) = &doc.layer(LayerId(layer))?.content else { return None };
        let mut engine = photal_text::shared().lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let layout = engine.layout(t, doc.resolution_dpi);
        drop(engine);
        let r = photal_text::render::rasterize(&layout, &t.transform, PixelFormat::RGBA8, t.antialias);
        let lines = (0..layout.lines.len()).map(|i| photal_text::render::rasterize(&only_line(&layout, i), &t.transform, PixelFormat::RGBA8, t.antialias));
        let lines = if layout.lines.len() > 1 { lines.filter_map(|r| Self::read(&r)).collect() } else { Vec::new() };
        Some((Self::read(&r)?, lines))
    }

    fn read(r: &photal_text::Rendered) -> Option<Self> {
        let (w, h) = (usize::try_from(r.rect.x1 - r.rect.x0).ok()?, usize::try_from(r.rect.y1 - r.rect.y0).ok()?);
        let mut cover = vec![0u8; w * h];
        let mut px = [0f32; 4];
        for y in 0..h {
            for x in 0..w {
                r.surface.read_pixel(r.rect.x0 + x as i32, r.rect.y0 + y as i32, &mut px);
                cover[y * w + x] = (px[3].clamp(0.0, 1.0) * 255.0).round() as u8;
            }
        }
        let mut ink = Self { x: i64::from(r.rect.x0), y: i64::from(r.rect.y0), w, h, cover };
        // A colour with its own opacity still has a full letter.
        let most = ink.cover.iter().copied().max().unwrap_or(0);
        if most > 0 && most < 255 {
            ink.cover.iter_mut().for_each(|c| *c = (u32::from(*c) * 255 / u32::from(most)) as u8);
        }
        Some(ink)
    }

    fn at(&self, x: i64, y: i64) -> u8 {
        let (x, y) = (x - self.x, y - self.y);
        if x < 0 || y < 0 || x >= self.w as i64 || y >= self.h as i64 { 0 } else { self.cover[y as usize * self.w + x as usize] }
    }

    /// The box of what is really drawn.
    pub(super) fn bounds(&self) -> Option<[f64; 4]> {
        let mut b: Option<[usize; 4]> = None;
        for (i, _) in self.cover.iter().enumerate().filter(|(_, c)| **c > 60) {
            let (x, y) = (i % self.w, i / self.w);
            b = Some(b.map_or([x, y, x + 1, y + 1], |b| [b[0].min(x), b[1].min(y), b[2].max(x + 1), b[3].max(y + 1)]));
        }
        b.map(|b| [self.x as f64 + b[0] as f64, self.y as f64 + b[1] as f64, self.x as f64 + b[2] as f64, self.y as f64 + b[3] as f64])
    }

    fn count(&self) -> usize {
        self.cover.iter().filter(|c| **c > 100).count()
    }

    /// How much of this text (0..1) the test finds covered.
    fn covered(&self, by: impl Fn(i64, i64) -> bool) -> f64 {
        let hit = self.cover.iter().enumerate().filter(|(i, c)| **c > 100 && by(self.x + (i % self.w) as i64, self.y + (i / self.w) as i64)).count();
        hit as f64 / self.count().max(1) as f64
    }

    /// How near a letter each pixel around the text is, up to `r` pixels: 0 inside, 255 farther than that.
    fn near(&self, r: usize) -> (i64, i64, usize, usize, Vec<u8>) {
        let (w, h) = (self.w + r * 2, self.h + r * 2);
        let mut d = vec![255u8; w * h];
        for y in 0..self.h {
            for x in 0..self.w {
                if self.cover[y * self.w + x] > 12 {
                    d[(y + r) * w + x + r] = 0;
                }
            }
        }
        // Two sweeps give each pixel its city-block distance.
        for i in 0..d.len() {
            let up = if i >= w { d[i - w] } else { 255 };
            let left = if i % w > 0 { d[i - 1] } else { 255 };
            d[i] = d[i].min(up.min(left).saturating_add(1));
        }
        for i in (0..d.len()).rev() {
            let down = d.get(i + w).copied().unwrap_or(255);
            let right = if i % w + 1 < w { d[i + 1] } else { 255 };
            d[i] = d[i].min(down.min(right).saturating_add(1));
        }
        (self.x - r as i64, self.y - r as i64, w, h, d)
    }
}

/// WCAG relative luminance of an sRGB pixel.
pub(super) fn luminance(p: [u8; 3]) -> f64 {
    let f = |v: u8| {
        let v = f64::from(v) / 255.0;
        if v <= 0.040_45 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
    };
    0.2126 * f(p[0]) + 0.7152 * f(p[1]) + 0.0722 * f(p[2])
}

pub(super) fn ratio(a: f64, b: f64) -> f64 {
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

/// The weakest contrast along a text: the canvas is cut in squares about a letter wide, and in each the letters'
/// pixels are held against the pixels right around them (so a stroke, a shadow or a highlight counts as it should).
fn contrast(ink: &Ink, img: &RgbaImage, size: f64) -> Option<(f64, [f64; 2])> {
    let ring = ((size * 0.07).round() as usize).clamp(2, 24);
    let cell = (size * 1.2).max(12.0);
    let (ox, oy, w, h, near) = ink.near(ring);
    let mut cells: BTreeMap<(i64, i64), (Vec<f64>, Vec<f64>)> = BTreeMap::new();
    let strong = if ink.cover.iter().filter(|c| **c > 235).count() * 12 > ink.count() { 235 } else { 150 };
    for y in 0..h {
        for x in 0..w {
            let (gx, gy) = (ox + x as i64, oy + y as i64);
            if gx < 0 || gy < 0 || gx >= i64::from(img.width()) || gy >= i64::from(img.height()) {
                continue;
            }
            let c = ink.at(gx, gy);
            let d = near[y * w + x];
            let letter = c > strong;
            // The pixel beside a letter is half letter: the ring starts one farther.
            let around = d > 1 && usize::from(d) <= ring + 1;
            if letter || around {
                let p = img.get_pixel(gx as u32, gy as u32).0;
                // What shows through a clear canvas is taken as white paper.
                let over = |v: u8| (f64::from(v) * f64::from(p[3]) / 255.0 + 255.0 - f64::from(p[3])).round() as u8;
                let l = luminance([over(p[0]), over(p[1]), over(p[2])]);
                let e = cells.entry(((gx as f64 / cell) as i64, (gy as f64 / cell) as i64)).or_default();
                if letter { e.0.push(l) } else { e.1.push(l) }
            }
        }
    }
    let middle = |v: &mut Vec<f64>| {
        v.sort_by(f64::total_cmp);
        v[v.len() / 2]
    };
    let enough = (size * size * 0.03).max(6.0) as usize;
    cells
        .into_iter()
        .filter(|(_, (a, b))| a.len() >= enough && b.len() >= enough)
        .map(|(k, (mut a, mut b))| (ratio(middle(&mut a), middle(&mut b)), [(k.0 as f64 + 0.5) * cell, (k.1 as f64 + 0.5) * cell]))
        .min_by(|a, b| a.0.total_cmp(&b.0))
}

/// The first line whose letters touch the next line's.
fn touching(lines: &[Ink]) -> Option<usize> {
    lines
        .windows(2)
        .position(|p| p[0].covered(|x, y| [(0, 0), (1, 0), (-1, 0), (0, 1), (0, -1), (0, 3)].iter().any(|(dx, dy)| p[1].at(x + dx, y + dy) > 100)) > 0.0)
}

fn inside_shape(e: &Element, r: Rect, x: f64, y: f64) -> bool {
    let (u, v) = ((x + 0.5 - r.x) / r.w, (y + 0.5 - r.y) / r.h);
    if !(0.0..=1.0).contains(&u) || !(0.0..=1.0).contains(&v) {
        return false;
    }
    let round = |mask: &str| mask != "ellipse" && mask != "circle" || (u - 0.5).hypot(v - 0.5) <= 0.5;
    match &e.kind {
        Kind::Shape(s) => round(&s.shape.kind),
        Kind::Picture(p) => p.mask.as_ref().is_none_or(|m| round(&m.kind)),
        _ => true,
    }
}

/// Whether the element hides what is under it.
fn hides(e: &Element) -> bool {
    let solid = |p: &Option<Paint>| p.as_ref().is_some_and(|p| p.min_alpha() > 0.4);
    e.opacity > 0.4
        && e.blend.as_deref().is_none_or(|b| b == "normal")
        && match &e.kind {
            Kind::Text(_) => false,
            // A drawing or a cut-out is mostly clear; its box says little.
            Kind::Picture(p) => !p.vector,
            Kind::Shape(s) => solid(&s.fill) && matches!(s.shape.kind.as_str(), "rect" | "line" | "ellipse" | "circle"),
            Kind::Group(g) => solid(&g.fill),
        }
}

pub(super) struct Checker<'a> {
    pub(super) spec: &'a Spec,
    pub(super) placed: &'a BTreeMap<usize, Placed>,
    pub(super) texts: &'a BTreeMap<usize, Prepared>,
    pub(super) drawn: &'a Drawn,
    pub(super) doc: &'a Document,
    pub(super) image: &'a RgbaImage,
}

fn issue(kind: &str, e: &Element, message: String) -> Value {
    json!({"kind": kind, "element": e.name, "path": e.path, "message": message})
}

impl Checker<'_> {
    /// The issues found, and the real ink box of each text.
    pub(super) fn all(&self) -> (Vec<Value>, BTreeMap<usize, [f64; 4]>) {
        let all = self.spec.all();
        let both: BTreeMap<usize, (Ink, Vec<Ink>)> = self.drawn.type_layers.iter().filter_map(|(id, l)| Some((*id, Ink::of(self.doc, *l)?))).collect();
        let lines: BTreeMap<usize, Option<usize>> = both.iter().map(|(id, (_, l))| (*id, touching(l))).collect();
        let inks: BTreeMap<usize, Ink> = both.into_iter().map(|(id, (ink, _))| (id, ink)).collect();
        let boxes: BTreeMap<usize, [f64; 4]> = inks.iter().filter_map(|(id, i)| Some((*id, i.bounds()?))).collect();
        let mut out = Vec::new();
        for e in &all {
            let mut found = Vec::new();
            match &e.kind {
                Kind::Text(_) => {
                    self.text(e, &all, &inks, &boxes, &mut found);
                    if let Some(i) = lines.get(&e.id).copied().flatten() {
                        found.push(issue("overlap", e, format!("lines {} and {} touch each other: raise \"lineHeight\"", i + 1, i + 2)));
                    }
                }
                Kind::Group(_) => {
                    if let Some(p) = self.placed.get(&e.id) {
                        let [x, y] = p.excess;
                        if x > 1.0 || y > 1.0 {
                            let side = |v: f64, what: &str| if v > 1.0 { format!("{} px {what}", v.ceil()) } else { String::new() };
                            let both = [side(x, "across"), side(y, "down")].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" and ");
                            found.push(issue(
                                "overflow",
                                e,
                                format!("the content runs {both} past the group's box: enlarge it, or shrink gap, padding or text"),
                            ));
                        }
                    }
                }
                _ => {}
            }
            if let Some(k) = self.drawn.enlarged.get(&e.id).filter(|k| **k > 1.05) {
                let Kind::Picture(p) = &e.kind else { continue };
                found.push(issue(
                    "upscale",
                    e,
                    format!("a {}x{} picture is enlarged {k:.2} times and will look soft: use a larger file or a smaller box", p.natural[0], p.natural[1]),
                ));
            }
            found.retain(|i| !e.allow.iter().any(|a| Some(a.as_str()) == i["kind"].as_str()));
            out.extend(found);
        }
        if let (Some(k), Some(p)) = (self.drawn.enlarged.get(&usize::MAX).filter(|k| **k > 1.05), &self.spec.background.picture)
            && p.blur < 4.0
        {
            out.push(json!({"kind": "upscale", "element": "background", "path": "background.image",
                "message": format!("a {}x{} picture is enlarged {k:.2} times to cover the canvas and will look soft", p.natural[0], p.natural[1])}));
        }
        (out, boxes)
    }

    fn text(&self, e: &Element, all: &[&Element], inks: &BTreeMap<usize, Ink>, boxes: &BTreeMap<usize, [f64; 4]>, out: &mut Vec<Value>) {
        let (Some(p), Some(placed)) = (self.texts.get(&e.id), self.placed.get(&e.id)) else { return };
        let Some(s) = &placed.shaped else { return };
        out.extend(p.issues.iter().map(|(kind, m)| issue(kind, e, m.clone())));
        if s.overflow {
            let r = placed.rect;
            out.push(issue(
                "overflow",
                e,
                format!(
                    "{} line(s) at size {} take {}x{} px and the box is {}x{}: shorten it, lower the size (or fit's minimum), or enlarge the box",
                    s.lines,
                    round1(s.size),
                    s.width.ceil(),
                    s.height.ceil(),
                    r.w.round(),
                    r.h.round()
                ),
            ));
        }
        let small = p.segments.iter().map(|g| g.scale).fold(1.0, f64::min) * s.size;
        if small < self.spec.min_text - 0.01 {
            out.push(issue(
                "small",
                e,
                format!("size {} is under this canvas's readable {} px (\"minText\" changes it)", round1(small), self.spec.min_text.round()),
            ));
        }
        let (Some(ink), Some(b)) = (inks.get(&e.id), boxes.get(&e.id)) else {
            out.push(issue("canvas", e, "nothing of the text is drawn on the canvas".into()));
            return;
        };
        let [w, h] = self.spec.size;
        let past = |edges: [f64; 4], slack: f64, high: f64| {
            [(edges[3] - b[0], "left"), (edges[0] - b[1], "top"), (b[2] - edges[1], "right"), (b[3] - edges[2], "bottom")]
                .into_iter()
                .filter(|(d, side)| *d > if matches!(*side, "top" | "bottom") { high } else { slack })
                .map(|(d, side)| format!("{} px at the {side}", d.ceil()))
                .collect::<Vec<_>>()
        };
        let m = self.spec.margin;
        let cut = past([0.0, w, h, 0.0], 0.0, 0.0);
        // Boxes are trimmed to the letters: vowel marks and tails hang a little outside them.
        let close = past([m[0], w - m[1], h - m[2], m[3]], (s.size * 0.12).max(2.0), (s.size * 0.32).max(2.0));
        if !cut.is_empty() {
            out.push(issue("canvas", e, format!("the text is cut by the canvas: {}", cut.join(", "))));
        } else if !close.is_empty() {
            out.push(issue("margin", e, format!("the text enters the safe margin: {}", close.join(", "))));
        }
        if let Some((k, at)) = contrast(ink, self.image, s.size) {
            // WCAG's "large" (24 px, or 18.7 bold, on a page about 400 wide) brought to this canvas.
            let unit = w.min(h) / 400.0;
            let bold = p.segments.iter().all(|g| g.weight >= 700);
            let need = if small >= 24.0 * unit || (bold && small >= 18.7 * unit) { 3.0 } else { 4.5 };
            if k < need {
                out.push(issue(
                    "contrast",
                    e,
                    format!(
                        "contrast is {k:.1}:1 near ({}, {}) and needs {need}: change the colour, or put a scrim, highlight, stroke or shadow behind it",
                        at[0].round(),
                        at[1].round()
                    ),
                ));
            }
        }
        let mut family = Vec::new();
        e.walk(&mut family);
        for other in all.iter().filter(|o| o.id > e.id && !e.allow.iter().chain(&o.allow).any(|a| a == "overlap")) {
            let share = if let Some(top) = inks.get(&other.id) {
                let near = |x: i64, y: i64| [(0, 0), (2, 0), (-2, 0), (0, 2), (0, -2)].iter().any(|(dx, dy)| top.at(x + dx, y + dy) > 100);
                // Counted against the shorter text, so a small one lost in a big one is seen.
                ink.covered(near) * ink.count() as f64 / ink.count().min(top.count()).max(1) as f64
            } else if hides(other)
                && let Some(r) = self.placed.get(&other.id).map(|p| p.rect)
            {
                ink.covered(|x, y| inside_shape(other, r, x as f64, y as f64))
            } else {
                0.0
            };
            if share > 0.01 {
                out.push(issue(
                    "overlap",
                    e,
                    format!(
                        "\"{}\" ({}) is drawn over {}% of this text; move one, or give one \"allow\": [\"overlap\"]",
                        other.name,
                        other.path,
                        (share * 100.0).ceil().min(100.0)
                    ),
                ));
            }
        }
    }
}

pub(super) fn round1(v: f64) -> f64 {
    (v * 10.0).round() / 10.0
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgba;

    #[test]
    fn contrast_is_wcags() {
        assert!((ratio(luminance([255, 255, 255]), luminance([0, 0, 0])) - 21.0).abs() < 1e-9);
        let k = ratio(luminance([0x76, 0x76, 0x76]), 1.0);
        assert!((4.5..4.6).contains(&k), "#767676 on white is the known edge: {k}");
    }

    /// A bar of "ink" across a picture that goes from black to white: the weakest place is found, not the average.
    #[test]
    fn the_weakest_place_counts() {
        let ink = Ink { x: 20, y: 40, w: 360, h: 6, cover: vec![255; 360 * 6] };
        let shade = |x: u32| (x * 255 / 400) as u8;
        let mut img = RgbaImage::from_fn(400, 100, |x, _| Rgba([shade(x), shade(x), shade(x), 255]));
        for y in 40..46 {
            for x in 20..380 {
                img.put_pixel(x, y, Rgba([255, 255, 255, 255]));
            }
        }
        let (k, at) = contrast(&ink, &img, 20.0).unwrap();
        assert!(k < 1.3 && at[0] > 340.0, "{k} at {at:?}");
        let dark = RgbaImage::from_fn(400, 100, |x, y| if (40..46).contains(&y) && (20..380).contains(&x) { Rgba([255; 4]) } else { Rgba([0, 0, 0, 255]) });
        assert!(contrast(&ink, &dark, 20.0).unwrap().0 > 20.0);
    }

    #[test]
    fn ink_knows_its_box_and_its_neighbourhood() {
        let mut cover = vec![0u8; 100];
        cover[55] = 255;
        let ink = Ink { x: 10, y: 10, w: 10, h: 10, cover };
        assert_eq!(ink.bounds(), Some([15.0, 15.0, 16.0, 16.0]));
        let (_, _, w, _, d) = ink.near(3);
        assert_eq!((d[(5 + 3) * w + 5 + 3], d[(5 + 3) * w + 5 + 3 + 2]), (0, 2));
        assert_eq!(ink.covered(|x, _| x == 15), 1.0);
    }
}
