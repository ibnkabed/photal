//! Type on a path in a PSD (#7962): the path lives only in the type layer's frame in the
//! document's `Txt2` block (EngineData marks such a layer as box text, `ShapeType 1`, with the
//! path's bounds as its `BoxBounds`).
//!
//! Observed layout (Photoshop 2026, `text/path-circle.psd` and `text/path-wave-open.psd` in
//! photal-corpus): a frame `<< /0 << /1 << /0 [ … ] >> /2 << /0 2 /2 [ matrix ] … >> >> >>`
//! has the kind `/2 /0` (absent for point text, 1 for a text box, 2 for type on a path) and its
//! outline at `/1 /0` as a flat list of cubic Bézier segments, eight numbers each
//! (`p0 c1 c2 p1`, the next segment starting where the previous one ends, a closed path ending
//! where it started), in the frame's space; `/2 /2` maps the frame's space to the `TySh` text
//! space. On a closed path Photoshop sets the type from the path's last anchor (the circle's
//! glyph 0 sits on its fourth anchor and runs on through the first), on an open path from its
//! first. Neither oracle has a moved start or flipped type, so those are written into the path
//! itself (see [`frame_path`]).

use photal_doc::TextLayer;
use photal_doc::text::{PathAlign, PathEffect, PathType, TextAlign, TextShape};
use photal_doc::vector::{Knot, Path, PathOp, Subpath};
use photal_geom::{Affine, Point};

use crate::engine_data::Value as E;

/// The `Txt2` frame kind (`/2 /0`) of type on a path.
pub(crate) const PATH_FRAME: i64 = 2;
/// The `Txt2` frame kind (`/2 /0`) of a text box.
const BOX_FRAME: i64 = 1;
/// Most cubic segments read from a frame (a hostile file cannot make this large).
const MAX_SEGMENTS: usize = 4096;
/// How close (px) two points must be to count as the same: Photoshop writes a segment's start as
/// an exact copy of the previous segment's end.
const SAME: f64 = 1e-3;

/// The kind of the frame dictionary `frame` (the entry's `/0`): 0 point text, 1 box, 2 path.
pub(crate) fn frame_kind(frame: &E) -> i64 {
    frame.path(&["2", "0"]).and_then(E::as_i64).unwrap_or(0)
}

/// Every entry of `v` as a finite number, or `None`.
fn numbers(v: &E) -> Option<Vec<f64>> {
    v.as_array()?.iter().map(E::as_f64).collect()
}

fn same(a: Point, b: Point) -> bool {
    (a.x - b.x).hypot(a.y - b.y) <= SAME
}

/// Whether the handles `a` (in) and `b` (out) of `anchor` are collinear on opposite sides.
fn smooth(anchor: Point, a: Point, b: Point) -> bool {
    let (ax, ay, bx, by) = (a.x - anchor.x, a.y - anchor.y, b.x - anchor.x, b.y - anchor.y);
    let (la, lb) = (ax.hypot(ay), bx.hypot(by));
    la > SAME && lb > SAME && (ax * by - ay * bx).abs() <= 1e-3 * la * lb && ax * bx + ay * by < 0.0
}

fn knot(in_ctrl: Point, anchor: Point, out_ctrl: Point) -> Knot {
    Knot { anchor, in_ctrl, out_ctrl, smooth: smooth(anchor, in_ctrl, out_ctrl) }
}

/// The cubic segments of the frame `frame` (the entry's `/0`), in the `TySh` text space. `Err` says why they can't be read.
fn segments_of(frame: &E) -> Result<Vec<[Point; 4]>, String> {
    let raw = frame.path(&["1", "0"]).ok_or("the frame has no path")?;
    let v = numbers(raw).ok_or("a path coordinate is not a number")?;
    if v.is_empty() || v.len() % 8 != 0 {
        return Err(format!("its path has {} coordinates, not whole curve segments", v.len()));
    }
    if v.len() / 8 > MAX_SEGMENTS {
        return Err(format!("its path has more than {MAX_SEGMENTS} segments"));
    }
    let matrix = match frame.path(&["2", "2"]) {
        None => Affine::IDENTITY,
        Some(m) => {
            let Some([a, b, c, d, e, f]) = numbers(m).and_then(|m| <[f64; 6]>::try_from(m).ok()) else {
                return Err("its frame matrix is not six numbers".into());
            };
            let m = Affine { m: [a, b, c, d, e, f] };
            let det = m.determinant();
            if !det.is_finite() || det.abs() <= 1e-12 {
                return Err("its frame matrix is degenerate".into());
            }
            m
        }
    };
    let pts: Vec<Point> = v.as_chunks::<2>().0.iter().map(|&[x, y]| matrix.apply(Point::new(x, y))).collect();
    if pts.iter().any(|p| !p.x.is_finite() || !p.y.is_finite()) {
        return Err("its path is out of range".into());
    }
    Ok(pts.as_chunks::<4>().0.to_vec())
}

