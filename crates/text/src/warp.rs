//! Warp Text: bends the glyph outlines of a type layer with one of Photoshop's fifteen warp
//! styles (the PSD `warp` descriptor's `warpStyle`).
//!
//! The style math lives in `photal_geom::warp` (shared with Edit › Transform › Warp): our
//! own closed-form approximations of each style's look (observed behaviour, not Adobe's
//! formulas), the identity at `bend = 0` and continuous in `bend`. The mapping is evaluated per
//! point; the renderer subdivides long segments so straight edges bend.

use photal_doc::text::{PathEffect, TextShape, TextWarp};
use photal_doc::vector::Subpath;
use photal_geom::warp::{StyleWarp, WarpStyle};

/// Warp styles in Photoshop's menu order: (PSD `warpStyle` value, short id used by commands).
pub const STYLES: [(&str, &str); 15] = [
    ("warpArc", "arc"),
    ("warpArcLower", "arcLower"),
    ("warpArcUpper", "arcUpper"),
    ("warpArch", "arch"),
    ("warpBulge", "bulge"),
    ("warpShellLower", "shellLower"),
    ("warpShellUpper", "shellUpper"),
    ("warpFlag", "flag"),
    ("warpWave", "wave"),
    ("warpFish", "fish"),
    ("warpRise", "rise"),
    ("warpFisheye", "fisheye"),
    ("warpInflate", "inflate"),
    ("warpSqueeze", "squeeze"),
    ("warpTwist", "twist"),
];

/// PSD style name (`warpArc`) for a short id (`arc`, case-insensitive) or a PSD name.
pub fn psd_style(id: &str) -> Option<&'static str> {
    let l = id.to_ascii_lowercase();
    if l == "none" || l == "warpnone" {
        return Some("warpNone");
    }
    STYLES.iter().find(|(psd, short)| psd.to_ascii_lowercase() == l || short.to_ascii_lowercase() == l).map(|(psd, _)| *psd)
}

/// Short id (`flag`, `none`) for a PSD style name (`warpFlag`, `warpNone`): the reverse of [`psd_style`].
pub fn short_style(psd: &str) -> Option<&'static str> {
    if psd == "warpNone" {
        return Some("none");
    }
    STYLES.iter().find(|(p, _)| *p == psd).map(|(_, short)| *short)
}

/// Where a glyph goes when the layout is bent: see [`Warp::place_glyph`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Placement {
    /// Not path text: bend the outline point by point with [`Warp::apply`].
    Bend,
    /// Beyond either end of the path: the glyph is not drawn.
    Hidden,
    /// Path text: the glyph keeps its shape and is moved rigidly by this text-space map
    /// (`[a, b, c, d, e, f]`, applied to text-space points).
    Frame([f64; 6]),
}

/// A warp prepared for one layout: the shared style math of
/// [`photal_geom::warp::StyleWarp`] (also used by Edit › Transform › Warp) over the text box,
/// or a path the type runs along.
#[derive(Clone, Debug)]
pub struct Warp(Kind);

#[derive(Clone, Debug)]
enum Kind {
    Style(Box<StyleWarp>),
    Path(PathFrame),
}

impl Warp {
    /// Prepares `w` for text whose bounds are `[x0, y0, x1, y1]` (text space). `None` for
    /// `warpNone`, unknown styles, an all-zero warp or empty bounds.
    pub fn new(w: &TextWarp, bounds: [f32; 4]) -> Option<Warp> {
        let style = WarpStyle::parse(&w.style).filter(|s| s.is_preset() && s.psd_name() == w.style)?;
        StyleWarp::new(style, f64::from(w.value), f64::from(w.horizontal_distortion), f64::from(w.vertical_distortion), !w.horizontal, bounds.map(f64::from))
            .map(|s| Warp(Kind::Style(Box::new(s))))
    }

    /// The deformation of type on a path (`None` for any other shape, or a path without length).
    pub fn on_path(shape: &TextShape) -> Option<Warp> {
        let TextShape::Path { path, start, flip } = shape else { return None };
        PathFrame::new(path, *start, *flip).map(|f| Warp(Kind::Path(f)))
    }

