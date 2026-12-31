//! IbnKabed build: whole-stroke cloning in Vanishing Point. The Marquee tool's patches (a rectangle
//! of the plane, feathered) and the Heal modes, which need the finished stroke: the copied pixels
//! are matched to what surrounds it, like the Healing Brush ([`crate::poisson`]).

use photal_color::ColorMode;
use photal_geom::Rect;
use photal_raster::Surface;
use serde::{Deserialize, Serialize};

use super::{CloneFrame, Scene, Window, metric, sample};
use crate::poisson::solve_membrane;

/// How copied pixels blend with the pixels around them (the Stamp's and the Marquee's Heal).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Heal {
    /// Copied as they are.
    #[default]
    Off,
    /// They keep their colour and take the lighting around them.
    Luminance,
    /// They keep their texture and take the colour and the lighting around them.
    On,
}

/// What a clone paints on the plane.
#[derive(Clone, Copy, Debug)]
pub enum Shape<'a> {
    /// Brush dabs at image points: diameter in px at the first one, hardness 0..=1.
    Dabs { points: &'a [[f64; 2]], size: f64, hardness: f64 },
    /// The rectangle `[u0, v0, u1, v1]` of the anchor's plane, feathered by `feather` px (as they
    /// measure at the anchor), half of it each side of the edge.
    Rect { uv: [f64; 4], feather: f64 },
}

/// One clone: `source` is copied to `anchor` (image px, both on a plane), and everything else in
/// the shape from the same plane-metric offset.
#[derive(Clone, Copy, Debug)]
pub struct PatchClone<'a> {
    pub source: [f64; 2],
    pub anchor: [f64; 2],
    pub shape: Shape<'a>,
    pub opacity: f64,
    pub heal: Heal,
}

/// Most px one clone covers.
const MAX_AREA: u64 = 268_435_456;

fn smooth(t: f64) -> f64 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

impl CloneFrame {
    /// Bounding box in the image of a circle of the brush's radius around metric point `c`.
    fn dab_box(&self, c: [f64; 2]) -> Rect {
        let pts = (0..16).map(|k| {
            let a = f64::from(k) / 16.0 * std::f64::consts::TAU;
            self.hd.apply((c[0] + self.r_m * a.cos()) / self.ld.0, (c[1] + self.r_m * a.sin()) / self.ld.1)
        });
        bounds(pts)
    }
}

fn bounds(pts: impl Iterator<Item = (f64, f64)>) -> Rect {
    let mut b = [f64::MAX, f64::MAX, f64::MIN, f64::MIN];
    for (x, y) in pts {
        if !x.is_finite() || !y.is_finite() {
            return Rect::EMPTY;
        }
        b = [b[0].min(x), b[1].min(y), b[2].max(x), b[3].max(y)];
    }
    // `as` saturates, so a far-off point can't wrap around.
    Rect::new(b[0].floor() as i32, b[1].floor() as i32, (b[2].ceil() as i32).saturating_add(1), (b[3].ceil() as i32).saturating_add(1))
}

/// Plane-metric position of pixel `i` of `area`.
fn metric_at(f: &CloneFrame, area: &Rect, i: usize) -> [f64; 2] {
    let w = area.width() as usize;
    metric(&f.hd_inv, f.ld, [f64::from(area.x0) + (i % w) as f64 + 0.5, f64::from(area.y0) + (i / w) as f64 + 0.5])
}

fn fits(r: &Rect) -> bool {
    !r.is_empty() && u64::from(r.width()) * u64::from(r.height()) <= MAX_AREA
}

/// Coverage (0..=1) of the brush dabs over their box inside `clip`, and how many reached it.
fn dab_coverage(f: &CloneFrame, points: &[[f64; 2]], hardness: f64, clip: Rect) -> Option<(Rect, Vec<f32>, usize)> {
    let dabs: Vec<([f64; 2], Rect)> = points
        .iter()
        .map(|p| metric(&f.hd_inv, f.ld, *p))
        .map(|m| (m, f.dab_box(m)))
        // The same limit as the live stamp's dabs.
        .filter(|(_, r)| !r.is_empty() && r.width() <= 4096 && r.height() <= 4096)
        .map(|(m, r)| (m, r.intersect(&clip)))
        .filter(|(_, r)| !r.is_empty())
        .collect();
    let area = dabs.iter().map(|d| d.1).reduce(|a, b| a.union(&b)).filter(fits)?;
    let hard = hardness.clamp(0.0, 0.99);
    let w = area.width() as usize;
    let mut left = vec![1.0f32; w * area.height() as usize];
    for (c, r) in &dabs {
        let rw = r.width() as usize;
        for i in 0..rw * r.height() as usize {
            let m = metric_at(f, r, i);
            let d = (m[0] - c[0]).hypot(m[1] - c[1]) / f.r_m;
            if d.is_nan() || d >= 1.0 {
                continue;
            }
            let k = smooth(1.0 - (d - hard).max(0.0) / (1.0 - hard)) as f32;
            let (x, y) = ((r.x0 - area.x0) as usize + i % rw, (r.y0 - area.y0) as usize + i / rw);
            left[y * w + x] *= 1.0 - k;
        }
    }
    Some((area, left.into_iter().map(|l| 1.0 - l).collect(), dabs.len()))
}

