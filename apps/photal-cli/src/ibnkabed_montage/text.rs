//! IbnKabed build: `montage`'s titles, captions and subtitles, set by the app's own text engine
//! (Arabic shaped and ordered right to left), never by FFmpeg.
//!
//! A text is shaped and drawn once, whole. A typewriter or a word highlight only decides, cluster by cluster, how much
//! of that drawing shows and in which colour, so the joins between Arabic letters never change while it is written.

use std::ops::Range;

use photal_color::{Color, PixelFormat};
use photal_doc::TextLayer;
use photal_doc::text::{CharStyle, ParagraphRun, ParagraphStyle, TextAlign, TextRun, TextShape};
use photal_text::{TextEngine, TextLayout};
use rayon::prelude::{IndexedParallelIterator, ParallelIterator, ParallelSliceMut};

use super::frame::{Sprite, box_turn, round_rect};

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Highlight {
    None,
    /// The word being said takes the accent colour.
    Color,
    /// The word being said stands on an accent-coloured box.
    Box,
}

/// Where the lines stand against each other; start and end follow the text's own direction.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Align {
    Start,
    Center,
    End,
    Left,
    Right,
}

/// The box behind a text.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Panel {
    pub(super) color: [u8; 4],
    pub(super) radius: f64,
    pub(super) pad: (f64, f64),
    /// An accent bar on the side the reading starts from.
    pub(super) bar: bool,
}

/// Everything about how a text looks; lengths in the frame's pixels.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Style {
    pub(super) family: String,
    pub(super) weight: u16,
    pub(super) size: f64,
    pub(super) color: [u8; 4],
    pub(super) accent: [u8; 4],
    pub(super) align: Align,
    pub(super) line_height: f64,
    pub(super) panel: Option<Panel>,
    /// The shadow's opacity, 0 for none.
    pub(super) shadow: f64,
    pub(super) stroke: Option<(f64, [u8; 4])>,
    pub(super) highlight: Highlight,
    /// Words always in the accent colour.
    pub(super) emphasis: Vec<String>,
}

/// Whether a text reads right to left: its first letter that has a direction decides.
pub(super) fn rtl(s: &str) -> bool {
    s.chars().find(|c| c.is_alphabetic()).is_some_and(|c| matches!(u32::from(c), 0x590..=0x8FF | 0xFB1D..=0xFDFF | 0xFE70..=0xFEFF))
}

/// The byte ranges of the words.
pub(super) fn words(s: &str) -> Vec<Range<usize>> {
    let at = |w: &str| w.as_ptr() as usize - s.as_ptr() as usize;
    s.split_whitespace().map(|w| at(w)..at(w) + w.len()).collect()
}

/// A word without the marks around it, to compare it.
fn bare(s: &str) -> String {
    s.trim_matches(|c: char| !c.is_alphanumeric()).to_lowercase()
}

/// A text set in lines, not drawn yet.
pub(super) struct Laid {
    layer: TextLayer,
    layout: TextLayout,
    pub(super) style: Style,
    /// The lines' box in the text's own space: x0, y0, x1, y1.
    rect: [f64; 4],
    pub(super) rtl: bool,
    words: Vec<Range<usize>>,
}

fn layer(text: &str, sub: Option<&str>, st: &Style, width: f64) -> TextLayer {
    let rtl = rtl(text);
    let run = |len: usize, size: f64, weight: u16| TextRun {
        len,
        style: CharStyle {
            font_family: st.family.clone(),
            weight,
            size_pt: size as f32,
            leading_pt: Some((size * st.line_height) as f32),
            color: Color::WHITE,
            ..CharStyle::default()
        },
    };
    let mut all = text.to_string();
    let mut runs = vec![run(text.len(), st.size, st.weight)];
    if let Some(s) = sub {
        all = format!("{text}\n{s}");
        runs = vec![run(text.len() + 1, st.size, st.weight), run(s.len(), st.size * 0.62, 400)];
    }
    let align = match st.align {
        Align::Center => TextAlign::Center,
        Align::Left => TextAlign::Left,
        Align::Right => TextAlign::Right,
        Align::Start if rtl => TextAlign::Right,
        Align::End if !rtl => TextAlign::Right,
        _ => TextAlign::Left,
    };
    // The second line stands a little apart from the first.
    let para = |len: usize, space: f64| ParagraphRun { len, style: ParagraphStyle { align, space_before_pt: space as f32, ..ParagraphStyle::default() } };
    let head = runs[0].len;
    let mut paragraphs = vec![para(head, 0.0)];
    if sub.is_some() {
        paragraphs.push(para(all.len() - head, st.size * 0.24));
    }
    TextLayer { paragraphs, text: all, runs, shape: TextShape::Box { x: 0.0, y: 0.0, width: width as f32, height: 100_000.0 }, ..TextLayer::default() }
}