/// One connected run of segments as a subpath starting at the first segment, closed when it ends where it began. `None`
/// when it has no length.
fn subpath(segs: &[[Point; 4]]) -> Option<Subpath> {
    let (first, last) = (segs.first()?, segs.last()?);
    let pts = || segs.iter().flatten();
    let (x0, x1) = pts().fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), p| (lo.min(p.x), hi.max(p.x)));
    let (y0, y1) = pts().fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), p| (lo.min(p.y), hi.max(p.y)));
    if x1 - x0 <= SAME && y1 - y0 <= SAME {
        return None;
    }
    let closed = same(last[3], first[0]);
    let mut knots: Vec<Knot> = Vec::with_capacity(segs.len() + 1);
    for (i, s) in segs.iter().enumerate() {
        let prev = match i.checked_sub(1).and_then(|j| segs.get(j)) {
            Some(p) => p[2],
            None if closed => last[2],
            None => s[0],
        };
        knots.push(knot(prev, s[0], s[1]));
    }
    if !closed {
        knots.push(knot(last[2], last[3], last[3]));
    }
    Some(Subpath { closed, knots, op: PathOp::Combine })
}

/// The type path of a path frame `frame` (the entry's `/0`), in the `TySh` text space, with the
/// type starting at its first knot. `Err` says why it can't be read (the caller keeps the box or
/// point text EngineData describes).
pub(crate) fn read(frame: &E) -> Result<Subpath, String> {
    let segs = segments_of(frame)?;
    if segs.windows(2).any(|w| matches!(w, [a, b] if !same(a[3], b[0]))) {
        return Err("its path has more than one piece".into());
    }
    let mut path = subpath(&segs).ok_or("its path has no length")?;
    if path.closed {
        // The type starts on the closing segment: from the last anchor.
        path.knots.rotate_right(1);
    }
    Ok(path)
}

/// IbnKabed build (TYPE-218-10): the closed path of an area type frame, in the `TySh` text space. Photoshop 28 stores
/// area type as a text box frame (`/2 /0 1`) whose outline is the path itself (`area-circle-english.psd`), so a frame
/// whose outline is one upright rectangle is an ordinary text box: `None`. A piece lying inside an earlier one is a hole.
pub(crate) fn read_area(frame: &E) -> Option<Path> {
    if frame_kind(frame) != BOX_FRAME {
        return None;
    }
    let segs = segments_of(frame).ok()?;
    let mut subpaths: Vec<Subpath> = Vec::new();
    let mut start = 0;
    for i in 1..=segs.len() {
        if i < segs.len() && matches!((segs.get(i - 1), segs.get(i)), (Some(a), Some(b)) if same(a[3], b[0]) && !same(a[3], segs.get(start)?[0])) {
            continue;
        }
        let mut piece = subpath(segs.get(start..i)?)?;
        if !piece.closed {
            return None;
        }
        let inside = |outer: &Subpath| {
            Path::new(vec![outer.clone()])
                .control_bounds()
                .zip(Path::new(vec![piece.clone()]).control_bounds())
                .is_some_and(|(o, p)| p.0 >= o.0 && p.1 >= o.1 && p.2 <= o.2 && p.3 <= o.3)
        };
        if subpaths.iter().any(inside) {
            piece.op = PathOp::Subtract;
        }
        subpaths.push(piece);
        start = i;
    }
    (!matches!(subpaths.as_slice(), [one] if upright_rectangle(one))).then(|| Path::new(subpaths))
}