/// Coverage of a marquee rectangle, inside its plane, over its box inside `clip`.
fn rect_coverage(f: &CloneFrame, [u0, v0, u1, v1]: [f64; 4], feather: f64, clip: Rect) -> Option<(Rect, Vec<f32>, usize)> {
    // The frame was made for a brush `feather` across: its radius is half the feather.
    let soft = if feather > 0.0 { f.r_m } else { 0.0 };
    let (eu, ev) = (soft / f.ld.0, soft / f.ld.1);
    let inside = |v: f64| v.clamp(0.0, 1.0);
    let (a, b, c, d) = (inside(u0 - eu), inside(v0 - ev), inside(u1 + eu), inside(v1 + ev));
    if c <= a || d <= b || u1 <= u0 || v1 <= v0 {
        return None;
    }
    let area = bounds([(a, b), (c, b), (c, d), (a, d)].into_iter().map(|(u, v)| f.hd.apply(u, v))).intersect(&clip);
    if !fits(&area) {
        return None;
    }
    // Distance into the rectangle, in plane-metric units.
    let edge = |t: f64, lo: f64, hi: f64, l: f64| (t - lo).min(hi - t) * l;
    let cover = (0..area.width() as usize * area.height() as usize)
        .map(|i| {
            let [x, y] = metric_at(f, &area, i);
            let (u, v) = (x / f.ld.0, y / f.ld.1);
            if !(0.0..=1.0).contains(&u) || !(0.0..=1.0).contains(&v) {
                return 0.0;
            }
            let (du, dv) = (edge(u, u0, u1, f.ld.0), edge(v, v0, v1, f.ld.1));
            if soft > 0.0 {
                (smooth((du / soft + 1.0) / 2.0) * smooth((dv / soft + 1.0) / 2.0)) as f32
            } else if du >= 0.0 && dv >= 0.0 {
                1.0
            } else {
                0.0
            }
        })
        .collect();
    Some((area, cover, 1))
}

/// The colour channels that carry a format's lighting, with their weights.
fn lighting(mode: ColorMode, colours: usize) -> Vec<f32> {
    match mode {
        ColorMode::Rgb if colours == 3 => vec![0.3, 0.59, 0.11],
        ColorMode::Lab if colours == 3 => vec![1.0, 0.0, 0.0],
        _ => vec![1.0 / colours.max(1) as f32; colours],
    }
}

/// Changes the copied pixels `src` so they join `dst` where the shape ends: a smooth correction
/// that equals the difference between the two all along its edge.
fn match_surroundings(size: (usize, usize), mode: ColorMode, alpha: bool, src: &mut [f32], dst: &[f32], cover: &[f32], heal: Heal) {
    let (w, h) = size;
    let n = src.len() / (w * h).max(1);
    let colours = n - usize::from(alpha);
    // Transparent pixels have no colour to match.
    let clear = |px: &[f32]| alpha && px[n - 1] <= 0.0;
    let unknown: Vec<bool> = cover.iter().zip(src.chunks_exact(n).zip(dst.chunks_exact(n))).map(|(k, (s, d))| *k > 0.0 || clear(s) || clear(d)).collect();
    if unknown.iter().all(|u| *u) {
        // The shape covers everything there is: nothing around it to match.
        return;
    }
    let solve = |src: &[f32], value: &dyn Fn(&[f32]) -> f32| {
        let pairs = src.chunks_exact(n).zip(dst.chunks_exact(n));
        let mut v: Vec<f32> = pairs.zip(&unknown).map(|((s, d), u)| if *u { 0.0 } else { value(d) - value(s) }).collect();
        solve_membrane(w, h, &unknown, &mut v);
        v
    };
    let corrections: Vec<(Vec<f32>, Vec<usize>)> = if heal == Heal::Luminance {
        let weights = lighting(mode, colours);
        let lit = weights.iter().enumerate().filter(|(_, w)| **w > 0.0).map(|(c, _)| c).collect();
        vec![(solve(src, &|px| px.iter().zip(&weights).map(|(v, w)| v * w).sum()), lit)]
    } else {
        (0..colours).map(|c| (solve(src, &|px| px[c]), vec![c])).collect()
    };
    for (add, channels) in &corrections {
        for (px, a) in src.chunks_exact_mut(n).zip(add) {
            for c in channels {
                px[*c] += a;
            }
        }
    }
}

