//! IbnKabed build: `design`'s layout. Groups are flex stacks: children take their own size, the
//! ones that `grow` or `fill` share what is left, and text gives way first when a row is too tight.

use std::collections::BTreeMap;

use super::spec::{Align, Dim, Dir, Element, Group, Justify, Kind, Picture, Pos, Size, Spec, Text, Wrap};
use super::text::Shaped;

/// What the layout needs to know about type; the real one is `text::Setter`.
pub(super) trait Type {
    fn shape(&mut self, id: usize, t: &Text, width: f64, height: Option<f64>) -> Shaped;
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Rect {
    pub(super) x: f64,
    pub(super) y: f64,
    pub(super) w: f64,
    pub(super) h: f64,
}

impl Rect {
    pub(super) fn new(x: f64, y: f64, w: f64, h: f64) -> Self {
        Self { x, y, w, h }
    }

    /// On whole pixels, so straight edges stay sharp.
    pub(super) fn whole(self) -> Self {
        let (x, y) = (self.x.round(), self.y.round());
        Self { x, y, w: ((self.x + self.w).round() - x).max(1.0), h: ((self.y + self.h).round() - y).max(1.0) }
    }

    fn inset(self, p: [f64; 4]) -> Self {
        Self { x: self.x + p[3], y: self.y + p[0], w: (self.w - p[1] - p[3]).max(0.0), h: (self.h - p[0] - p[2]).max(0.0) }
    }
}

#[derive(Clone, Debug)]
pub(super) struct Placed {
    pub(super) rect: Rect,
    /// Text: -1 left, 0 centre, 1 right.
    pub(super) align: i8,
    pub(super) shaped: Option<Shaped>,
    /// Groups: how far the content runs past the box, across and down.
    pub(super) excess: [f64; 2],
}

#[derive(Clone, Copy, Debug, Default)]
struct Sized2 {
    w: f64,
    h: f64,
    /// First baseline from the top (the bottom edge for what has no text).
    base: f64,
}

pub(super) struct Layout<'a> {
    pub(super) kind: &'a mut dyn Type,
    pub(super) out: BTreeMap<usize, Placed>,
}

/// What an element is given: the room, and the sides already decided for it.
#[derive(Clone, Copy, Debug)]
struct Room {
    w: f64,
    /// `None`: as tall as it likes.
    h: Option<f64>,
    force_w: Option<f64>,
    force_h: Option<f64>,
}

impl Room {
    fn free(w: f64, h: Option<f64>) -> Self {
        Self { w, h, force_w: None, force_h: None }
    }
}

fn len(d: Option<Dim>, base: f64) -> Option<f64> {
    match d {
        Some(Dim::Len(l)) => Some(l.of(base)),
        _ => None,
    }
}

fn fills(d: Option<Dim>) -> bool {
    d == Some(Dim::Fill)
}

/// Whether narrowing it can make it shorter in a row: it holds text.
fn yields(e: &Element) -> bool {
    match &e.kind {
        Kind::Text(t) => len(e.width, 1.0).is_none() && t.wrap != Wrap::None,
        Kind::Group(g) => len(e.width, 1.0).is_none() && g.children.iter().any(yields),
        _ => false,
    }
}

fn picture_size(p: &Picture, w: Option<f64>, h: Option<f64>, room: Room) -> (f64, f64) {
    let ratio = p.natural[0] / p.natural[1].max(1e-9);
    match (w, h) {
        (Some(w), Some(h)) => (w, h),
        (Some(w), None) => (w, w / ratio),
        (None, Some(h)) => (h * ratio, h),
        (None, None) => {
            let k = (room.w / p.natural[0]).min(room.h.map_or(f64::MAX, |h| h / p.natural[1])).min(1.0);
            (p.natural[0] * k, p.natural[1] * k)
        }
    }
}