/// Whether `path` is an axis-aligned rectangle of four straight sides.
fn upright_rectangle(path: &Subpath) -> bool {
    let straight = path.knots.iter().all(|k| same(k.anchor, k.in_ctrl) && same(k.anchor, k.out_ctrl));
    let axis = |a: Point, b: Point| (a.x - b.x).abs() <= SAME || (a.y - b.y).abs() <= SAME;
    let anchors: Vec<Point> = path.knots.iter().map(|k| k.anchor).collect();
    path.closed && straight && anchors.len() == 4 && (0..4).all(|i| matches!((anchors.get(i), anchors.get((i + 1) % 4)), (Some(a), Some(b)) if axis(*a, *b)))
}

/// `path` with its knots in the opposite order (the segments run backwards).
fn reversed(path: &Subpath) -> Subpath {
    let mut knots: Vec<Knot> = path.knots.iter().rev().map(|k| Knot { anchor: k.anchor, in_ctrl: k.out_ctrl, out_ctrl: k.in_ctrl, smooth: k.smooth }).collect();
    if path.closed {
        // Keep the first knot first: k0, k(n-1), …, k1.
        knots.rotate_right(1);
    }
    Subpath { closed: path.closed, knots, op: path.op }
}

fn lerp(a: Point, b: Point, t: f64) -> Point {
    Point::new(a.x + (b.x - a.x) * t, a.y + (b.y - a.y) * t)
}

fn cubic(s: &[Point; 4], t: f64) -> Point {
    let (a, b, c) = (lerp(s[0], s[1], t), lerp(s[1], s[2], t), lerp(s[2], s[3], t));
    lerp(lerp(a, b, t), lerp(b, c, t), t)
}

/// Pieces each segment is measured in for [`starting_at`].
const STEPS: usize = 64;

/// `path` starting `s` px along it (the type origin moved there): an open path loses the part
/// before `s`, a closed one starts at a new smooth knot there. Unchanged for `s` at or before the
/// start, or (open) at or past the end.
fn starting_at(path: &Subpath, s: f64) -> Subpath {
    let segs = path.segments();
    let lengths: Vec<f64> = segs
        .iter()
        .map(|seg| {
            (1..=STEPS)
                .map(|i| (cubic(seg, (i - 1) as f64 / STEPS as f64), cubic(seg, i as f64 / STEPS as f64)))
                .map(|(a, b)| (b.x - a.x).hypot(b.y - a.y))
                .sum()
        })
        .collect();
    let total: f64 = lengths.iter().sum();
    if !s.is_finite() || !total.is_finite() || total <= SAME {
        return path.clone();
    }
    let s = if path.closed { s.rem_euclid(total) } else { s };
    if s <= SAME || s >= total - SAME {
        return path.clone();
    }
    // The segment and parameter at arc length `s` (linear within a measured piece).
    let mut left = s;
    let mut at = None;
    for (i, (seg, len)) in segs.iter().zip(&lengths).enumerate() {
        if left > *len {
            left -= len;
            continue;
        }
        let mut walked = 0.0;
        for k in 1..=STEPS {
            let (t0, t1) = ((k - 1) as f64 / STEPS as f64, k as f64 / STEPS as f64);
            let (a, b) = (cubic(seg, t0), cubic(seg, t1));
            let piece = (b.x - a.x).hypot(b.y - a.y);
            if walked + piece >= left || k == STEPS {
                let f = if piece > 0.0 { ((left - walked) / piece).clamp(0.0, 1.0) } else { 0.0 };
                at = Some((i, t0 + (t1 - t0) * f, *seg));
                break;
            }
            walked += piece;
        }
        break;
    }
    let Some((i, t, seg)) = at else { return path.clone() };
    // de Casteljau: left half p0 a ab m, right half m bc c p3.
    let (a, b, c) = (lerp(seg[0], seg[1], t), lerp(seg[1], seg[2], t), lerp(seg[2], seg[3], t));
    let (ab, bc) = (lerp(a, b, t), lerp(b, c, t));
    let m = lerp(ab, bc, t);
    let n = path.knots.len();
    if n == 0 {
        return path.clone();
    }
    let next = (i + 1) % n;
    let mut knots = Vec::with_capacity(n + 1);
    knots.push(Knot { anchor: m, in_ctrl: if path.closed { ab } else { m }, out_ctrl: bc, smooth: path.closed });
    let count = if path.closed { n } else { n - next };
    for r in 0..count {
        let j = (next + r) % n;
        let Some(mut k) = path.knots.get(j).copied() else { continue };
        if j == next {
            k.in_ctrl = c;
        }
        if path.closed && j == i {
            k.out_ctrl = a;
        }
        knots.push(k);
    }
    Subpath { closed: path.closed, knots, op: path.op }
}