/// Paints clone `c` on `surf` inside `clip`, copying from the pixels `surf` holds at this call.
/// Returns the dabs painted (a patch is one) and the area they changed.
pub fn clone_shape(scene: &Scene, surf: &mut Surface, c: &PatchClone<'_>, clip: Rect) -> (usize, Rect) {
    let nothing = (0, Rect::EMPTY);
    let size = match c.shape {
        Shape::Dabs { size, .. } => size,
        Shape::Rect { feather, .. } => feather,
    };
    let Some(f) = CloneFrame::new(scene, c.source, c.anchor, size) else { return nothing };
    let covered = match c.shape {
        Shape::Dabs { points, hardness, .. } => dab_coverage(&f, points, hardness, clip),
        Shape::Rect { uv, feather } => rect_coverage(&f, uv, feather, clip),
    };
    let Some((area, cover, dabs)) = covered else { return nothing };
    // One pixel more on every side: what the healed pixels have to join.
    let ring = if c.heal == Heal::Off { area } else { area.inflate(1).intersect(&clip) };
    let fmt = surf.format();
    let n = fmt.channels();
    let w = ring.width() as usize;
    let mut out = surf.read_region(ring);
    let mut src = vec![0.0f32; out.len()];
    let mut full = vec![0.0f32; w * ring.height() as usize];
    for (row, line) in cover.chunks_exact(area.width() as usize).enumerate() {
        let at = ((area.y0 - ring.y0) as usize + row) * w + (area.x0 - ring.x0) as usize;
        full[at..at + line.len()].copy_from_slice(line);
    }
    let win = Window { area: Rect::EMPTY, data: Vec::new() };
    let mut corners = vec![0.0f32; 4 * n];
    for (i, px) in src.chunks_exact_mut(n).enumerate() {
        if c.heal == Heal::Off && full[i] <= 0.0 {
            continue;
        }
        let p = f.source_of([f64::from(ring.x0) + (i % w) as f64 + 0.5, f64::from(ring.y0) + (i / w) as f64 + 0.5]);
        sample(surf, &win, p[0] - 0.5, p[1] - 0.5, &mut corners, px);
    }
    if c.heal != Heal::Off {
        match_surroundings((w, ring.height() as usize), fmt.mode, fmt.alpha, &mut src, &out, &full, c.heal);
    }
    let opacity = c.opacity.clamp(0.0, 1.0) as f32;
    for ((px, s), k) in out.chunks_exact_mut(n).zip(src.chunks_exact(n)).zip(&full) {
        for (v, s) in px.iter_mut().zip(s) {
            *v += (s - *v) * k * opacity;
        }
    }
    surf.write_region(ring, &out);
    (dabs, area)
}

#[cfg(test)]
mod tests {
    use photal_color::PixelFormat;

    use super::*;
    use crate::vanishing::VpPlane;

    fn canvas() -> Rect {
        Rect::new(0, 0, 200, 100)
    }

    /// A flat plane over the canvas: dark reddish left half with a fine vertical texture of ±0.1,
    /// light bluish right half.
    fn scene() -> (Scene, Surface) {
        let plane = VpPlane { corners: [[0.0, 0.0], [200.0, 0.0], [200.0, 100.0], [0.0, 100.0]] };
        let mut s = Surface::new(PixelFormat::RGBA32F);
        s.fill_rect(Rect::new(100, 0, 200, 100), &[0.5, 0.6, 0.8, 1.0]);
        for x in 0..100 {
            let t = if x % 4 < 2 { 0.1 } else { -0.1 };
            s.fill_rect(Rect::new(x, 0, x + 1, 100), &[0.4 + t, 0.2 + t, 0.2 + t, 1.0]);
        }
        (Scene::new(plane, [100.0, 50.0], None, 400.0), s)
    }