fn widest(l: &TextLayout) -> f64 {
    l.lines.iter().map(|l| f64::from(l.x1 - l.x0)).fold(0.0, f64::max)
}

impl Laid {
    /// Sets `text` (and a smaller second line `sub`) within `width`, its lines about as long as each other.
    pub(super) fn new(engine: &mut TextEngine, text: &str, sub: Option<&str>, style: &Style, width: f64) -> Laid {
        let mut at = |w: f64| {
            let layer = layer(text, sub, style, w);
            let layout = engine.layout(&layer, 72.0);
            (layer, layout)
        };
        let (mut layer, mut layout) = at(width);
        let count = layout.lines.len();
        let full = widest(&layout);
        // The narrowest width that keeps the number of lines, or just the lines' own width when nothing wraps.
        let (mut low, mut high) = (full / count.max(1) as f64, full.min(width) + 1.0);
        if count > text.split('\n').count() + usize::from(sub.is_some()) {
            for _ in 0..7 {
                let mid = f64::midpoint(low, high);
                let (_, l) = at(mid);
                if l.lines.len() <= count && widest(&l) <= mid + 0.5 { high = mid } else { low = mid }
            }
        }
        if high < width {
            let (a, b) = at(high.ceil());
            if b.lines.len() == count {
                (layer, layout) = (a, b);
            }
        }
        let mut rect = [f64::MAX, f64::MAX, f64::MIN, f64::MIN];
        for l in &layout.lines {
            let size = if sub.is_some() && l.range.start > text.len() { style.size * 0.62 } else { style.size };
            let base = f64::from(l.baseline);
            // The same height for every text of a size, whatever its letters.
            rect = [rect[0].min(f64::from(l.x0)), rect[1].min(base - size * 0.82), rect[2].max(f64::from(l.x1)), rect[3].max(base + size * 0.32)];
        }
        if layout.lines.is_empty() {
            rect = [0.0; 4];
        }
        let words = words(&layer.text);
        Laid { rtl: rtl(text), layer, layout, style: style.clone(), rect, words }
    }

    pub(super) fn lines(&self) -> usize {
        self.layout.lines.len()
    }

    /// The lines with the box around them.
    fn outer(&self) -> [f64; 4] {
        let [x0, y0, x1, y1] = self.rect;
        let Some(p) = &self.style.panel else { return self.rect };
        let bar = if p.bar { self.bar() } else { 0.0 };
        let (l, r) = if self.rtl { (0.0, bar) } else { (bar, 0.0) };
        [x0 - p.pad.0 - l, y0 - p.pad.1, x1 + p.pad.0 + r, y1 + p.pad.1]
    }

    fn bar(&self) -> f64 {
        (self.style.size * 0.14).max(2.0)
    }

    /// The width and height it takes in the frame.
    pub(super) fn size(&self) -> (f64, f64) {
        let [x0, y0, x1, y1] = self.outer();
        (x1 - x0, y1 - y0)
    }

    pub(super) fn word_count(&self) -> usize {
        self.words.len()
    }

    /// How many steps a typewriter takes.
    pub(super) fn clusters(&self) -> usize {
        self.layout.clusters.len()
    }

    /// Each word's share of the time it takes to say them all (start, end), by its letters.
    pub(super) fn pace(&self) -> Vec<(f64, f64)> {
        let len = |r: &Range<usize>| self.layer.text[r.clone()].chars().filter(|c| c.is_alphanumeric()).count() as f64 + 1.5;
        let all: f64 = self.words.iter().map(len).sum();
        let mut at = 0.0;
        self.words
            .iter()
            .map(|r| {
                let from = at;
                at += len(r) / all.max(1.0);
                (from, at)
            })
            .collect()
    }
}