/// The path a frame is written with for `TextShape::Path { path, start, flip }`: flipped type is
/// the path run backwards and a moved start the path from there on (exactly how Photal lays
/// type on a path out), so Photoshop, which starts at the path's beginning, sets the same type.
pub(crate) fn frame_path(path: &Subpath, start: f32, flip: bool) -> Subpath {
    let path = if flip { reversed(path) } else { path.clone() };
    starting_at(&path, f64::from(start))
}

/// Arc lengths of `path` at every `1 / STEPS` of each segment, from its first knot.
fn lengths(path: &Subpath) -> Vec<f64> {
    let mut out = vec![0.0];
    let mut acc = 0.0;
    for seg in path.segments() {
        for k in 1..=STEPS {
            let (a, b) = (cubic(&seg, (k - 1) as f64 / STEPS as f64), cubic(&seg, k as f64 / STEPS as f64));
            acc += (b.x - a.x).hypot(b.y - a.y);
            out.push(acc);
        }
    }
    out
}

/// Arc length at `u` segments along the path measured by `lens` ([`lengths`]).
fn length_at(lens: &[f64], u: f64) -> f64 {
    let x = (u * STEPS as f64).clamp(0.0, lens.len().saturating_sub(1) as f64);
    let i = x as usize;
    let a = lens.get(i).copied().unwrap_or(0.0);
    a + (lens.get(i + 1).copied().unwrap_or(a) - a) * (x - i as f64)
}

/// The reverse of [`length_at`].
fn segments_at(lens: &[f64], s: f64) -> f64 {
    let i = lens.partition_point(|&l| l < s).min(lens.len().saturating_sub(1));
    let Some(j) = i.checked_sub(1) else { return 0.0 };
    let (a, b) = (lens.get(j).copied().unwrap_or(0.0), lens.get(i).copied().unwrap_or(0.0));
    (j as f64 + if b > a { ((s - a) / (b - a)).clamp(0.0, 1.0) } else { 0.0 }) / STEPS as f64
}

/// The part of a frame's path its type is set on, in segments from the knot [`read`] starts it at. Photoshop stores it as
/// `/2 /6`, counted from the first listed segment: `[-1 3]` round a circle of four (the type starts on the closing
/// segment), `[0 1.999]` along two open ones, and `[-1 -1]` in files that say nothing. `None` for the whole path.
fn range(frame: &E, path: &Subpath) -> Option<(f64, f64)> {
    let v = frame.path(&["2", "6"]).and_then(numbers)?;
    let [a, b] = v[..] else { return None };
    let n = path.segments().len() as f64;
    let from = if path.closed { 1.0 } else { 0.0 };
    let (a, b) = (a + from, b + from);
    (b > a && a >= -0.01 && b <= n + 0.01 && !(a <= 0.01 && b >= n - 0.01)).then_some((a, b))
}

/// IbnKabed build (TYPE-218-1): where the origin of type aligned `align` goes on `path` (px from its first knot) for the
/// frame's range: left-aligned type starts at the range's start, right-aligned type ends at its end, centred type is
/// centred in it (right-to-left captures start at the end of the wave).
pub(crate) fn origin(frame: &E, path: &Subpath, align: TextAlign) -> f64 {
    let lens = lengths(path);
    let total = lens.last().copied().unwrap_or(0.0);
    let (a, b) = range(frame, path).map_or((0.0, total), |(a, b)| (length_at(&lens, a), length_at(&lens, b)));
    match align {
        TextAlign::Right | TextAlign::JustifyRight if path.closed && b >= total - SAME => 0.0,
        TextAlign::Right | TextAlign::JustifyRight => b,
        TextAlign::Center | TextAlign::JustifyCenter => (a + b) / 2.0,
        _ => a,
    }
}