impl Layout<'_> {
    pub(super) fn spec(&mut self, s: &Spec) {
        let canvas = Rect::new(0.0, 0.0, s.size[0], s.size[1]);
        let safe = canvas.inset(s.margin);
        for e in &s.elements {
            self.absolute(e, safe, canvas, s.dir);
        }
    }

    /// Places an element that names its own place.
    fn absolute(&mut self, e: &Element, safe: Rect, canvas: Rect, dir: Dir) {
        let (rect, hint) = match &e.pos {
            Some(Pos::Box([x, y, w, h])) => {
                let (w, h) = (w.of(canvas.w), h.of(canvas.h));
                (Rect::new(canvas.x + x.of(canvas.w), canvas.y + y.of(canvas.h), w, h), None)
            }
            pos => {
                let (h, v, offset, bleed) = match pos {
                    Some(Pos::Anchor { h, v, offset, bleed }) => (*h, *v, offset.map(Some), *bleed),
                    _ => (0, 0, [None, None], false),
                };
                let r = if bleed { canvas } else { safe };
                let size = self.measure(e, Room::free(r.w, Some(r.h)), dir);
                let x = r.x + (r.w - size.w) * (f64::from(h) + 1.0) / 2.0 + offset[0].map_or(0.0, |o| o.of(canvas.w));
                let y = r.y + (r.h - size.h) * (f64::from(v) + 1.0) / 2.0 + offset[1].map_or(0.0, |o| o.of(canvas.h));
                (Rect::new(x, y, size.w, size.h), Some(h))
            }
        };
        self.place(e, rect, dir, hint);
    }

    fn measure(&mut self, e: &Element, room: Room, dir: Dir) -> Sized2 {
        let dir = e.dir.unwrap_or(dir);
        let w = room.force_w.or_else(|| len(e.width, room.w)).or_else(|| fills(e.width).then_some(room.w));
        let h = room.force_h.or_else(|| len(e.height, room.h.unwrap_or(room.w))).or_else(|| if fills(e.height) { room.h } else { None });
        match &e.kind {
            Kind::Text(t) => {
                let limit = h.or(if matches!(t.size, Size::Fit(..)) && t.max_lines.is_some() { room.h } else { None });
                let s = self.kind.shape(e.id, t, w.unwrap_or(room.w), limit);
                let high = h.unwrap_or(s.height);
                Sized2 { w: w.unwrap_or(s.width.min(room.w.max(1.0))), h: high, base: s.baseline + (high - s.height).max(0.0) / 2.0 }
            }
            Kind::Picture(p) => {
                let (w, h) = picture_size(p, w, h, room);
                Sized2 { w, h, base: h }
            }
            Kind::Shape(_) => {
                let side = w.or(h).unwrap_or(1.0);
                let (w, h) = (w.unwrap_or(side), h.unwrap_or(side));
                Sized2 { w, h, base: h }
            }
            Kind::Group(g) => {
                let pad = [g.padding[1] + g.padding[3], g.padding[0] + g.padding[2]];
                let inner_h = h.map(|h| (h - pad[1]).max(0.0));
                let mut inner_w = (w.unwrap_or(room.w) - pad[0]).max(0.0);
                let mut sizes = self.flex(g, inner_w, inner_h, w.is_some(), dir);
                if w.is_none() {
                    // It hugs: children that fill take the width the others ask for.
                    let flow: Vec<(&Element, &Sized2)> = g.children.iter().filter(|c| c.pos.is_none()).zip(&sizes).collect();
                    let own = if g.row {
                        flow.iter().map(|(_, s)| s.w).sum::<f64>() + g.gap * flow.len().saturating_sub(1) as f64
                    } else {
                        let asked: Vec<f64> = flow.iter().filter(|(c, _)| !fills(c.width)).map(|(_, s)| s.w).collect();
                        if asked.is_empty() { inner_w } else { asked.into_iter().fold(0.0, f64::max) }
                    };
                    if own < inner_w {
                        inner_w = own;
                        sizes = self.flex(g, inner_w, inner_h, true, dir);
                    }
                }
                let used = if g.row {
                    sizes.iter().map(|s| s.h).fold(0.0, f64::max)
                } else {
                    sizes.iter().map(|s| s.h).sum::<f64>() + g.gap * sizes.len().saturating_sub(1) as f64
                };
                let base = sizes.first().map_or(0.0, |s| s.base) + g.padding[0];
                Sized2 { w: w.unwrap_or(inner_w + pad[0]), h: h.unwrap_or(used + pad[1]), base }
            }
        }
    }

    /// The sizes of a group's flowing children inside `iw` by `ih`.
    fn flex(&mut self, g: &Group, iw: f64, ih: Option<f64>, definite: bool, dir: Dir) -> Vec<Sized2> {
        let kids: Vec<&Element> = g.children.iter().filter(|c| c.pos.is_none()).collect();
        let gaps = g.gap * kids.len().saturating_sub(1) as f64;
        let share = |e: &Element| {
            let along = if g.row { e.width } else { e.height };
            if e.grow > 0.0 { e.grow } else { f64::from(u8::from(fills(along))) }
        };
        let total: f64 = kids.iter().map(|k| share(k)).sum();
        let mut sizes = vec![Sized2::default(); kids.len()];
        if g.row {
            let room = (iw - gaps).max(0.0);
            for (i, k) in kids.iter().enumerate() {
                if share(k) == 0.0 || !definite {
                    let free = Room::free(iw, ih);
                    // A hugging row has nothing to share, so its growing children only ask for what they need.
                    sizes[i] = if fills(k.width) { self.measure(&Element { width: None, ..(*k).clone() }, free, dir) } else { self.measure(k, free, dir) };
                }
            }
            let mut fixed: f64 = kids.iter().zip(&sizes).filter(|(k, _)| share(k) == 0.0 || !definite).map(|(_, s)| s.w).sum();
            if fixed > room + 0.5 {
                let soft: f64 = kids.iter().zip(&sizes).filter(|(k, _)| yields(k)).map(|(_, s)| s.w).sum();
                let over = fixed - room;
                for (i, k) in kids.iter().enumerate() {
                    if yields(k) && (share(k) == 0.0 || !definite) && soft > 0.0 {
                        let w = (sizes[i].w - over * sizes[i].w / soft).max(1.0);
                        sizes[i] = self.measure(k, Room { force_w: Some(w), ..Room::free(w, ih) }, dir);
                    }
                }
                fixed = kids.iter().zip(&sizes).filter(|(k, _)| share(k) == 0.0 || !definite).map(|(_, s)| s.w).sum();
            }
            if definite && total > 0.0 {
                let left = (room - fixed).max(0.0);
                for (i, k) in kids.iter().enumerate() {
                    if share(k) > 0.0 {
                        let w = left * share(k) / total;
                        sizes[i] = self.measure(k, Room { force_w: Some(w), ..Room::free(w, ih) }, dir);
                    }
                }
            }
            let tall = ih.unwrap_or_else(|| sizes.iter().map(|s| s.h).fold(0.0, f64::max));
            for (i, k) in kids.iter().enumerate() {
                if (g.align == Align::Stretch && k.height.is_none() && !matches!(k.kind, Kind::Picture(_))) || fills(k.height) {
                    let w = sizes[i].w;
                    sizes[i] = self.measure(k, Room { w, h: Some(tall), force_w: Some(w), force_h: Some(tall) }, dir);
                }
            }
        } else {
            let wide = |k: &Element| (g.align == Align::Stretch && k.width.is_none() && definite && !matches!(k.kind, Kind::Picture(_))).then_some(iw);
            let room = ih.map(|h| (h - gaps).max(0.0));
            let mut fixed = 0.0;
            for (i, k) in kids.iter().enumerate() {
                if share(k) == 0.0 || room.is_none() {
                    sizes[i] = self.measure(k, Room { w: iw, h: None, force_w: wide(k), force_h: None }, dir);
                    fixed += sizes[i].h;
                }
            }
            if let Some(room) = room.filter(|_| total > 0.0) {
                let left = (room - fixed).max(0.0);
                for (i, k) in kids.iter().enumerate() {
                    if share(k) > 0.0 {
                        let h = left * share(k) / total;
                        sizes[i] = self.measure(k, Room { w: iw, h: Some(h), force_w: wide(k), force_h: Some(h) }, dir);
                    }
                }
            }
        }
        sizes
    }

    fn place(&mut self, e: &Element, rect: Rect, dir: Dir, hint: Option<i8>) {
        let own = e.dir.unwrap_or(dir);
        let mut placed = Placed { rect, align: 0, shaped: None, excess: [0.0; 2] };
        match &e.kind {
            Kind::Text(t) => {
                // Where the text's side is not said, it follows what holds it.
                placed.align = t.align.map_or_else(|| hint.unwrap_or_else(|| Align::Start.physical(own)), |a| a.physical(own));
                let limit = (matches!(t.size, Size::Fit(..)) || len(e.height, 1.0).is_some() || matches!(e.pos, Some(Pos::Box(_)))).then_some(rect.h);
                let s = self.kind.shape(e.id, t, rect.w, limit);
                // The box keeps the height it was given; the text sits in it by `valign`.
                placed.shaped = Some(s);
            }
            Kind::Group(g) => {
                // Only what is painted sits on whole pixels: a width rounded down here would wrap a text that just fits.
                placed.rect = if g.fill.is_some() || e.stroke.is_some() { rect.whole() } else { rect };
                let inner = rect.inset(g.padding);
                let sizes = self.flex(g, inner.w, Some(inner.h), true, own);
                let kids: Vec<&Element> = g.children.iter().filter(|c| c.pos.is_none()).collect();
                let along: Vec<f64> = sizes.iter().map(|s| if g.row { s.w } else { s.h }).collect();
                let across = sizes.iter().map(|s| if g.row { s.h } else { s.w }).fold(0.0, f64::max);
                let (main, cross) = if g.row { (inner.w, inner.h) } else { (inner.h, inner.w) };
                let used = along.iter().sum::<f64>() + g.gap * kids.len().saturating_sub(1) as f64;
                placed.excess = if g.row { [(used - main).max(0.0), (across - cross).max(0.0)] } else { [(across - cross).max(0.0), (used - main).max(0.0)] };
                let base = sizes.iter().map(|s| s.base).fold(0.0, f64::max);
                for ((k, size), at) in kids.iter().zip(&sizes).zip(spread(&along, main, g.gap, g.justify)) {
                    let r = if g.row {
                        let y = match g.align {
                            Align::Start | Align::Left | Align::Stretch => 0.0,
                            Align::Center => (inner.h - size.h) / 2.0,
                            Align::End | Align::Right => inner.h - size.h,
                            Align::Baseline => base - size.base,
                        };
                        // In a right-to-left row the first child is the rightmost.
                        let x = if own == Dir::Rtl { inner.w - at - size.w } else { at };
                        Rect::new(inner.x + x, inner.y + y, size.w, size.h)
                    } else {
                        let side = g.align.physical(own);
                        Rect::new(inner.x + (inner.w - size.w) * (f64::from(side) + 1.0) / 2.0, inner.y + at, size.w, size.h)
                    };
                    let hint = if g.row { None } else { Some(g.align.physical(own)) };
                    self.place(k, r, own, hint);
                }
                for k in g.children.iter().filter(|c| c.pos.is_some()) {
                    self.absolute(k, inner, rect, own);
                }
            }
            // A free outline keeps its own numbers, so that the parts of a drawing meet.
            Kind::Shape(s) if s.shape.outline.is_some() => {}
            _ => placed.rect = rect.whole(),
        }
        self.out.insert(e.id, placed);
    }
}