/// How much of a text shows.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Reveal {
    All,
    /// This many clusters, in reading order; the last one partly.
    Letters(f64),
    Words(f64),
}

/// One moment of a text.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Moment {
    pub(super) reveal: Reveal,
    pub(super) word: Option<usize>,
}

/// What a column of a line belongs to: the cluster's place in reading order, how far into it (0..1, as it reads), its word.
#[derive(Clone, Copy, Default)]
struct Owner {
    rank: u32,
    into: f32,
    word: Option<u32>,
}

/// A text drawn once, ready to be painted at any moment.
pub(super) struct Art {
    style: Style,
    w: usize,
    h: usize,
    /// The canvas's corner from the outer box's corner.
    origin: (i64, i64),
    ink: Vec<u8>,
    /// Pixels with a colour of their own (an emoji).
    own: Option<Vec<[u8; 3]>>,
    stroke: Option<Vec<u8>>,
    shadow: Option<Vec<u8>>,
    panel: Option<Vec<u8>>,
    bar: Option<Vec<u8>>,
    line_of: Vec<usize>,
    owners: Vec<Vec<Owner>>,
    accented: Vec<bool>,
    /// Each word's box on the canvas, for the highlight.
    boxes: Vec<Option<[f64; 4]>>,
}

/// The distance of every pixel from the ink (Felzenszwalb's transform, seeded by coverage as in tiny-sdf).
fn distances(ink: &[u8], w: usize, h: usize) -> Vec<f32> {
    let mut grid: Vec<f32> = ink
        .iter()
        .map(|&v| match v {
            0 => 1e12,
            255 => 0.0,
            v => (0.5 - f32::from(v) / 255.0).max(0.0).powi(2),
        })
        .collect();
    let mut col = vec![0f32; h];
    for x in 0..w {
        for (y, c) in col.iter_mut().enumerate() {
            *c = grid[y * w + x];
        }
        for (y, v) in parabolas(&col).into_iter().enumerate() {
            grid[y * w + x] = v;
        }
    }
    grid.par_chunks_mut(w.max(1)).for_each(|row| {
        let out = parabolas(row);
        row.copy_from_slice(&out);
    });
    grid.into_iter().map(f32::sqrt).collect()
}

/// The lower envelope of the parabolas rooted at `f`.
fn parabolas(f: &[f32]) -> Vec<f32> {
    let n = f.len();
    let (mut v, mut z) = (vec![0usize; n], vec![0f64; n + 1]);
    let mut k = 0usize;
    z[0] = f64::NEG_INFINITY;
    if n > 0 {
        z[1] = f64::INFINITY;
    }
    let at = |i: usize| f64::from(f[i]) + (i * i) as f64;
    for q in 1..n {
        loop {
            let r = v[k];
            let s = (at(q) - at(r)) / (2 * (q - r)) as f64;
            if s <= z[k] && k > 0 {
                k -= 1;
                continue;
            }
            k += 1;
            v[k] = q;
            z[k] = s;
            z[k + 1] = f64::INFINITY;
            break;
        }
    }
    let mut k = 0;
    (0..n)
        .map(|q| {
            while z[k + 1] < q as f64 {
                k += 1;
            }
            let d = q as f32 - v[k] as f32;
            d * d + f[v[k]]
        })
        .collect()
}