/// The path type effect and alignment of a path frame (`/2 /11 /1` and `/2`): 1 Skew, 3 Stair Step, 4 Gravity and
/// alignment 0 ascender, 1 descender measured on Photoshop 28 (absent: Rainbow, baseline); 2 is 3D Ribbon and Center by
/// their place in Photoshop's lists.
pub(crate) fn path_type(frame: &E) -> PathType {
    let key = |k: &str| frame.path(&["2", "11", k]).and_then(E::as_i64);
    PathType {
        effect: match key("1") {
            Some(1) => PathEffect::Skew,
            Some(2) => PathEffect::Ribbon,
            Some(3) => PathEffect::StairStep,
            Some(4) => PathEffect::Gravity,
            _ => PathEffect::Rainbow,
        },
        align: match key("2") {
            Some(0) => PathAlign::Ascender,
            Some(1) => PathAlign::Descender,
            Some(2) => PathAlign::Center,
            _ => PathAlign::Baseline,
        },
    }
}

/// Writes `t` into the frame data `data` (`/2`), leaving keys that already say it as they are.
fn set_path_type(data: &mut E, t: PathType) {
    let effect = match t.effect {
        PathEffect::Rainbow => 0,
        PathEffect::Skew => 1,
        PathEffect::Ribbon => 2,
        PathEffect::StairStep => 3,
        PathEffect::Gravity => 4,
    };
    let align = match t.align {
        PathAlign::Ascender => Some(0),
        PathAlign::Descender => Some(1),
        PathAlign::Center => Some(2),
        PathAlign::Baseline => None,
    };
    let mut items: Vec<(String, E)> = match data.get("11") {
        Some(E::Dict(items)) => items.clone(),
        _ => Vec::new(),
    };
    let had = items.len();
    // The keys of a point or box frame's options say nothing about a path.
    items.retain(|(k, _)| !matches!(k.as_str(), "1" | "2"));
    if had == 0 && effect == 0 && align.is_none() {
        return;
    }
    let mut head = Vec::new();
    if effect != 0 {
        head.push(("1".to_string(), E::Int(effect)));
    }
    if let Some(a) = align {
        head.push(("2".to_string(), E::Int(a)));
    }
    if !items.iter().any(|(k, _)| k == "22") {
        items.push(("22".into(), real(0.025)));
    }
    head.extend(items);
    data.set("11", E::Dict(head));
}

/// The path a frame is written with and the range of it (as `/2 /6` counts, `None` for all of it) that puts type aligned
/// `align` where Photal lays it out. Type that starts at its origin has a moved start written into the path
/// ([`frame_path`]); centred and right-aligned type keeps the path and gets the range its origin is the middle or end of.
fn placed(path: &Subpath, start: f32, flip: bool, align: TextAlign) -> (Subpath, Option<[f64; 2]>) {
    let right = matches!(align, TextAlign::Right | TextAlign::JustifyRight);
    if !right && !matches!(align, TextAlign::Center | TextAlign::JustifyCenter) {
        return (frame_path(path, start, flip), None);
    }
    let base = if flip { reversed(path) } else { path.clone() };
    let lens = lengths(&base);
    let total = lens.last().copied().unwrap_or(0.0);
    let s = f64::from(start);
    if !s.is_finite() || total <= SAME {
        return (base, None);
    }
    if base.closed {
        // Once round, ending or centred at the origin.
        return (starting_at(&base, if right { s } else { s - total / 2.0 }), None);
    }
    let s = s.clamp(0.0, total);
    let (a, b) = if right { (0.0, s) } else { (s - s.min(total - s), s + s.min(total - s)) };
    if b - a <= SAME || (a <= SAME && b >= total - SAME) {
        return (base, None);
    }
    (base, Some([segments_at(&lens, a), segments_at(&lens, b)]))
}

fn real(v: f64) -> E {
    E::Real(v)
}

/// The segment list (`/1 /0`) Photoshop reads `path` from: on a closed path the type starts at
/// the last anchor, so the first knot goes last.
fn segment_list(path: &Subpath) -> Option<Vec<E>> {
    let mut knots = path.knots.clone();
    if path.closed && !knots.is_empty() {
        knots.rotate_left(1);
    }
    let segs = Subpath { closed: path.closed, knots, op: path.op }.segments();
    let out: Vec<E> = segs.iter().flatten().flat_map(|p| [real(p.x), real(p.y)]).collect();
    (!out.is_empty() && segs.iter().flatten().all(|p| p.x.is_finite() && p.y.is_finite())).then_some(out)
}

