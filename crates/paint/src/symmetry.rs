//! Painting symmetry: straight axes, and the shaped modes (wavy, circle, spiral, parallel lines,
//! radial, mandala; IbnKabed build, 2026-12-23). Geometry is independent of pixels and the UI.

use crate::StrokePoint;
use serde::{Deserialize, Serialize};
use std::f64::consts::TAU;

pub const MAX_COORDINATE: f64 = 1_000_000.0;
/// Segments a new Radial or Mandala symmetry has.
pub const DEFAULT_COUNT: u8 = 5;
/// Most turns of the spiral, and most waves of the wavy line, a guide draws.
const MAX_REPEATS: f64 = 64.0;
/// Guide samples along one turn or one wave.
const GUIDE_STEPS: u32 = 48;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SymmetryMode {
    Vertical,
    Horizontal,
    Dual,
    Diagonal,
    Wavy,
    Circle,
    Spiral,
    ParallelLines,
    Radial,
    Mandala,
}

impl SymmetryMode {
    /// Every mode, in the order of the symmetry menu.
    pub const ALL: [Self; 10] = [
        Self::Vertical,
        Self::Horizontal,
        Self::Dual,
        Self::Diagonal,
        Self::Wavy,
        Self::Circle,
        Self::Spiral,
        Self::ParallelLines,
        Self::Radial,
        Self::Mandala,
    ];
    pub fn id(self) -> &'static str {
        match self {
            Self::Vertical => "vertical",
            Self::Horizontal => "horizontal",
            Self::Dual => "dual",
            Self::Diagonal => "diagonal",
            Self::Wavy => "wavy",
            Self::Circle => "circle",
            Self::Spiral => "spiral",
            Self::ParallelLines => "parallelLines",
            Self::Radial => "radial",
            Self::Mandala => "mandala",
        }
    }
    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|m| m.id() == id)
    }
    /// The segment counts the mode takes, `None` for the modes without segments.
    pub fn counts(self) -> Option<std::ops::RangeInclusive<u8>> {
        match self {
            Self::Radial => Some(2..=12),
            Self::Mandala => Some(3..=10),
            _ => None,
        }
    }
    /// Whether the mode's shape has a size of its own ([`PresetSymmetry::size`]).
    pub fn sized(self) -> bool {
        matches!(self, Self::Wavy | Self::Circle | Self::Spiral | Self::ParallelLines)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct PresetSymmetry {
    pub mode: SymmetryMode,
    pub center: [f64; 2],
    /// Clockwise degrees relative to the mode's initial direction (document Y points down).
    pub rotation: f64,
    /// Document pixels: the circle's radius, half the gap between the parallel lines, and the
    /// scale of the wave and the spiral. The other modes ignore it.
    pub size: f64,
    /// Segments of the radial modes.
    pub count: u8,
    /// Turned over by a canvas flip, which the wave and the spiral show.
    pub mirrored: bool,
}

impl PresetSymmetry {
    pub fn new(mode: SymmetryMode, center: [f64; 2], rotation: f64) -> Option<Self> {
        if !rotation.is_finite() || !center.iter().all(|x| x.is_finite() && x.abs() <= MAX_COORDINATE) {
            return None;
        }
        Some(Self { mode, center, rotation: rotation.rem_euclid(360.0), size: 100.0, count: DEFAULT_COUNT, mirrored: false })
    }
    /// The same symmetry at another size; `None` unless it is 1 to [`MAX_COORDINATE`] pixels.
    pub fn with_size(self, size: f64) -> Option<Self> {
        (1.0..=MAX_COORDINATE).contains(&size).then_some(Self { size, ..self })
    }
    /// The same symmetry with `count` segments; `None` when the mode doesn't take that many.
    pub fn with_count(self, count: u8) -> Option<Self> {
        self.mode.counts()?.contains(&count).then_some(Self { count, ..self })
    }
    pub fn directions(self) -> Vec<[f64; 2]> {
        let initial: f64 = match self.mode {
            SymmetryMode::Horizontal => 0.0,
            SymmetryMode::Diagonal => 45.0,
            // The first ray points up.
            SymmetryMode::Radial | SymmetryMode::Mandala => -90.0,
            _ => 90.0,
        };
        let a = (initial + self.rotation).to_radians();
        let first = [a.cos(), a.sin()];
        if self.mode == SymmetryMode::Dual { vec![first, [-first[1], first[0]]] } else { vec![first] }
    }
    pub fn mirror_count(self) -> usize {
        let n = usize::from(self.count);
        match self.mode {
            SymmetryMode::Dual => 3,
            SymmetryMode::ParallelLines => 2,
            SymmetryMode::Radial => n.saturating_sub(1),
            SymmetryMode::Mandala => (2 * n).saturating_sub(1),
            _ => 1,
        }
    }

    /// The frame of the shape: along its first direction, and across it.
    fn frame(self) -> ([f64; 2], [f64; 2]) {
        let d = self.directions().first().copied().unwrap_or([1.0, 0.0]);
        let s = if self.mirrored { -1.0 } else { 1.0 };
        (d, [-d[1] * s, d[0] * s])
    }
    /// How far the wavy line is from its axis at `along`.
    fn wave(self, along: f64) -> f64 {
        0.4 * self.size * (TAU * along / (4.0 * self.size)).sin()
    }
    /// The distance between two arms of the spiral.
    fn pitch(self) -> f64 {
        0.8 * self.size
    }

    /// Copy `k` (below [`Self::mirror_count`]) of a point given along and across the frame.
    fn image(self, k: usize, [u, v]: [f64; 2]) -> [f64; 2] {
        // The point moved along its ray from the centre so that `r` reflects across `edge`.
        let across_radius = |edge: f64| {
            let r = u.hypot(v);
            if r <= f64::EPSILON { [2.0 * edge, 0.0] } else { [u * (2.0 * edge - r) / r, v * (2.0 * edge - r) / r] }
        };
        let turned = |[u, v]: [f64; 2], step: usize| {
            let (sin, cos) = (TAU * step as f64 / f64::from(self.count.max(1))).sin_cos();
            [u * cos - v * sin, u * sin + v * cos]
        };
        match (self.mode, k) {
            (SymmetryMode::Dual, 1) => [-u, v],
            (SymmetryMode::Dual, 2) => [-u, -v],
            (SymmetryMode::Wavy, _) => [u, 2.0 * self.wave(u) - v],
            (SymmetryMode::Circle, _) => across_radius(self.size),
            (SymmetryMode::Spiral, _) => {
                // Across the nearest arm on the point's own ray.
                let turn = v.atan2(u).rem_euclid(TAU) / TAU;
                let arm = (u.hypot(v) / self.pitch() - turn).round().max(0.0);
                across_radius((turn + arm) * self.pitch())
            }
            (SymmetryMode::ParallelLines, 0) => [u, 2.0 * self.size - v],
            (SymmetryMode::ParallelLines, _) => [u, -2.0 * self.size - v],
            (SymmetryMode::Radial, k) => turned([u, v], k + 1),
            (SymmetryMode::Mandala, k) => {
                let n = usize::from(self.count);
                if k + 1 < n { turned([u, v], k + 1) } else { turned([u, -v], k + 1 - n) }
            }
            _ => [u, -v],
        }
    }
    fn to_document(self, [u, v]: [f64; 2]) -> [f64; 2] {
        let (d, n) = self.frame();
        [self.center[0] + u * d[0] + v * n[0], self.center[1] + u * d[1] + v * n[1]]
    }
    pub fn reflected_passes(self, points: &[StrokePoint]) -> Vec<Vec<StrokePoint>> {
        let (d, n) = self.frame();
        let one = |k: usize, p: &StrokePoint| {
            let [dx, dy] = [p.x - self.center[0], p.y - self.center[1]];
            let [x, y] = self.to_document(self.image(k, [dx * d[0] + dy * d[1], dx * n[0] + dy * n[1]]));
            StrokePoint { x, y, ..*p }
        };
        (0..self.mirror_count()).map(|k| points.iter().map(|p| one(k, p)).collect()).collect()
    }

    /// The guide lines: infinite axes clipped to document bounds without assuming that their centre
    /// is inside, and the shaped modes as polylines.
    pub fn segments(self, size: [f64; 2]) -> Vec<[[f64; 2]; 2]> {
        // Far enough to leave the document from the centre in every direction.
        let reach = [0.0, size[0]].into_iter().flat_map(|x| [0.0, size[1]].map(|y| (x - self.center[0]).hypot(y - self.center[1]))).fold(1.0, f64::max);
        let polyline = |points: Vec<[f64; 2]>| -> Vec<[[f64; 2]; 2]> {
            let points: Vec<_> = points.into_iter().map(|p| self.to_document(p)).collect();
            points.windows(2).filter_map(|w| Some([*w.first()?, *w.get(1)?])).collect()
        };
        let steps = |repeats: f64| (repeats * f64::from(GUIDE_STEPS)).ceil().max(1.0) as u32;
        match self.mode {
            SymmetryMode::Wavy => {
                let waves = (2.0 * reach / (4.0 * self.size)).min(MAX_REPEATS);
                let (n, half) = (steps(waves), waves * 2.0 * self.size);
                polyline(
                    (0..=n)
                        .map(|i| {
                            let u = -half + 2.0 * half * f64::from(i) / f64::from(n);
                            [u, self.wave(u)]
                        })
                        .collect(),
                )
            }
            SymmetryMode::Circle => polyline(
                (0..=2 * GUIDE_STEPS)
                    .map(|i| {
                        let (sin, cos) = (TAU * f64::from(i) / f64::from(2 * GUIDE_STEPS)).sin_cos();
                        [self.size * cos, self.size * sin]
                    })
                    .collect(),
            ),
            SymmetryMode::Spiral => {
                let turns = (reach / self.pitch()).min(MAX_REPEATS);
                let n = steps(turns);
                polyline(
                    (0..=n)
                        .map(|i| {
                            let t = turns * f64::from(i) / f64::from(n);
                            let (sin, cos) = (TAU * t).sin_cos();
                            [t * self.pitch() * cos, t * self.pitch() * sin]
                        })
                        .collect(),
                )
            }
            SymmetryMode::ParallelLines => {
                let (d, _) = self.frame();
                [self.size, -self.size].into_iter().filter_map(|v| clipped(self.to_document([0.0, v]), d, size)).collect()
            }
            SymmetryMode::Radial | SymmetryMode::Mandala => (0..self.count)
                .map(|i| {
                    let (sin, cos) = (TAU * f64::from(i) / f64::from(self.count.max(1))).sin_cos();
                    [self.center, self.to_document([reach * cos, reach * sin])]
                })
                .collect(),
            _ => self.directions().into_iter().filter_map(|d| clipped(self.center, d, size)).collect(),
        }
    }
}

/// The part of the line through `at` along `d` inside a document of `size`.
fn clipped(at: [f64; 2], d: [f64; 2], size: [f64; 2]) -> Option<[[f64; 2]; 2]> {
    let (mut lo, mut hi) = (f64::NEG_INFINITY, f64::INFINITY);
    for ((origin, direction), extent) in at.into_iter().zip(d).zip(size) {
        if direction.abs() < 1e-12 {
            if origin < 0.0 || origin > extent {
                return None;
            }
        } else {
            let (a, b) = (-origin / direction, (extent - origin) / direction);
            lo = lo.max(a.min(b));
            hi = hi.min(a.max(b));
        }
    }
    if !lo.is_finite() || !hi.is_finite() || hi < lo {
        return None;
    }
    Some([[at[0] + lo * d[0], at[1] + lo * d[1]], [at[0] + hi * d[0], at[1] + hi * d[1]]])
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn modes_reflect_about_their_centre_and_keep_stylus_data() {
        let p = StrokePoint { x: 12.0, y: 25.0, pressure: 0.4, tilt_x: 18.0, ..Default::default() };
        for (mode, expected) in [(SymmetryMode::Vertical, [28.0, 25.0]), (SymmetryMode::Horizontal, [12.0, 35.0]), (SymmetryMode::Diagonal, [15.0, 22.0])] {
            let s = PresetSymmetry::new(mode, [20.0, 30.0], 0.0).unwrap();
            let r = s.reflected_passes(&[p])[0][0];
            assert!((r.x - expected[0]).abs() < 1e-9 && (r.y - expected[1]).abs() < 1e-9);
            assert_eq!((r.pressure, r.tilt_x), (p.pressure, p.tilt_x));
        }
        let s = PresetSymmetry::new(SymmetryMode::Dual, [20.0, 30.0], 0.0).unwrap();
        let copies = s.reflected_passes(&[p]);
        assert_eq!(copies.len(), 3);
        for (p, e) in copies.iter().zip([[28.0, 25.0], [12.0, 35.0], [28.0, 35.0]]) {
            assert!((p[0].x - e[0]).abs() < 1e-9 && (p[0].y - e[1]).abs() < 1e-9);
        }
    }
    #[test]
    fn rotated_axes_clip_on_rectangles_and_accept_half_pixel_centres() {
        for size in [[100.0, 100.0], [101.0, 53.0]] {
            for mode in [SymmetryMode::Vertical, SymmetryMode::Horizontal, SymmetryMode::Dual, SymmetryMode::Diagonal] {
                let s = PresetSymmetry::new(mode, [size[0] / 2.0, size[1] / 2.0], 0.0).unwrap();
                let segments = s.segments(size);
                assert_eq!(segments.len(), if mode == SymmetryMode::Dual { 2 } else { 1 });
                for [a, b] in segments {
                    for p in [a, b] {
                        assert!(p[0] >= -1e-9 && p[0] <= size[0] + 1e-9 && p[1] >= -1e-9 && p[1] <= size[1] + 1e-9);
                    }
                }
                if mode == SymmetryMode::Diagonal {
                    let d = s.directions()[0];
                    assert!((d[0] - d[1]).abs() < 1e-9);
                }
            }
        }
        let s = PresetSymmetry::new(SymmetryMode::Vertical, [20.0, 30.0], 90.0).unwrap();
        let p = s.reflected_passes(&[StrokePoint::new(12.0, 25.0, 1.0)])[0][0];
        assert!((p.x - 12.0).abs() < 1e-9 && (p.y - 35.0).abs() < 1e-9);
        assert!(PresetSymmetry::new(SymmetryMode::Dual, [f64::NAN, 0.0], 0.0).is_none());
        assert!(PresetSymmetry::new(SymmetryMode::Dual, [0.0, 0.0], f64::INFINITY).is_none());
        assert!(PresetSymmetry::new(SymmetryMode::Dual, [MAX_COORDINATE + 1.0, 0.0], 0.0).is_none());
        assert!(PresetSymmetry::new(SymmetryMode::Horizontal, [20.0, -5.0], 0.0).unwrap().segments([100.0, 60.0]).is_empty());
    }
    fn copies(s: PresetSymmetry, x: f64, y: f64) -> Vec<[f64; 2]> {
        s.reflected_passes(&[StrokePoint::new(x, y, 1.0)]).iter().map(|p| [p[0].x, p[0].y]).collect()
    }
    fn near(a: [f64; 2], b: [f64; 2]) -> bool {
        (a[0] - b[0]).hypot(a[1] - b[1]) < 1e-6
    }
    fn shaped(mode: SymmetryMode) -> PresetSymmetry {
        PresetSymmetry::new(mode, [100.0, 80.0], 0.0).unwrap().with_size(20.0).unwrap()
    }
    #[test]
    fn shaped_modes_mirror_across_their_own_line() {
        assert!(near(copies(shaped(SymmetryMode::Circle), 115.0, 80.0)[0], [125.0, 80.0]));
        // Vertical lines 20 px either side of the centre.
        let lines = copies(shaped(SymmetryMode::ParallelLines), 110.0, 33.0);
        assert!(lines.iter().any(|p| near(*p, [130.0, 33.0])) && lines.iter().any(|p| near(*p, [50.0, 33.0])));
        for mode in [SymmetryMode::Wavy, SymmetryMode::Circle, SymmetryMode::Spiral, SymmetryMode::ParallelLines] {
            for rotation in [0.0, 37.0] {
                let s = PresetSymmetry { rotation, ..shaped(mode) };
                // A point on the drawn guide is its own copy, and a copy's copy is the point again.
                for [a, _] in s.segments([200.0, 160.0]).into_iter().skip(20).step_by(7) {
                    assert!(copies(s, a[0], a[1]).iter().any(|p| near(*p, a)), "{mode:?} {a:?}");
                }
                let p = [104.0, 91.0];
                let q = copies(s, p[0], p[1])[0];
                assert!(!near(p, q) && copies(s, q[0], q[1]).iter().any(|b| near(*b, p)), "{mode:?} {q:?}");
            }
        }
    }
    #[test]
    fn radial_copies_turn_and_mandala_copies_also_mirror() {
        let radial = shaped(SymmetryMode::Radial).with_count(4).unwrap();
        let got = copies(radial, 103.0, 70.0);
        assert_eq!(got.len(), 3);
        for want in [[110.0, 83.0], [97.0, 90.0], [90.0, 77.0]] {
            assert!(got.iter().any(|p| near(*p, want)), "{want:?} in {got:?}");
        }
        let mandala = shaped(SymmetryMode::Mandala).with_count(4).unwrap();
        let got = copies(mandala, 103.0, 70.0);
        assert_eq!((got.len(), mandala.mirror_count()), (7, 7));
        assert!(got.iter().any(|p| near(*p, [97.0, 70.0])), "mirrored in its own segment: {got:?}");
        assert!(radial.with_count(1).is_none() && radial.with_count(13).is_none() && mandala.with_count(11).is_none());
        assert!(shaped(SymmetryMode::Circle).with_count(4).is_none());
    }
    #[test]
    fn a_flipped_wave_and_spiral_are_the_mirror_image() {
        for mode in [SymmetryMode::Wavy, SymmetryMode::Spiral] {
            let s = shaped(mode);
            let flipped = PresetSymmetry { mirrored: true, ..s };
            let (a, b) = (copies(s, 104.0, 91.0)[0], copies(flipped, 96.0, 91.0)[0]);
            assert!(near([200.0 - a[0], a[1]], b), "{mode:?} {a:?} {b:?}");
        }
    }
    #[test]
    fn guides_stay_bounded_and_finite_at_extreme_sizes() {
        for mode in SymmetryMode::ALL {
            for size in [1.0, MAX_COORDINATE] {
                let s = PresetSymmetry::new(mode, [-5000.0, 40.0], 12.0).unwrap().with_size(size).unwrap();
                let lines = s.segments([300_000.0, 300_000.0]);
                assert!(lines.len() <= 4096 && lines.iter().flatten().flatten().all(|v| v.is_finite()), "{mode:?} {}", lines.len());
                assert!(copies(s, -5000.0, 40.0).iter().flatten().all(|v| v.is_finite()), "{mode:?} at its centre");
            }
        }
        assert!(shaped(SymmetryMode::Circle).with_size(f64::NAN).is_none() && shaped(SymmetryMode::Circle).with_size(0.0).is_none());
    }
}