    /// Path text with its logical left edge after paragraph alignment. A closed path has
    /// one lap of capacity from this edge, including centred and right-aligned text whose
    /// coordinates start below zero. Open paths keep their existing endpoint clipping.
    pub fn on_path_with_text_start(shape: &TextShape, text_start: f64) -> Option<Warp> {
        if !text_start.is_finite() {
            return None;
        }
        let mut warp = Self::on_path(shape)?;
        if let Kind::Path(frame) = &mut warp.0 {
            frame.text_start = text_start;
        }
        Some(warp)
    }

    /// IbnKabed build (TYPE-218-1): this path type with the path type `effect`, moved `shift` px across the path
    /// (positive: towards the descenders' side); `middle` is how far above the baseline the middle of the line is.
    /// Vertical type runs its columns' down direction along the path. Unchanged for Warp Text.
    pub fn with_path_type(mut self, effect: PathEffect, shift: f64, middle: f64, vertical: bool) -> Warp {
        if let Kind::Path(frame) = &mut self.0 {
            frame.vertical = vertical;
            frame.effect = effect;
            frame.shift = if shift.is_finite() { shift } else { 0.0 };
            frame.middle = if middle.is_finite() { middle } else { 0.0 };
        }
        self
    }

    /// Text-space x nearest a point on a type path, using the same seam and one-lap
    /// interval as glyph placement. Used when clicking to place the caret after the seam.
    pub fn path_text_x(&self, x: f64, y: f64) -> Option<f64> {
        let Kind::Path(frame) = &self.0 else { return None };
        if !x.is_finite() || !y.is_finite() {
            return None;
        }
        let offset = frame.project(x, y) - frame.start;
        Some(if frame.closed { (offset - frame.text_start).rem_euclid(frame.length()) + frame.text_start } else { offset })
    }

    /// IbnKabed build: how far a point is across a type path from the path itself, on the descenders' side when
    /// positive (whatever the path type alignment). `None` for Warp Text.
    pub fn path_side(&self, x: f64, y: f64) -> Option<f64> {
        let Kind::Path(frame) = &self.0 else { return None };
        let (p, t) = frame.at(frame.project(x, y));
        let d = (y - p.1) * t.0 - (x - p.0) * t.1;
        d.is_finite().then_some(d)
    }

    /// The path type alignment's shift across the path (0 for Warp Text), as given to [`Warp::with_path_type`].
    pub fn path_shift(&self) -> f64 {
        match &self.0 {
            Kind::Path(frame) => frame.shift,
            Kind::Style(_) => 0.0,
        }
    }

    /// Caret hit testing in the occupied text interval. In a closed path's unused gap,
    /// choose the nearer endpoint along the path instead of always choosing the last caret.
    pub fn path_text_x_near_text(&self, x: f64, y: f64, text_end: f64) -> Option<f64> {
        let offset = self.path_text_x(x, y)?;
        let Kind::Path(frame) = &self.0 else { return None };
        if frame.closed && text_end.is_finite() && offset > text_end {
            let previous = offset - frame.length();
            if frame.text_start - previous < offset - text_end {
                return Some(previous);
            }
        }
        Some(offset)
    }

    /// Longest segment (text-space px) worth sending through [`Warp::apply`] unsplit.
    pub fn max_segment(&self) -> f64 {
        match &self.0 {
            Kind::Style(s) => s.max_segment(),
            Kind::Path(_) => 2.0,
        }
    }

    /// Maps a text-space point.
    pub fn apply(&self, x: f64, y: f64) -> (f64, f64) {
        match &self.0 {
            Kind::Style(s) => s.apply(x, y),
            Kind::Path(p) => p.apply(x, y),
        }
    }

    /// How to place a glyph whose centre is at `cx` along its line (text-space x, or y in vertical type).
    pub fn place_glyph(&self, cx: f64) -> Placement {
        match &self.0 {
            Kind::Style(_) => Placement::Bend,
            Kind::Path(p) => p.frame(cx).map_or(Placement::Hidden, Placement::Frame),
        }
    }
}

/// The arc length along `path`, measured as type on it measures it (from the end it starts at
/// with `flip`), of the point on the path nearest (`x`, `y`): the `start` that puts the type's
/// origin where the Type tool clicked on the path. `None` for a path without length.
pub fn arc_length_at(path: &Subpath, flip: bool, x: f64, y: f64) -> Option<f64> {
    PathFrame::new(path, 0.0, flip).map(|f| f.project(x, y))
}