/// Whether two type paths are the same within [`SAME`] (the smooth flags aside).
fn same_path(a: &Subpath, b: &Subpath) -> bool {
    a.closed == b.closed
        && a.knots.len() == b.knots.len()
        && a.knots.iter().zip(&b.knots).all(|(p, q)| same(p.anchor, q.anchor) && same(p.in_ctrl, q.in_ctrl) && same(p.out_ctrl, q.out_ctrl))
}

/// The point-text frame Photoshop writes (`<< /0 << /2 << /6 [ -1.0 -1.0 ] /11 << /4 -1 /7 false
/// >> >> >> >>`; also what [`crate::psd`] pads the frame list with).
pub(crate) fn point_frame() -> E {
    let kind = E::Dict(vec![("4".into(), E::Int(-1)), ("7".into(), E::Bool(false))]);
    let data = E::Dict(vec![("6".into(), E::Array(vec![real(-1.0), real(-1.0)])), ("11".into(), kind)]);
    E::Dict(vec![("0".into(), E::Dict(vec![("2".into(), data)]))])
}

/// A text box's frame as Photoshop writes it (`text/paragraph-box-left.psd`): the rectangle as
/// four straight segments from its top left, clockwise.
fn box_frame(x: f64, y: f64, w: f64, h: f64) -> E {
    let c = [(x, y), (x + w, y), (x + w, y + h), (x, y + h), (x, y)];
    let pts: Vec<E> =
        c.windows(2).flat_map(|p| p.iter().flat_map(|&(a, b)| [(a, b), (a, b)]).collect::<Vec<_>>()).flat_map(|(a, b)| [real(a), real(b)]).collect();
    let kind = E::Dict(vec![("4".into(), E::Int(-2)), ("18".into(), real(-2.0)), ("22".into(), real(0.025))]);
    let data = E::Dict(vec![("0".into(), E::Int(BOX_FRAME)), ("6".into(), E::Array(vec![real(-2.0), real(-2.0)])), ("11".into(), kind)]);
    E::Dict(vec![("0".into(), E::Dict(vec![("1".into(), E::Dict(vec![("0".into(), E::Array(pts))])), ("2".into(), data)]))])
}

/// IbnKabed build (TYPE-218-10): an area type frame as Photoshop 28 writes it (`area-circle-english.psd`): a text box
/// frame whose outline is the closed path, in text space. `None` when the path has no closed subpath to write.
fn area_frame(path: &Path) -> Option<E> {
    let list: Vec<E> = path.subpaths.iter().filter(|s| s.closed).flat_map(Subpath::segments).flatten().flat_map(|p| [real(p.x), real(p.y)]).collect();
    // One upright rectangle is an ordinary text box, and reads back as one.
    if list.is_empty() || crate::area::path_bounds(path).is_none() || matches!(path.subpaths.as_slice(), [one] if upright_rectangle(one)) {
        return None;
    }
    let kind = E::Dict(vec![("4".into(), E::Int(-3)), ("18".into(), real(-3.0)), ("22".into(), real(0.025))]);
    let data = E::Dict(vec![
        ("0".into(), E::Int(BOX_FRAME)),
        ("2".into(), E::Array([1.0, 0.0, 0.0, 1.0, 0.0, 0.0].map(real).to_vec())),
        ("6".into(), E::Array(vec![real(-3.0), real(-3.0)])),
        ("11".into(), kind),
    ]);
    Some(E::Dict(vec![("0".into(), E::Dict(vec![("1".into(), E::Dict(vec![("0".into(), E::Array(list))])), ("2".into(), data)]))]))
}

/// Whether two area paths are the same within [`SAME`].
fn same_area(a: &Path, b: &Path) -> bool {
    a.subpaths.len() == b.subpaths.len() && a.subpaths.iter().zip(&b.subpaths).all(|(a, b)| same_path(a, b))
}