impl Art {
    pub(super) fn new(engine: &mut TextEngine, laid: &Laid) -> Art {
        let st = &laid.style;
        let outer = laid.outer();
        let (soft, drop) = (st.size * 0.12, st.size * 0.05);
        let stroke_w = st.stroke.map_or(0.0, |s| s.0);
        let margin = (stroke_w + if st.shadow > 0.0 { soft * 2.0 + drop } else { 0.0 } + st.size * 0.35).ceil();
        let (cx, cy) = ((outer[0] - margin).floor(), (outer[1] - margin).floor());
        let (w, h) = ((outer[2] + margin - cx).ceil().max(1.0) as usize, (outer[3] + margin - cy).ceil().max(1.0) as usize);
        let (ink, own) = draw(engine, &laid.layer, (cx as i32, cy as i32), w, h);
        let rect = |r: [f64; 4], radius: f64| round_rect(w, h, [r[0] - cx, r[1] - cy, r[2] - cx, r[3] - cy], radius);
        let stroke =
            st.stroke.map(|(r, _)| distances(&ink, w, h).iter().map(|d| ((r as f32 + 0.5 - d).clamp(0.0, 1.0) * 255.0).round() as u8).collect::<Vec<u8>>());
        let panel = st.panel.as_ref().map(|p| rect(outer, p.radius));
        let bar = st.panel.as_ref().filter(|p| p.bar).map(|_| {
            let b = laid.bar();
            rect(if laid.rtl { [outer[2] - b, outer[1], outer[2], outer[3]] } else { [outer[0], outer[1], outer[0] + b, outer[3]] }, 0.0)
        });
        let shadow = (st.shadow > 0.0).then(|| {
            let from = panel.as_ref().or(stroke.as_ref()).unwrap_or(&ink);
            let mut m = from.clone();
            for _ in 0..2 {
                let turned = box_turn::<1>(&m, w, h, soft * 0.6);
                m = box_turn::<1>(&turned, h, w, soft * 0.6);
            }
            let d = drop.round() as usize * w;
            (0..m.len()).map(|i| if i >= d { m[i - d] } else { 0 }).collect()
        });
        let mut art = Art {
            style: st.clone(),
            w,
            h,
            origin: ((cx - outer[0].round()) as i64, (cy - outer[1].round()) as i64),
            ink,
            own,
            stroke,
            shadow,
            panel,
            bar,
            line_of: Vec::new(),
            owners: Vec::new(),
            accented: laid.words.iter().map(|r| st.emphasis.contains(&bare(&laid.layer.text[r.clone()]))).collect(),
            boxes: vec![None; laid.words.len()],
        };
        art.own_columns(laid, (cx, cy));
        art
    }

    /// Which cluster and word every pixel belongs to.
    fn own_columns(&mut self, laid: &Laid, (cx, cy): (f64, f64)) {
        let l = &laid.layout;
        let size = laid.style.size;
        let mut order: Vec<usize> = (0..l.clusters.len()).collect();
        order.sort_by_key(|&i| l.clusters[i].range.start);
        let mut rank = vec![0u32; order.len()];
        for (r, &i) in order.iter().enumerate() {
            rank[i] = r as u32;
        }
        let word_at = |b: usize| laid.words.iter().position(|w| w.contains(&b));
        for (li, line) in l.lines.iter().enumerate() {
            let base = f64::from(line.baseline) - cy;
            let mut cells: Vec<(f64, f64, bool, u32, Option<u32>)> = Vec::new();
            for (i, c) in l.clusters.iter().enumerate().filter(|(_, c)| c.line == li) {
                let (x0, x1) = (f64::from(c.x) - cx, f64::from(c.x + c.advance) - cx);
                let word = word_at(c.range.start);
                if let Some(k) = word {
                    let b = self.boxes[k].get_or_insert([x0, base - size * 0.86, x1, base + size * 0.34]);
                    (b[0], b[2]) = (b[0].min(x0), b[2].max(x1));
                }
                cells.push((x0, x1, c.rtl, rank[i], word.map(|k| k as u32)));
            }
            cells.sort_by(|a, b| a.0.total_cmp(&b.0));
            let mut k = 0;
            let row = (0..self.w)
                .map(|x| {
                    let p = x as f64 + 0.5;
                    while k + 1 < cells.len() && p >= cells[k].1 {
                        k += 1;
                    }
                    let Some(&(x0, x1, back, rank, word)) = cells.get(k) else { return Owner::default() };
                    let u = ((p - x0) / (x1 - x0).max(1e-6)).clamp(0.0, 1.0) as f32;
                    Owner { rank, into: if back { 1.0 - u } else { u }, word }
                })
                .collect();
            self.owners.push(row);
        }
        // A row belongs to the line whose letters it holds: the next line starts a third of the way down to its baseline.
        let base: Vec<f64> = l.lines.iter().map(|l| f64::from(l.baseline) - cy).collect();
        self.line_of = (0..self.h).map(|y| base.windows(2).filter(|p| y as f64 >= p[0] + (p[1] - p[0]) * 0.36).count()).collect();
        // The highlight's box holds the tallest mark and the deepest tail of its line.
        let rows: Vec<bool> = self.ink.chunks(self.w.max(1)).map(|r| r.iter().any(|v| *v > 40)).collect();
        for (k, b) in self.boxes.iter_mut().enumerate() {
            let line = l.clusters.iter().find(|c| laid.words[k].contains(&c.range.start)).map(|c| c.line);
            let mut held = (0..self.h).filter(|y| rows[*y] && Some(self.line_of[*y]) == line);
            if let (Some(b), Some(top)) = (b, held.next()) {
                let bottom = held.next_back().unwrap_or(top);
                (b[1], b[3]) = (b[1].min(top as f64 - size * 0.05), b[3].max(bottom as f64 + 1.0 + size * 0.05));
            }
        }
    }