/// The length of a type path as type on it is measured; `None` without length.
pub fn path_length(path: &Subpath) -> Option<f64> {
    PathFrame::new(path, 0.0, false).map(|f| f.length())
}

/// Most cubic segments of a type path that are followed (a hostile file cannot make this large).
const MAX_PATH_SEGMENTS: usize = 4096;

/// A flattened path with arc lengths: text-space `x` is arc length from `start`, `y` the
/// distance to the left of the direction of travel (the side the glyph tops point to).
#[derive(Clone, Debug)]
struct PathFrame {
    pts: Vec<(f64, f64)>,
    /// Arc length at each point.
    cum: Vec<f64>,
    start: f64,
    closed: bool,
    text_start: f64,
    effect: PathEffect,
    /// Added to every text-space `y` (the path type alignment).
    shift: f64,
    /// The height of the line's middle above the baseline, which Gravity turns glyphs about.
    middle: f64,
    vertical: bool,
    /// The middle of the path's bounds, which Gravity's verticals point to.
    centre: (f64, f64),
}

impl PathFrame {
    fn new(path: &Subpath, start: f32, flip: bool) -> Option<PathFrame> {
        let mut pts: Vec<(f64, f64)> = Vec::new();
        for seg in path.segments().iter().take(MAX_PATH_SEGMENTS) {
            let p = seg.map(|q| (q.x, q.y));
            if p.iter().any(|q| !q.0.is_finite() || !q.1.is_finite()) {
                return None;
            }
            let poly = (p[1].0 - p[0].0).hypot(p[1].1 - p[0].1) + (p[2].0 - p[1].0).hypot(p[2].1 - p[1].1) + (p[3].0 - p[2].0).hypot(p[3].1 - p[2].1);
            let n = ((poly / 2.0).ceil() as usize).clamp(4, 128);
            if pts.is_empty() {
                pts.push(p[0]);
            }
            for i in 1..=n {
                let t = i as f64 / n as f64;
                let u = 1.0 - t;
                let (a, b, c, d) = (u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t);
                pts.push((a * p[0].0 + b * p[1].0 + c * p[2].0 + d * p[3].0, a * p[0].1 + b * p[1].1 + c * p[2].1 + d * p[3].1));
            }
        }
        // Drop repeated points so every piece has a direction.
        pts.dedup_by(|b, a| (b.0 - a.0).abs() < 1e-9 && (b.1 - a.1).abs() < 1e-9);
        if flip {
            pts.reverse();
        }
        let mut cum = Vec::with_capacity(pts.len());
        let mut acc = 0.0;
        for (i, p) in pts.iter().enumerate() {
            if let Some(q) = i.checked_sub(1).and_then(|j| pts.get(j)) {
                acc += (p.0 - q.0).hypot(p.1 - q.1);
            }
            cum.push(acc);
        }
        let (lo, hi) = pts.iter().fold(((f64::INFINITY, f64::INFINITY), (f64::NEG_INFINITY, f64::NEG_INFINITY)), |(lo, hi), p| {
            ((lo.0.min(p.0), lo.1.min(p.1)), (hi.0.max(p.0), hi.1.max(p.1)))
        });
        (pts.len() >= 2 && acc.is_finite() && acc > 1e-6 && start.is_finite()).then(|| PathFrame {
            pts,
            cum,
            // A click at the seam may project to either 0 or length (then round as f32).
            start: if path.closed { f64::from(start).rem_euclid(acc) } else { f64::from(start) },
            closed: path.closed,
            text_start: 0.0,
            effect: PathEffect::Rainbow,
            shift: 0.0,
            middle: 0.0,
            vertical: false,
            centre: ((lo.0 + hi.0) / 2.0, (lo.1 + hi.1) / 2.0),
        })
    }

    fn length(&self) -> f64 {
        self.cum.last().copied().unwrap_or(0.0)
    }