/// How many segments a path frame lists.
fn old_segments(frame: &E) -> Option<usize> {
    segments_of(frame).ok().map(|s| s.len())
}

/// Brings the frame list entry `entry` (`<< /0 frame >>`) of a type layer up to date with its
/// `shape`: type on a path gets a path frame for its path (left byte for byte when it already
/// holds that path, e.g. Photoshop's own after an unedited save), and a layer no longer on a path
/// loses its path frame (else it would reopen on the path).
pub(crate) fn update_layer_frame(entry: &mut E, layer: &TextLayer) {
    let align = layer.paragraph_runs().first().map(|p| p.style.align).unwrap_or_default();
    update_frame_as(entry, &layer.shape, align, layer.path_type);
}

/// [`update_layer_frame`] for plain left-aligned type.
#[cfg(test)]
fn update_frame(entry: &mut E, shape: &TextShape) {
    update_frame_as(entry, shape, TextAlign::Left, PathType::default());
}

fn update_frame_as(entry: &mut E, shape: &TextShape, align: TextAlign, options: PathType) {
    let frame = entry.get("0");
    let kind = frame.map_or(0, frame_kind);
    match shape {
        TextShape::Path { path, start, flip } => {
            let old = frame.filter(|_| kind == PATH_FRAME);
            // As the file has it: the same path, start and options.
            if !flip
                && old.is_some_and(|f| {
                    path_type(f) == options && read(f).is_ok_and(|p| same_path(&p, path) && (origin(f, &p, align) - f64::from(*start)).abs() <= 0.01)
                })
            {
                return;
            }
            let (path, part) = placed(path, *start, *flip, align);
            let Some(list) = segment_list(&path) else { return };
            // Keep the other keys of a path frame; anything else becomes one.
            let mut data = match frame.and_then(|f| f.get("2")) {
                Some(d @ E::Dict(_)) if kind == PATH_FRAME => d.clone(),
                _ => E::Dict(vec![("6".into(), E::Array(vec![real(-1.0), real(-1.0)]))]),
            };
            data.set("0", E::Int(PATH_FRAME));
            // The part of the path the type is set on; one that covers it all stays as the file has it.
            let n = path.segments().len() as f64;
            let whole = if path.closed { [-1.0, n - 1.0] } else { [0.0, n] };
            if part.is_some() || !old.is_some_and(|f| range(f, &path).is_none() && old_segments(f) == Some(path.segments().len())) {
                data.set("6", E::Array(part.unwrap_or(whole).map(real).to_vec()));
            }
            set_path_type(&mut data, options);
            // The path is written in text space.
            data.set("2", E::Array([1.0, 0.0, 0.0, 1.0, 0.0, 0.0].map(real).to_vec()));
            let mut frame = match frame {
                Some(f @ E::Dict(_)) if kind == PATH_FRAME => f.clone(),
                _ => E::dict(),
            };
            frame.set("1", E::Dict(vec![("0".into(), E::Array(list))]));
            frame.set("2", data);
            *entry = E::Dict(vec![("0".into(), frame)]);
        }
        TextShape::Area { path } => {
            if frame.and_then(read_area).is_some_and(|p| same_area(&p, path)) {
                return;
            }
            *entry = match (area_frame(path), crate::area::path_bounds(path)) {
                (Some(frame), _) => frame,
                (None, Some((x0, y0, x1, y1))) => box_frame(x0, y0, x1 - x0, y1 - y0),
                (None, None) => point_frame(),
            }
        }
        // Area type taken off its path loses the outline too.
        TextShape::Box { x, y, width, height } if frame.is_some_and(|f| read_area(f).is_some()) => {
            *entry = box_frame(f64::from(*x), f64::from(*y), f64::from(*width), f64::from(*height));
        }
        TextShape::Point if frame.is_some_and(|f| read_area(f).is_some()) => *entry = point_frame(),
        // Leave unreadable path frames unchanged. They were not imported as detached paths.
        _ if kind != PATH_FRAME || frame.is_none_or(|f| read(f).is_err()) => {}
        TextShape::Box { x, y, width, height } => *entry = box_frame(f64::from(*x), f64::from(*y), f64::from(*width), f64::from(*height)),
        TextShape::Point => *entry = point_frame(),
    }
}

#[cfg(test)]
mod tests;