    fn shown(&self, o: Owner, m: &Moment) -> f32 {
        match m.reveal {
            Reveal::All => 1.0,
            Reveal::Letters(n) => {
                let part = (n - f64::from(o.rank)).clamp(0.0, 1.0) as f32;
                ((part * 1.3 - o.into) / 0.3).clamp(0.0, 1.0)
            }
            Reveal::Words(n) => (n - f64::from(o.word.unwrap_or(0))).clamp(0.0, 1.0) as f32,
        }
    }

    /// The letters' colour: the word being said, a word stressed, or the text's own.
    fn fill(&self, o: Owner, m: &Moment) -> [u8; 4] {
        let k = o.word.map(|w| w as usize);
        if k.is_some() && k == m.word {
            match self.style.highlight {
                Highlight::Color => return self.style.accent,
                Highlight::Box => return on(self.style.accent),
                Highlight::None => {}
            }
        }
        if k.is_some_and(|k| self.accented.get(k) == Some(&true)) { self.style.accent } else { self.style.color }
    }

    /// The text at `m`, as a picture to lay on the frame.
    pub(super) fn paint(&self, m: &Moment) -> Sprite {
        let mark = (self.style.highlight == Highlight::Box).then(|| m.word.and_then(|k| self.boxes.get(k).copied().flatten())).flatten().map(|b| {
            let (px, py) = (self.style.size * 0.14, self.style.size * 0.02);
            round_rect(self.w, self.h, [b[0] - px, b[1] - py, b[2] + px, b[3] + py], self.style.size * 0.2)
        });
        let mut px = vec![0u8; self.w * self.h * 4];
        px.par_chunks_mut(self.w * 4).enumerate().for_each(|(y, row)| {
            let line = self.owners.get(self.line_of[y]);
            for (x, o) in row.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                let i = y * self.w + x;
                let owner = line.map(|l| l[x]).unwrap_or_default();
                let shown = self.shown(owner, m);
                let mut c = [0f32; 4];
                if let Some(s) = &self.shadow {
                    lay(&mut c, [0, 0, 0, 255], f32::from(s[i]) / 255.0 * self.style.shadow as f32 * if self.panel.is_some() { 1.0 } else { shown });
                }
                if let (Some(p), Some(panel)) = (&self.panel, &self.style.panel) {
                    lay(&mut c, panel.color, f32::from(p[i]) / 255.0);
                }
                // The bar is cut by the box's round corners.
                if let (Some(b), Some(p)) = (&self.bar, &self.panel) {
                    lay(&mut c, self.style.accent, f32::from(b[i].min(p[i])) / 255.0);
                }
                if let Some(k) = &mark {
                    lay(&mut c, self.style.accent, f32::from(k[i]) / 255.0);
                }
                if let (Some(s), Some((_, color))) = (&self.stroke, self.style.stroke) {
                    let under = mark.as_ref().map_or(0, |k| k[i]);
                    lay(&mut c, color, f32::from(s[i].min(255 - under)) / 255.0 * shown);
                }
                if self.ink[i] > 0 {
                    let mut color = self.fill(owner, m);
                    if let Some(own) = &self.own
                        && own[i] != [255; 3]
                    {
                        color = [own[i][0], own[i][1], own[i][2], color[3]];
                    }
                    lay(&mut c, color, f32::from(self.ink[i]) / 255.0 * shown);
                }
                *o = c.map(|v| (v * 255.0).round().clamp(0.0, 255.0) as u8);
            }
        });
        Sprite { w: self.w, h: self.h, px }
    }

    /// Where the painted text goes for an outer box at `(x, y)`.
    pub(super) fn place(&self, x: f64, y: f64) -> (f64, f64) {
        (x.round() + self.origin.0 as f64, y.round() + self.origin.1 as f64)
    }

    /// The letters' contrast against what is under them in `frame` (WCAG's ratio); `None` when a box or outline carries it.
    pub(super) fn contrast(&self, frame: &[u8], size: (u32, u32), at: (f64, f64)) -> Option<f64> {
        if self.style.panel.as_ref().is_some_and(|p| p.color[3] > 140) || self.style.stroke.is_some() {
            return None;
        }
        let (mut sum, mut n) = (0f64, 0f64);
        for (i, _) in self.ink.iter().enumerate().filter(|(_, v)| **v > 128) {
            let (x, y) = ((i % self.w) as f64 + at.0, (i / self.w) as f64 + at.1);
            if x >= 0.0 && y >= 0.0 && x < f64::from(size.0) && y < f64::from(size.1) {
                let k = (y as usize * size.0 as usize + x as usize) * 3;
                sum += luminance([frame[k], frame[k + 1], frame[k + 2]]);
                n += 1.0;
            }
        }
        let c = self.style.color;
        // The shadow darkens what is behind the letters.
        let (a, b) = (luminance([c[0], c[1], c[2]]), sum / n.max(1.0) * (1.0 - self.style.shadow * 0.6));
        (n > 0.0).then(|| (a.max(b) + 0.05) / (a.min(b) + 0.05))
    }
}

