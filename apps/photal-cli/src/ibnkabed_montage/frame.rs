//! IbnKabed build: `montage`'s pixel work on a frame (RGB, 8 bits): laying pictures and texts at
//! sub-pixel places, transitions, colour cards and the grade.

use rayon::prelude::{IndexedParallelIterator, IntoParallelIterator, ParallelIterator, ParallelSliceMut};

use crate::ibnkabed_cinema::{Finish, Lut, vignette_map};
use crate::ibnkabed_motion as motion;

/// A picture to lay on a frame, its colours premultiplied by its alpha.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Sprite {
    pub(super) w: usize,
    pub(super) h: usize,
    pub(super) px: Vec<u8>,
}

/// Where and how a sprite is laid.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Put {
    pub(super) x: f64,
    pub(super) y: f64,
    /// Grown about its middle.
    pub(super) scale: f64,
    pub(super) opacity: f64,
}

impl Sprite {
    /// Lays the sprite on `frame` (`w` pixels a row). A move by part of a pixel shows as one; at rest it stays sharp.
    pub(super) fn draw(&self, frame: &mut [u8], w: usize, put: Put) {
        let o = put.opacity.clamp(0.0, 1.0) as f32;
        if o <= 0.0 || self.w == 0 || self.h == 0 || put.scale <= 0.0 {
            return;
        }
        let (sw, sh) = (self.w as f64 * put.scale, self.h as f64 * put.scale);
        let (x0, y0) = (put.x + (self.w as f64 - sw) / 2.0, put.y + (self.h as f64 - sh) / 2.0);
        let still = (put.scale - 1.0).abs() < 1e-9 && (x0 - x0.round()).abs() < 1e-6 && (y0 - y0.round()).abs() < 1e-6;
        let left = (x0.floor() - 1.0).max(0.0) as usize;
        let right = ((x0 + sw).ceil() + 1.0).clamp(0.0, w as f64) as usize;
        frame.par_chunks_mut(w * 3).enumerate().for_each(|(y, row)| {
            let v = (y as f64 + 0.5 - y0) / put.scale - 0.5;
            if v <= -1.0 || v >= self.h as f64 {
                return;
            }
            for x in left..right {
                let u = (x as f64 + 0.5 - x0) / put.scale - 0.5;
                let p = if still { self.at(u.round() as i64, v.round() as i64) } else { self.between(u, v) };
                let a = p[3] / 255.0 * o;
                if a > 0.0 {
                    for (d, s) in row[x * 3..x * 3 + 3].iter_mut().zip(p) {
                        *d = (s * o + f32::from(*d) * (1.0 - a)).round().clamp(0.0, 255.0) as u8;
                    }
                }
            }
        });
    }

    fn at(&self, x: i64, y: i64) -> [f32; 4] {
        if x < 0 || y < 0 || x >= self.w as i64 || y >= self.h as i64 {
            return [0.0; 4];
        }
        let i = (y as usize * self.w + x as usize) * 4;
        [self.px[i], self.px[i + 1], self.px[i + 2], self.px[i + 3]].map(f32::from)
    }

    fn between(&self, u: f64, v: f64) -> [f32; 4] {
        let (x, y) = (u.floor(), v.floor());
        let (fx, fy) = ((u - x) as f32, (v - y) as f32);
        let (x, y) = (x as i64, y as i64);
        let (a, b, c, d) = (self.at(x, y), self.at(x + 1, y), self.at(x, y + 1), self.at(x + 1, y + 1));
        std::array::from_fn(|i| (a[i] * (1.0 - fx) + b[i] * fx) * (1.0 - fy) + (c[i] * (1.0 - fx) + d[i] * fx) * fy)
    }
}

/// The 0..255 coverage of a rounded box (x0, y0, x1, y1) on a `w`×`h` canvas.
pub(super) fn round_rect(w: usize, h: usize, r: [f64; 4], radius: f64) -> Vec<u8> {
    let (cx, cy) = (f64::midpoint(r[0], r[2]), f64::midpoint(r[1], r[3]));
    let (hx, hy) = ((r[2] - r[0]) / 2.0, (r[3] - r[1]) / 2.0);
    let k = radius.clamp(0.0, hx.min(hy).max(0.0));
    let mut out = vec![0u8; w * h];
    out.par_chunks_mut(w.max(1)).enumerate().for_each(|(y, row)| {
        let dy = (y as f64 + 0.5 - cy).abs() - (hy - k);
        for (x, o) in row.iter_mut().enumerate() {
            let dx = (x as f64 + 0.5 - cx).abs() - (hx - k);
            let d = dx.max(0.0).hypot(dy.max(0.0)) + dx.max(dy).min(0.0) - k;
            *o = ((0.5 - d).clamp(0.0, 1.0) * 255.0).round() as u8;
        }
    });
    out
}