    /// Arc length of the point on the flattened path nearest (`x`, `y`).
    fn project(&self, x: f64, y: f64) -> f64 {
        let mut best = (f64::INFINITY, 0.0);
        for (i, w) in self.pts.windows(2).enumerate() {
            let [a, b] = [w[0], w[1]];
            let (dx, dy) = (b.0 - a.0, b.1 - a.1);
            let len2 = dx * dx + dy * dy;
            let t = if len2 > 0.0 { (((x - a.0) * dx + (y - a.1) * dy) / len2).clamp(0.0, 1.0) } else { 0.0 };
            let d = (a.0 + dx * t - x).hypot(a.1 + dy * t - y);
            if d < best.0 {
                best = (d, self.cum.get(i).copied().unwrap_or(0.0) + len2.sqrt() * t);
            }
        }
        best.1
    }

    /// Point and unit tangent: closed paths wrap; open paths extend their end tangents.
    fn at(&self, s: f64) -> ((f64, f64), (f64, f64)) {
        let s = if self.closed { s.rem_euclid(self.length()) } else { s };
        let last = self.pts.len() - 1;
        let i = self.cum.partition_point(|&c| c < s).clamp(1, last);
        let (a, b) = (self.pts[i - 1], self.pts[i]);
        let len = (b.0 - a.0).hypot(b.1 - a.1).max(1e-12);
        let t = ((b.0 - a.0) / len, (b.1 - a.1) / len);
        let along = s - self.cum[i - 1];
        ((a.0 + t.0 * along, a.1 + t.1 * along), t)
    }

    fn apply(&self, x: f64, y: f64) -> (f64, f64) {
        let (x, y) = if self.vertical { (y, -x) } else { (x, y) };
        let (p, _, down) = self.axes(self.start + x);
        let y = y + self.shift;
        (p.0 + down.0 * y, p.1 + down.1 * y)
    }

    /// Where arc length `s` is, and the directions text-space x and y take there under the path type effect.
    #[allow(clippy::type_complexity)]
    fn axes(&self, s: f64) -> ((f64, f64), (f64, f64), (f64, f64)) {
        let (p, t) = self.at(s);
        let normal = (-t.1, t.0);
        let (across, down) = match self.effect {
            PathEffect::Rainbow => (t, normal),
            PathEffect::Skew => (t, (0.0, 1.0)),
            PathEffect::Ribbon => ((1.0, 0.0), normal),
            PathEffect::StairStep => ((1.0, 0.0), (0.0, 1.0)),
            PathEffect::Gravity => {
                let c = (self.centre.0 - p.0, self.centre.1 - p.1);
                let len = c.0.hypot(c.1);
                if len < 1e-6 {
                    (t, normal)
                } else {
                    // On the side the type stands on, so it never turns over.
                    let side = if c.0 * normal.0 + c.1 * normal.1 < 0.0 { -len } else { len };
                    let down = (c.0 / side, c.1 / side);
                    // Photoshop leans the glyph about the middle of the line, not about its baseline (measured on
                    // the wave capture).
                    let h = self.middle;
                    return ((p.0 + (down.0 - normal.0) * h, p.1 + (down.1 - normal.1) * h), t, down);
                }
            }
        };
        (p, across, down)
    }