/// Relative luminance (sRGB).
fn luminance(c: [u8; 3]) -> f64 {
    let l = c.map(|v| f64::from(photal_color::convert::srgb_to_linear(f32::from(v) / 255.0)));
    0.2126 * l[0] + 0.7152 * l[1] + 0.0722 * l[2]
}

/// Black or white, whichever reads on `c`.
fn on(c: [u8; 4]) -> [u8; 4] {
    if luminance([c[0], c[1], c[2]]) > 0.3 { [16, 16, 16, 255] } else { [255; 4] }
}

/// `color` laid over a premultiplied pixel at `a`.
fn lay(under: &mut [f32; 4], color: [u8; 4], a: f32) {
    let a = a * f32::from(color[3]) / 255.0;
    if a <= 0.0 {
        return;
    }
    for (u, c) in under.iter_mut().zip([color[0], color[1], color[2], 255]) {
        *u = f32::from(c) / 255.0 * a + *u * (1.0 - a);
    }
}

/// The engine's drawing on a canvas whose corner is at `at`: coverage, and the colours when any pixel has its own.
fn draw(engine: &mut TextEngine, layer: &TextLayer, at: (i32, i32), w: usize, h: usize) -> (Vec<u8>, Option<Vec<[u8; 3]>>) {
    let (_, r) = engine.render(layer, 72.0, PixelFormat::RGBA8);
    let mut ink = vec![0u8; w * h];
    let mut own = vec![[255u8; 3]; w * h];
    let mut any = false;
    let mut px = [0f32; 4];
    for y in r.rect.y0.max(at.1)..r.rect.y1.min(at.1 + h as i32) {
        for x in r.rect.x0.max(at.0)..r.rect.x1.min(at.0 + w as i32) {
            r.surface.read_pixel(x, y, &mut px);
            let i = (y - at.1) as usize * w + (x - at.0) as usize;
            ink[i] = (px[3].clamp(0.0, 1.0) * 255.0).round() as u8;
            if ink[i] > 0 && px[..3].iter().any(|v| *v < 0.94) {
                own[i] = [px[0], px[1], px[2]].map(|v| (v.clamp(0.0, 1.0) * 254.0) as u8);
                any = true;
            }
        }
    }
    (ink, any.then_some(own))
}