/// A box blur of radius `r` (any fraction) along the rows, the result turned on its side; twice blurs both ways.
pub(super) fn box_turn<const N: usize>(src: &[u8], w: usize, h: usize, r: f64) -> Vec<u8> {
    let whole = r.max(0.0).floor() as i64;
    let part = (r.max(0.0) - whole as f64) as f32;
    let norm = 1.0 / (2.0 * whole as f32 + 1.0 + 2.0 * part);
    let blurred: Vec<Vec<u8>> = (0..h)
        .into_par_iter()
        .map(|y| {
            let row = &src[y * w * N..(y + 1) * w * N];
            let mut out = vec![0u8; w * N];
            let last = w as i64 - 1;
            for c in 0..N {
                let at = |x: i64| i32::from(row[x.clamp(0, last) as usize * N + c]);
                let mut sum: i32 = (-whole..=whole).map(at).sum();
                for x in 0..w as i64 {
                    let ends = (at(x - whole - 1) + at(x + whole + 1)) as f32 * part;
                    out[x as usize * N + c] = ((sum as f32 + ends) * norm).round().clamp(0.0, 255.0) as u8;
                    sum += at(x + whole + 1) - at(x - whole);
                }
            }
            out
        })
        .collect();
    let mut out = vec![0u8; src.len()];
    out.par_chunks_mut((h * N).max(1)).enumerate().for_each(|(x, col)| {
        for (o, row) in col.as_chunks_mut::<N>().0.iter_mut().zip(&blurred) {
            o.copy_from_slice(&row[x * N..x * N + N]);
        }
    });
    out
}