    /// The rigid map for a glyph centred at text-space `cx`; `None` outside the path.
    fn frame(&self, cx: f64) -> Option<[f64; 6]> {
        let s = self.start + cx;
        if !cx.is_finite()
            || if self.closed {
                // Stop after one lap of text, not at the arbitrary first knot. A half-open
                // interval excludes the first duplicate location at the next revolution.
                !(self.text_start..self.text_start + self.length()).contains(&cx)
            } else {
                !(0.0..=self.length()).contains(&s)
            }
        {
            return None;
        }
        let (p, x, y) = self.axes(s);
        let lift = self.shift;
        // Text x is across the column, away from the side `y` points to.
        let [a, b, c, d] = if self.vertical { [-y.0, -y.1, x.0, x.1] } else { [x.0, x.1, y.0, y.1] };
        Some([a, b, c, d, p.0 - x.0 * cx + y.0 * lift, p.1 - x.1 * cx + y.1 * lift])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn warp(style: &str, value: f32) -> Warp {
        let w = TextWarp { style: psd_style(style).unwrap().into(), value, horizontal_distortion: 0.0, vertical_distortion: 0.0, horizontal: true };
        Warp::new(&w, [0.0, -40.0, 200.0, 10.0]).unwrap()
    }

    /// #218: the Warp Text dialog shows a layer's PSD style by its short id.
    #[test]
    fn short_ids_round_trip_with_psd_styles() {
        assert_eq!(short_style("warpFlag"), Some("flag"));
        assert_eq!(short_style("warpNone"), Some("none"));
        assert_eq!(short_style("warpCustom"), None);
        for (psd, short) in STYLES {
            assert_eq!(short_style(psd), Some(short));
            assert_eq!(psd_style(short_style(psd).unwrap()), Some(psd));
        }
    }

    /// The Type tool's click on a path: the nearest point's arc length, from the other end with flip.
    #[test]
    fn arc_length_at_projects_onto_the_path() {
        let line = Subpath::polyline(&[(0.0, 0.0), (100.0, 0.0), (100.0, 50.0)]);
        let at = |flip, x, y| arc_length_at(&line, flip, x, y).unwrap();
        assert!((at(false, 30.0, -8.0) - 30.0).abs() < 1e-6);
        assert!((at(false, 110.0, 20.0) - 120.0).abs() < 1e-6, "on the second segment");
        assert!((at(true, 30.0, -8.0) - 120.0).abs() < 1e-6, "flipped: measured from the far end");
        assert!(at(false, -50.0, 0.0).abs() < 1e-6, "clamped to the start");
        assert!(arc_length_at(&Subpath::polyline(&[(5.0, 5.0), (5.0, 5.0)]), false, 0.0, 0.0).is_none());
    }

    #[test]
    fn styles_resolve_and_none_is_identity() {
        assert_eq!(psd_style("Arc"), Some("warpArc"));
        assert_eq!(psd_style("warpTwist"), Some("warpTwist"));
        assert_eq!(psd_style("none"), Some("warpNone"));
        assert_eq!(psd_style("spiral"), None);
        let none = TextWarp { style: "warpNone".into(), value: 50.0, ..Default::default() };
        assert!(Warp::new(&none, [0.0, 0.0, 10.0, 10.0]).is_none());
        let flat = TextWarp { style: "warpArc".into(), value: 0.0, ..Default::default() };
        assert!(Warp::new(&flat, [0.0, 0.0, 10.0, 10.0]).is_none());
    }

    #[test]
    fn every_style_is_continuous_and_fixes_the_centre_column() {
        for (_, id) in STYLES {
            let w = warp(id, 50.0);
            let (x, y) = w.apply(100.0, -15.0);
            assert!(x.is_finite() && y.is_finite(), "{id}");
            // Tiny bends barely move anything.
            let t = warp(id, 0.5);
            let (x2, y2) = t.apply(20.0, 0.0);
            assert!((x2 - 20.0).abs() < 2.0 && y2.abs() < 2.0, "{id}: {x2},{y2}");
        }
    }

    #[test]
    fn arc_raises_the_middle_relative_to_the_ends() {
        let w = warp("arc", 50.0);
        let mid = w.apply(100.0, -15.0);
        let end = w.apply(0.0, -15.0);
        // As in Photoshop: the bottom edge keeps its corners, the middle rises and the ends of
        // the upper rows swing out and down along the arc.
        let corner = w.apply(0.0, 10.0);
        assert!(corner.0.abs() < 1e-9 && (corner.1 - 10.0).abs() < 1e-9, "{corner:?}");
        assert!(mid.1 < -15.0, "the middle rises: {mid:?}");
        assert!(end.1 > mid.1 + 5.0, "ends drop below the centre: {end:?}");
        assert!(end.0 < 0.0, "ends swing out along the arc: {end:?}");
        // A negative bend smiles.
        let s = warp("arc", -50.0);
        assert!(s.apply(0.0, -15.0).1 < -20.0);
    }

    #[test]
    fn bulge_and_squeeze_change_height_in_the_middle() {
        let b = warp("bulge", 50.0);
        assert!(b.apply(100.0, -40.0).1 < -50.0);
        // Squeeze (Photoshop) pinches the sides in while the top and bottom bow out a little.
        let s = warp("squeeze", 50.0);
        assert!(s.apply(0.0, -15.0).0 > 10.0, "{:?}", s.apply(0.0, -15.0));
        assert!(s.apply(100.0, -40.0).1 < -40.0);
    }
}

#[cfg(test)]
#[path = "closed_path_tests.rs"]
mod closed_path_tests;