/// Where each child starts along the group.
pub(super) fn spread(sizes: &[f64], room: f64, gap: f64, how: Justify) -> Vec<f64> {
    let n = sizes.len() as f64;
    let left = room - sizes.iter().sum::<f64>() - gap * (n - 1.0).max(0.0);
    let free = left.max(0.0);
    let (first, extra) = match how {
        Justify::Start => (0.0, 0.0),
        Justify::Center => (left / 2.0, 0.0),
        Justify::End => (left, 0.0),
        Justify::Between if n > 1.0 => (0.0, free / (n - 1.0)),
        Justify::Between => (0.0, 0.0),
        Justify::Around => (free / n / 2.0, free / n),
        Justify::Evenly => (free / (n + 1.0), free / (n + 1.0)),
    };
    let mut at = first;
    sizes
        .iter()
        .map(|s| {
            let here = at;
            at += s + gap + extra;
            here
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::super::spec::read;
    use super::*;
    use serde_json::{Value, json};

    /// Every letter is half an em wide and every line one em tall.
    struct Mono;

    impl Type for Mono {
        fn shape(&mut self, _: usize, t: &Text, width: f64, _: Option<f64>) -> Shaped {
            let Size::Fixed(size) = t.size else { panic!("fixed") };
            let letters = t.runs[0].text.len() as f64;
            let per = (width / (size / 2.0)).floor().max(1.0);
            let lines = (letters / per).ceil();
            Shaped {
                size,
                text: String::new(),
                lines: lines as usize,
                width: letters.min(per) * size / 2.0,
                height: lines * size,
                baseline: size,
                leading: size,
                overflow: false,
            }
        }
    }

    fn boxes(v: Value) -> Vec<[f64; 4]> {
        let s = read(&v, std::path::Path::new("."), &|_| Ok([200.0, 100.0]), &[]).unwrap();
        let mut l = Layout { kind: &mut Mono, out: BTreeMap::new() };
        l.spec(&s);
        l.out.values().map(|p| [p.rect.x, p.rect.y, p.rect.w, p.rect.h]).collect()
    }

    fn block(w: u32, h: u32) -> Value {
        json!({"type": "shape", "fill": "#000", "width": w, "height": h})
    }

    #[test]
    fn a_right_to_left_row_starts_at_the_right() {
        let g = |dir: &str| json!({"size": [1000, 500], "margin": 100, "direction": dir, "elements": [{"type": "group", "layout": "row", "gap": 10, "at": "top-left", "elements": [block(50, 20), block(30, 40)]}]});
        assert_eq!(boxes(g("ltr")), [[100.0, 100.0, 90.0, 40.0], [100.0, 110.0, 50.0, 20.0], [160.0, 100.0, 30.0, 40.0]]);
        assert_eq!(boxes(g("rtl"))[1..], [[140.0, 110.0, 50.0, 20.0], [100.0, 100.0, 30.0, 40.0]]);
    }

    #[test]
    fn growing_children_share_the_rest() {
        let v = json!({"size": [1000, 500], "margin": 0, "elements": [{"type": "group", "layout": "row", "gap": 10, "padding": 20, "width": "fill", "height": 100, "align": "stretch", "at": "top",
            "elements": [block(100, 10), {"type": "shape", "fill": "#000", "width": "fill", "height": "fill"}, {"type": "group", "grow": 2, "elements": []}]}]});
        let b = boxes(v);
        assert_eq!(b[1], [20.0, 20.0, 100.0, 10.0]);
        assert_eq!(b[2], [130.0, 20.0, 280.0, 60.0]);
        assert_eq!(b[3], [420.0, 20.0, 560.0, 60.0]);
    }

    #[test]
    fn a_hugging_column_is_as_wide_as_its_widest_and_a_divider_fills_it() {
        let v = json!({"size": [1000, 500], "margin": 0, "elements": [{"type": "group", "gap": 5, "padding": [10, 20], "at": "top-left", "align": "center",
            "elements": [{"type": "text", "text": "abcdef", "size": 40}, {"type": "shape", "shape": "line", "fill": "#000", "thickness": 2}]}]});
        assert_eq!(boxes(v), [[0.0, 0.0, 160.0, 67.0], [20.0, 10.0, 120.0, 40.0], [20.0, 55.0, 120.0, 2.0]]);
    }

    #[test]
    fn text_gives_way_in_a_tight_row() {
        let v = json!({"size": [300, 500], "margin": 0, "elements": [{"type": "group", "layout": "row", "at": "top-left", "width": 300,
            "elements": [block(100, 10), {"type": "text", "text": "aaaaaaaaaaaaaaaaaaaa", "size": 40}]}]});
        let b = boxes(v);
        assert_eq!(b[2], [100.0, 0.0, 200.0, 80.0], "twenty letters in two lines beside the block");
    }

    #[test]
    fn pictures_keep_their_shape_and_anchors_their_margin() {
        let v = json!({"size": [1000, 500], "margin": [10, 20, 30, 40], "elements": [{"type": "image", "src": file!().rsplit(['/', '\\']).next(), "width": 300, "at": "bottom-right", "offset": [-5, 0]}]});
        let here = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/ibnkabed_design");
        let s = read(&v, &here, &|_| Ok([200.0, 100.0]), &[]).unwrap();
        let mut l = Layout { kind: &mut Mono, out: BTreeMap::new() };
        l.spec(&s);
        assert_eq!(l.out[&0].rect, Rect::new(675.0, 320.0, 300.0, 150.0));
    }

    #[test]
    fn what_is_left_is_spread_as_asked() {
        let s = [10.0, 10.0];
        assert_eq!(spread(&s, 100.0, 0.0, Justify::Between), [0.0, 90.0]);
        assert_eq!(spread(&s, 100.0, 10.0, Justify::End), [70.0, 90.0]);
        assert_eq!(spread(&s, 100.0, 0.0, Justify::Around), [20.0, 70.0]);
        assert_eq!(spread(&[10.0], 100.0, 0.0, Justify::Center), [45.0]);
    }
}