/// The letters of `text` that `family` cannot draw.
pub(super) fn missing(engine: &mut TextEngine, family: &str, weight: u16, text: &str) -> String {
    let have = engine.fonts.charmap(family, weight, false);
    let mut out: Vec<char> = text.chars().filter(|c| c.is_alphabetic() && have.binary_search(c).is_err()).collect();
    out.sort_unstable();
    out.dedup();
    out.into_iter().take(8).collect()
}

#[cfg(test)]
pub(super) fn plain_style(size: f64) -> Style {
    Style {
        family: String::new(),
        weight: 400,
        size,
        color: [255; 4],
        accent: [255, 200, 0, 255],
        align: Align::Center,
        line_height: 1.3,
        panel: None,
        shadow: 0.0,
        stroke: None,
        highlight: Highlight::None,
        emphasis: Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: Moment = Moment { reveal: Reveal::All, word: None };

    fn ink(s: &Sprite) -> u64 {
        s.px.as_chunks::<4>().0.iter().map(|p| u64::from(p[3])).sum()
    }

    #[test]
    fn direction_comes_from_the_first_letter() {
        assert!(rtl("مرحبا Photal") && rtl("12 مرحبا") && !rtl("Photal مرحبا") && !rtl("123"));
    }

    #[test]
    fn lines_are_balanced_and_stay_within_the_width() {
        let mut e = TextEngine::new();
        let st = plain_style(20.0);
        let text = "one two three four five six seven eight nine ten eleven";
        let laid = Laid::new(&mut e, text, None, &st, 400.0);
        assert_eq!(laid.lines(), 2);
        let w: Vec<f32> = laid.layout.lines.iter().map(|l| l.x1 - l.x0).collect();
        assert!((w[0] - w[1]).abs() < 0.35 * w[0], "{w:?}");
        assert!(laid.size().0 <= 400.0);
    }

    #[test]
    fn a_typewriter_only_uncovers_the_whole_drawing_and_starts_at_the_right_in_arabic() {
        let mut e = TextEngine::with_system_fonts();
        let laid = Laid::new(&mut e, "السلام عليكم", None, &plain_style(40.0), 900.0);
        let art = Art::new(&mut e, &laid);
        let whole = art.paint(&ALL);
        let n = laid.clusters() as f64;
        assert_eq!(art.paint(&Moment { reveal: Reveal::Letters(n), word: None }).px, whole.px);
        assert_eq!(ink(&art.paint(&Moment { reveal: Reveal::Letters(0.0), word: None })), 0);
        let part = art.paint(&Moment { reveal: Reveal::Letters(3.0), word: None });
        assert!(ink(&part) > 0 && ink(&part) < ink(&whole) / 2);
        assert!(part.px.iter().zip(&whole.px).all(|(a, b)| a <= b), "nothing is drawn that the whole does not hold");
        let left = part.px.as_chunks::<4>().0.iter().enumerate().filter(|(i, p)| i % part.w < part.w / 2 && p[3] > 0).count();
        assert_eq!(left, 0, "the first letters stand on the right half");
    }

    #[test]
    fn a_highlight_colours_only_its_word() {
        let mut e = TextEngine::new();
        let st = Style { highlight: Highlight::Color, ..plain_style(40.0) };
        let laid = Laid::new(&mut e, "red blue", None, &st, 900.0);
        let art = Art::new(&mut e, &laid);
        let s = art.paint(&Moment { reveal: Reveal::All, word: Some(1) });
        let (mut left, mut right) = (0, 0);
        for (i, p) in s.px.as_chunks::<4>().0.iter().enumerate().filter(|(_, p)| p[3] == 255) {
            let accent = p[2] < 10;
            assert!(accent || p[2] == 255);
            if accent {
                if i % s.w < s.w / 3 { left += 1 } else { right += 1 }
            }
        }
        assert!(left == 0 && right > 100);
        assert_eq!(laid.word_count(), 2);
        assert!((laid.pace()[1].1 - 1.0).abs() < 1e-9);
    }

    #[test]
    fn an_outline_is_as_wide_as_asked() {
        let mut ink = vec![0u8; 21 * 21];
        ink[10 * 21 + 10] = 255;
        let d = distances(&ink, 21, 21);
        assert!((d[10 * 21 + 14] - 4.0).abs() < 1e-3 && (d[7 * 21 + 6] - 5.0).abs() < 1e-3);
    }
}