    /// The 40 px square around (50, 50) copied to (150, 50).
    fn patch(heal: Heal, feather: f64) -> PatchClone<'static> {
        PatchClone { source: [50.0, 50.0], anchor: [150.0, 50.0], shape: Shape::Rect { uv: [0.65, 0.3, 0.85, 0.7], feather }, opacity: 1.0, heal }
    }

    fn mean(s: &Surface, r: Rect) -> [f32; 3] {
        let px = s.read_region(r);
        let n = px.len() as f32 / 4.0;
        [0, 1, 2].map(|c| px.iter().skip(c).step_by(4).sum::<f32>() / n)
    }

    #[test]
    fn a_patch_copies_the_rectangle_and_nothing_else() {
        let (sc, mut s) = scene();
        let before = s.clone();
        assert_eq!(clone_shape(&sc, &mut s, &patch(Heal::Off, 0.0), canvas()).0, 1);
        for x in 132..168 {
            for (a, b) in s.rgba(x, 50).iter().zip(before.rgba(x - 100, 50)) {
                assert!((a - b).abs() < 1e-4, "x {x}");
            }
        }
        assert_eq!(s.rgba(125, 50), before.rgba(125, 50));
        assert_eq!(s.rgba(150, 25), before.rgba(150, 25));
        // Feathered, the edge itself is half way.
        let (_, mut soft) = scene();
        clone_shape(&sc, &mut soft, &patch(Heal::Off, 16.0), canvas());
        let blue = mean(&soft, Rect::new(128, 45, 132, 55))[2];
        assert!((blue - 0.5).abs() < 0.05, "between 0.8 and 0.2: {blue}");
    }

    #[test]
    fn heal_on_takes_the_colour_around_and_luminance_keeps_its_own() {
        let inner = Rect::new(140, 40, 160, 60);
        let (sc, clean) = scene();
        let run = |heal| {
            let mut s = clean.clone();
            clone_shape(&sc, &mut s, &patch(heal, 0.0), canvas());
            s
        };
        let on = run(Heal::On);
        let m = mean(&on, inner);
        for (a, b) in m.iter().zip([0.5, 0.6, 0.8]) {
            assert!((a - b).abs() < 0.12, "the surrounding colour: {m:?}");
        }
        let (hi, lo) = (on.rgba(149, 50)[1], on.rgba(150, 50)[1]);
        assert!(((hi - lo).abs() - 0.2).abs() < 0.03, "the copied texture stays: {hi} {lo}");
        let lum = mean(&run(Heal::Luminance), inner);
        let light = |c: [f32; 3]| 0.3 * c[0] + 0.59 * c[1] + 0.11 * c[2];
        assert!((light(lum) - light([0.5, 0.6, 0.8])).abs() < 0.12, "the surrounding light: {lum:?}");
        assert!((lum[0] - lum[1] - 0.2).abs() < 0.02 && (lum[1] - lum[2]).abs() < 0.02, "its own reddish colour: {lum:?}");
    }

    #[test]
    fn whole_stroke_dabs_match_the_live_stamp() {
        let (sc, mut a) = scene();
        let mut b = a.clone();
        let points = [[150.0, 50.0], [153.0, 50.0], [156.0, 51.0]];
        let shape = Shape::Dabs { points: &points, size: 20.0, hardness: 0.5 };
        clone_shape(&sc, &mut a, &PatchClone { source: [50.0, 50.0], anchor: points[0], shape, opacity: 1.0, heal: Heal::Off }, canvas());
        crate::vanishing::clone_dabs(&sc, &mut b, [50.0, 50.0], points[0], &points, 20.0, 0.5, 1.0, Some(canvas()));
        let (a, b) = (a.read_region(canvas()), b.read_region(canvas()));
        assert!(a.iter().zip(&b).all(|(a, b)| (a - b).abs() < 1e-4));
    }

    #[test]
    fn hostile_shapes_paint_nothing() {
        let (sc, mut s) = scene();
        let before = s.read_region(canvas());
        for uv in [[2.0, 2.0, 3.0, 3.0], [0.5, 0.5, 0.5, 0.5], [0.8, 0.2, 0.3, 0.9]] {
            let c = PatchClone { shape: Shape::Rect { uv, feather: 0.0 }, ..patch(Heal::On, 0.0) };
            assert_eq!(clone_shape(&sc, &mut s, &c, canvas()).0, 0, "{uv:?}");
        }
        assert_eq!(s.read_region(canvas()), before);
    }
}