/// A frame out of focus.
fn blur(frame: &[u8], w: usize, h: usize, r: f64) -> Vec<u8> {
    if r < 0.05 {
        return frame.to_vec();
    }
    let mut f = frame.to_vec();
    for _ in 0..2 {
        f = box_turn::<3>(&box_turn::<3>(&f, w, h, r), h, w, r);
    }
    f
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Side {
    Left,
    Right,
    Up,
    Down,
}

impl Side {
    /// The unit step towards this side.
    pub(super) fn step(self) -> (f64, f64) {
        match self {
            Side::Left => (-1.0, 0.0),
            Side::Right => (1.0, 0.0),
            Side::Up => (0.0, -1.0),
            Side::Down => (0.0, 1.0),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Kind {
    Cut,
    Crossfade,
    DipBlack,
    DipWhite,
    Wipe,
    Slide,
    Zoom,
    Blur,
}

fn smooth(t: f64) -> f64 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn mix(a: &[u8], b: &[u8], t: f64) -> Vec<u8> {
    let t = t.clamp(0.0, 1.0) as f32;
    let mut out = vec![0u8; a.len()];
    out.par_chunks_mut(1 << 16).enumerate().for_each(|(k, o)| {
        let from = k << 16;
        for ((o, a), b) in o.iter_mut().zip(&a[from..]).zip(&b[from..]) {
            *o = (f32::from(*a) * (1.0 - t) + f32::from(*b) * t).round() as u8;
        }
    });
    out
}

/// The frame between scene frames `a` and `b` at `p` (0..1, neither end).
pub(super) fn transition(kind: Kind, side: Side, a: &[u8], b: &[u8], (w, h): (usize, usize), p: f64) -> Vec<u8> {
    match kind {
        Kind::Cut => {
            if p < 0.5 {
                a.to_vec()
            } else {
                b.to_vec()
            }
        }
        Kind::Crossfade => mix(a, b, p),
        Kind::DipBlack | Kind::DipWhite => {
            let v = if kind == Kind::DipBlack { 0u8 } else { 255 };
            let flat = vec![v; a.len()];
            if p < 0.5 { mix(a, &flat, smooth(p * 2.0)) } else { mix(&flat, b, smooth(p * 2.0 - 1.0)) }
        }
        Kind::Wipe => wipe(a, b, (w, h), side, smooth(p)),
        Kind::Slide => slide(a, b, (w, h), side, smooth(p)),
        Kind::Zoom => {
            let grown = |f: &[u8], z: f64| crate::ibnkabed_cinema::push_in(f, w as u32, h as u32, z);
            mix(&grown(a, 1.0 + 0.6 * p * p), &grown(b, 1.0 + 0.35 * (1.0 - p) * (1.0 - p)), smooth((p - 0.2) / 0.6))
        }
        Kind::Blur => {
            let r = w.min(h) as f64 * 0.02;
            mix(&blur(a, w, h, r * smooth(p * 1.6)), &blur(b, w, h, r * smooth((1.0 - p) * 1.6)), smooth((p - 0.2) / 0.6))
        }
    }
}

/// `b` uncovered behind a soft edge that travels to `side`.
fn wipe(a: &[u8], b: &[u8], (w, h): (usize, usize), side: Side, p: f64) -> Vec<u8> {
    let soft = 0.04;
    let edge = p * (1.0 + soft);
    let mut out = vec![0u8; a.len()];
    out.par_chunks_mut(w * 3).enumerate().for_each(|(y, row)| {
        for x in 0..w {
            let (u, v) = ((x as f64 + 0.5) / w as f64, (y as f64 + 0.5) / h as f64);
            let along = match side {
                Side::Right => u,
                Side::Left => 1.0 - u,
                Side::Down => v,
                Side::Up => 1.0 - v,
            };
            let t = smooth((edge - along) / soft) as f32;
            let i = (y * w + x) * 3;
            for c in 0..3 {
                row[x * 3 + c] = (f32::from(a[i + c]) * (1.0 - t) + f32::from(b[i + c]) * t).round() as u8;
            }
        }
    });
    out
}

/// `b` pushes `a` out towards `side`, by parts of a pixel.
fn slide(a: &[u8], b: &[u8], (w, h): (usize, usize), side: Side, p: f64) -> Vec<u8> {
    let (sx, sy) = side.step();
    let (dx, dy) = (sx * p * w as f64, sy * p * h as f64);
    // Where a point of the pair (a, then b behind it) lies: whole pixels from one of the two.
    let pick = |x: i64, y: i64, c: usize| -> f32 {
        let (wi, hi) = (w as i64, h as i64);
        let inside = (0..wi).contains(&x) && (0..hi).contains(&y);
        let (f, x, y) = if inside { (a, x, y) } else { (b, x + sx as i64 * wi, y + sy as i64 * hi) };
        f32::from(f[(y.clamp(0, hi - 1) * wi + x.clamp(0, wi - 1)) as usize * 3 + c])
    };
    let mut out = vec![0u8; a.len()];
    out.par_chunks_mut(w * 3).enumerate().for_each(|(y, row)| {
        let v = y as f64 - dy;
        let (y0, fy) = (v.floor() as i64, (v - v.floor()) as f32);
        for x in 0..w {
            let u = x as f64 - dx;
            let (x0, fx) = (u.floor() as i64, (u - u.floor()) as f32);
            for c in 0..3 {
                let s = if sx == 0.0 {
                    pick(x as i64, y0, c) * (1.0 - fy) + pick(x as i64, y0 + 1, c) * fy
                } else {
                    pick(x0, y as i64, c) * (1.0 - fx) + pick(x0 + 1, y as i64, c) * fx
                };
                row[x * 3 + c] = s.round() as u8;
            }
        }
    });
    out
}

/// A colour card: one colour, or a gradient at `angle` (0 = left to right, 90 = top to bottom), dithered against bands.
pub(super) fn card(from: [u8; 3], to: [u8; 3], angle: f64, (w, h): (u32, u32)) -> image::RgbaImage {
    let (s, c) = angle.to_radians().sin_cos();
    let reach = (f64::from(w) * c.abs() + f64::from(h) * s.abs()) / 2.0;
    image::RgbaImage::from_fn(w, h, |x, y| {
        let along = (f64::from(x) + 0.5 - f64::from(w) / 2.0) * c + (f64::from(y) + 0.5 - f64::from(h) / 2.0) * s;
        let t = (along / reach.max(1.0) + 1.0) / 2.0;
        // Interleaved gradient noise: even, and still from frame to frame.
        let n = (52.982_918_9 * (0.067_110_56 * f64::from(x) + 0.005_837_15 * f64::from(y)).fract()).fract();
        let v: [u8; 3] = std::array::from_fn(|k| (f64::from(from[k]) * (1.0 - t) + f64::from(to[k]) * t + if from[k] == to[k] { 0.5 } else { n }) as u8);
        image::Rgba([v[0], v[1], v[2], 255])
    })
}

/// A scene's colour.
#[derive(Clone, Debug, Default)]
pub(super) struct Grade {
    /// Stops.
    pub(super) exposure: f64,
    pub(super) contrast: f64,
    pub(super) saturation: f64,
    pub(super) temperature: f64,
    pub(super) lut: Option<Lut>,
    pub(super) lut_strength: f64,
    pub(super) vignette: f64,
    pub(super) grain: f64,
}

impl Grade {
    fn neutral(&self) -> bool {
        self.lut.is_none() && [self.exposure, self.contrast, self.saturation, self.temperature].iter().all(|v| v.abs() < 1e-9)
    }

    /// Exposure, temperature and contrast of one channel (0..1).
    fn channel(&self, v: f64, c: usize) -> f64 {
        let lin = f64::from(photal_color::convert::srgb_to_linear(v as f32));
        let warm = [1.0 + 0.18 * self.temperature, 1.0, 1.0 - 0.22 * self.temperature][c];
        let x = f64::from(photal_color::convert::linear_to_srgb((lin * self.exposure.exp2() * warm) as f32)).clamp(0.0, 1.0);
        // An S curve about the middle grey keeps black black and white white.
        let k = self.contrast;
        if k >= 0.0 { x + (smooth(x) - x) * k * 1.5 } else { x + (0.45 - x) * -k * 0.6 }.clamp(0.0, 1.0)
    }

    /// What every frame of the scene goes through; `None` when it keeps the source's colours.
    pub(super) fn finish(&self, (w, h): (u32, u32)) -> Option<Finish> {
        let vignette = (self.vignette > 0.0).then(|| vignette_map(w, h, std::f64::consts::PI / 4.0 * self.vignette.sqrt()));
        if self.neutral() && vignette.is_none() && self.grain <= 0.0 {
            return None;
        }
        Some(Finish { lut: (!self.neutral()).then(|| self.table()), vignette, grain: self.grain })
    }

    fn table(&self) -> Vec<[u8; 3]> {
        let curves: [Vec<f32>; 3] = std::array::from_fn(|c| (0..256).map(|i| self.channel(f64::from(i) / 255.0, c) as f32).collect());
        let (sat, strength) = (1.0 + self.saturation as f32, self.lut_strength as f32);
        (0..1u32 << 24)
            .into_par_iter()
            .map(|i| {
                let v = [curves[0][(i & 255) as usize], curves[1][((i >> 8) & 255) as usize], curves[2][(i >> 16) as usize]];
                let grey = 0.2126 * v[0] + 0.7152 * v[1] + 0.0722 * v[2];
                let v = v.map(|x| (grey + (x - grey) * sat).clamp(0.0, 1.0));
                let o = self.lut.as_ref().map_or(v, |l| {
                    let g = l.apply(v);
                    std::array::from_fn(|c| v[c] + (g[c] - v[c]) * strength)
                });
                o.map(|x| (x * 255.0).round().clamp(0.0, 255.0) as u8)
            })
            .collect()
    }
}

/// The camera over a scene.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Camera {
    pub(super) kind: Move,
    pub(super) amount: f64,
    pub(super) ease: motion::Ease,
    pub(super) focus: (f64, f64),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Move {
    None,
    Push,
    Pull,
    Pan(Side),
}

impl Camera {
    /// The size the scene's picture is made at, so no view is larger than its pixels.
    pub(super) fn work(&self, (w, h): (u32, u32)) -> (u32, u32) {
        let m = if self.kind == Move::None { 1.0 } else { 1.0 + self.amount };
        ((f64::from(w) * m).round() as u32, (f64::from(h) * m).round() as u32)
    }

    /// The part of the work picture shown at `t` (0..1): left, top, width, height.
    pub(super) fn view(&self, work: (u32, u32), out: (u32, u32), t: f64) -> (f64, f64, f64, f64) {
        let (ww, wh) = (f64::from(work.0), f64::from(work.1));
        let kind = match self.kind {
            Move::Push => motion::MoveKind::Push,
            Move::Pull => motion::MoveKind::Pull,
            Move::None => return (0.0, 0.0, ww, wh),
            Move::Pan(side) => {
                // Across the margin along the way, in the middle the other way.
                let e = self.ease.at(t);
                let (dx, dy) = side.step();
                let (rx, ry) = (ww - f64::from(out.0), wh - f64::from(out.1));
                let along = |d: f64, room: f64, focus: f64| {
                    if d == 0.0 {
                        room * focus
                    } else if d > 0.0 {
                        room * e
                    } else {
                        room * (1.0 - e)
                    }
                };
                return (along(dx, rx, self.focus.0), along(dy, ry, self.focus.1), f64::from(out.0), f64::from(out.1));
            }
        };
        motion::Camera { kind, amount: self.amount, ease: self.ease, focus: self.focus }.view(work, t)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn flat(v: u8, n: usize) -> Vec<u8> {
        vec![v; n]
    }

    #[test]
    fn every_transition_runs_from_one_scene_to_the_other_without_a_flash() {
        let (w, h) = (64usize, 36usize);
        let (a, b) = (flat(80, w * h * 3), flat(120, w * h * 3));
        for kind in [Kind::Crossfade, Kind::Wipe, Kind::Slide, Kind::Zoom, Kind::Blur] {
            for side in [Side::Left, Side::Right, Side::Up, Side::Down] {
                let mean = |p: f64| {
                    let f = transition(kind, side, &a, &b, (w, h), p);
                    f.iter().map(|v| f64::from(*v)).sum::<f64>() / f.len() as f64
                };
                let run: Vec<f64> = (1..20).map(|k| mean(f64::from(k) / 20.0)).collect();
                assert!(run.windows(2).all(|p| p[1] >= p[0] - 0.6), "{kind:?} {side:?} {run:?}");
                assert!(run[0] < 85.0 && run[18] > 115.0, "{kind:?} {side:?} {run:?}");
            }
        }
        let dip = transition(Kind::DipBlack, Side::Left, &a, &b, (w, h), 0.5);
        assert!(dip.iter().all(|v| *v < 2));
    }

    #[test]
    fn a_sprite_moves_by_parts_of_a_pixel_and_rests_sharp() {
        let s = Sprite { w: 1, h: 1, px: vec![255; 4] };
        let put = |x: f64| {
            let mut f = vec![0u8; 5 * 3];
            s.draw(&mut f, 5, Put { x, y: 0.0, scale: 1.0, opacity: 1.0 });
            (0..5).map(|i| f[i * 3]).collect::<Vec<_>>()
        };
        assert_eq!(put(2.0), [0, 0, 255, 0, 0]);
        assert_eq!(put(2.25), [0, 0, 191, 64, 0]);
    }

    #[test]
    fn a_box_blur_keeps_a_flat_field_and_the_turn_undoes_itself() {
        let f: Vec<u8> = (0..6 * 4).map(|i| i as u8 * 10).collect();
        assert_eq!(box_turn::<1>(&box_turn::<1>(&f, 6, 4, 0.0), 4, 6, 0.0), f);
        assert_eq!(blur(&flat(77, 12 * 9 * 3), 12, 9, 2.4), flat(77, 12 * 9 * 3));
    }

    #[test]
    fn a_neutral_grade_does_nothing_and_a_grade_keeps_the_ends() {
        assert!(Grade::default().finish((8, 8)).is_none());
        let g = Grade { contrast: 0.5, ..Grade::default() };
        assert!(g.channel(0.0, 0).abs() < 1e-6 && (g.channel(1.0, 0) - 1.0).abs() < 1e-4);
        assert!(g.channel(0.25, 0) < 0.25 && g.channel(0.75, 0) > 0.75);
        let warm = Grade { temperature: 0.5, ..Grade::default() };
        assert!(warm.channel(0.5, 0) > 0.5 && warm.channel(0.5, 2) < 0.5);
    }

    #[test]
    fn a_pan_crosses_the_margin_at_full_size() {
        let c = Camera { kind: Move::Pan(Side::Down), amount: 0.1, ease: motion::Ease::Linear, focus: (0.5, 0.5) };
        let work = c.work((100, 50));
        assert_eq!(work, (110, 55));
        assert_eq!(c.view(work, (100, 50), 0.0), (5.0, 0.0, 100.0, 50.0));
        assert_eq!(c.view(work, (100, 50), 1.0), (5.0, 5.0, 100.0, 50.0));
    }
}
