//! IbnKabed build: Select and Mask's Refine Hair. Finds where strands leave the
//! selection's edge and answers with Refine Edge Brush strokes over them, so the workspace shows,
//! undoes and replays them like strokes painted by hand.
//!
//! A strand is fine detail just outside the edge: the share of detailed pixels there is compared
//! with the share in the background farther away. A clean edge has none, and a busy background
//! has as much everywhere, so neither is painted. This is a measure, not recognition: fur, grass
//! and fringe count as hair, which is what the brush is for.

use std::collections::BTreeSet;

use photal_geom::Rect;
use photal_raster::Surface;

use super::{EdgeStroke, box_mean};
use crate::segment::Sampler;

/// Longest side of the reduced copy the edge is examined on.
const WORK_SIDE: usize = 1024;
/// Least colour step between neighbours that counts as detail.
const DETAIL: f32 = 0.06;
/// Least share of detailed pixels beyond an edge with strands, and how far it must exceed the
/// background's own.
const SHARE: f32 = 0.10;
const OVER_BACKGROUND: f32 = 2.5;
/// Most points the strokes hold in all.
const MAX_POINTS: usize = 4000;

/// The selection and the picture around it, reduced.
struct Work {
    area: Rect,
    step: usize,
    w: usize,
    h: usize,
    /// 1 where selected.
    mask: Vec<f32>,
    /// 1 where a neighbour's colour differs.
    detail: Vec<f32>,
}

impl Work {
    fn new(sampler: &dyn Sampler, sel: &Surface, area: Rect) -> Work {
        let step = (area.width().max(area.height()) as usize).div_ceil(WORK_SIDE).max(1);
        let img = sampler.rgb_scaled(area, step);
        let (w, h) = (img.w, img.h);
        let mut mask = Vec::with_capacity(w * h);
        let mut detail = Vec::with_capacity(w * h);
        for y in 0..h {
            for x in 0..w {
                let at = |v: usize, o: i32, end: i32| (o + (v * step + step / 2) as i32).min(end - 1);
                let on = sel.sample_channel(at(x, area.x0, area.x1), at(y, area.y0, area.y1), 0) >= 0.5;
                mask.push(if on { 1.0 } else { 0.0 });
                let p = img.at(x, y);
                let differs = |q: [f32; 3]| p.iter().zip(&q).any(|(a, b)| (a - b).abs() > DETAIL);
                let fine = (x > 0 && differs(img.at(x - 1, y))) || (y > 0 && differs(img.at(x, y - 1)));
                detail.push(if fine { 1.0 } else { 0.0 });
            }
        }
        Work { area, step, w, h, mask, detail }
    }

    /// Per pixel, the share of detail among the unselected pixels within `r` that are clear of the
    /// edge itself; 0 where there are too few to tell or the background is as busy.
    fn strands(&self, r: usize) -> Vec<f32> {
        let mean = |v: &[f32], r: usize| box_mean(v, self.w, self.h, r);
        let clear: Vec<f32> = mean(&self.mask, 2).iter().map(|m| if *m <= 1e-6 { 1.0 } else { 0.0 }).collect();
        let far: Vec<bool> = mean(&self.mask, r * 2).iter().map(|m| *m <= 1e-6).collect();
        let (count, busy) = far.iter().zip(&self.detail).filter(|(f, _)| **f).fold((0usize, 0.0f32), |(n, s), (_, d)| (n + 1, s + d));
        let background = if count > 100 { busy / count as f32 } else { 0.0 };
        let least = SHARE.max(background * OVER_BACKGROUND);
        let fine: Vec<f32> = clear.iter().zip(&self.detail).map(|(c, d)| c * d).collect();
        mean(&fine, r).iter().zip(mean(&clear, r)).map(|(f, c)| if c > 0.1 && f / c > least { f / c } else { 0.0 }).collect()
    }

    /// Document points just outside the edge where strands leave it, about `spacing` px apart.
    fn points(&self, r: usize, spacing: f32) -> Vec<(f32, f32)> {
        let strands = self.strands(r);
        let blurred = box_mean(&self.mask, self.w, self.h, r);
        let get = |v: &[f32], x: usize, y: usize| v.get(y * self.w + x).copied().unwrap_or(0.0);
        let mut taken: BTreeSet<(i32, i32)> = BTreeSet::new();
        let mut out = Vec::new();
        for y in 1..self.h.saturating_sub(1) {
            for x in 1..self.w.saturating_sub(1) {
                let edge = get(&self.mask, x, y) > 0.5 && [(x - 1, y), (x + 1, y), (x, y - 1), (x, y + 1)].iter().any(|(a, b)| get(&self.mask, *a, *b) < 0.5);
                if !edge || get(&strands, x, y) <= 0.0 {
                    continue;
                }
                let (gx, gy) = (get(&blurred, x + 1, y) - get(&blurred, x - 1, y), get(&blurred, x, y + 1) - get(&blurred, x, y - 1));
                let len = gx.hypot(gy).max(1e-6);
                let reach = r as f32 * 0.4 / len;
                let k = self.step as f32;
                let p = (self.area.x0 as f32 + (x as f32 + 0.5 - gx * reach) * k, self.area.y0 as f32 + (y as f32 + 0.5 - gy * reach) * k);
                if out.len() < MAX_POINTS && taken.insert(((p.0 / spacing).floor() as i32, (p.1 / spacing).floor() as i32)) {
                    out.push(p);
                }
            }
        }
        out
    }
}

/// The Refine Edge Brush strokes over the strands along `sel`'s edge; none when its edge is clean.
pub fn hair_strokes(sampler: &dyn Sampler, sel: &Surface, canvas: Rect) -> Vec<EdgeStroke> {
    let everywhere = sel.default_pixel().first().is_some_and(|v| *v > 0.0);
    let content = if everywhere { canvas } else { sel.content_bounds().intersect(&canvas) };
    if content.is_empty() {
        return Vec::new();
    }
    // Hair stands out by about an eighth of the head's size.
    let size = (content.width().min(content.height()) as f32 * 0.12).clamp(12.0, 400.0);
    let work = Work::new(sampler, sel, content.inflate((size * 2.0).ceil() as i32).intersect(&canvas));
    let r = ((size / work.step as f32 / 2.0).round() as usize).max(3);
    let mut left = work.points(r, size / 4.0);
    // Neighbouring points join into one stroke; a gap starts another.
    let mut strokes: Vec<EdgeStroke> = Vec::new();
    while let Some(first) = left.pop() {
        let mut points = vec![first];
        let mut end = first;
        loop {
            let near = left.iter().enumerate().map(|(i, p)| (i, (p.0 - end.0).hypot(p.1 - end.1))).min_by(|a, b| a.1.total_cmp(&b.1));
            match near {
                Some((i, d)) if d <= size * 0.8 => {
                    end = left.swap_remove(i);
                    points.push(end);
                }
                _ => break,
            }
        }
        strokes.push(EdgeStroke { points, size, add: true });
    }
    strokes
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::matting::{EdgeBrush, RefineParams, refine_surface};
    use crate::segment::{ImageSampler, RgbImage};
    use photal_color::PixelFormat;

    const W: usize = 300;
    const H: usize = 300;
    const FG: [f32; 3] = [0.35, 0.2, 0.1];
    const BG: [f32; 3] = [0.7, 0.8, 0.9];

    /// A head from (90, 120) to (210, 260); `picture` says what else is dark.
    fn strokes(picture: impl Fn(usize, usize) -> bool) -> (Vec<EdgeStroke>, RgbImage, Surface, Rect) {
        let head = |x: usize, y: usize| (90..210).contains(&x) && (120..260).contains(&y);
        let img = RgbImage::from_fn(W, H, |x, y| if head(x, y) || picture(x, y) { FG } else { BG });
        let canvas = Rect::new(0, 0, W as i32, H as i32);
        let mut sel = Surface::new(PixelFormat::GRAY8);
        sel.fill_rect(Rect::new(90, 120, 210, 260), &[1.0]);
        let found = hair_strokes(&ImageSampler { img: &img, origin: (0, 0) }, &sel, canvas);
        (found, img, sel, canvas)
    }

    /// Strands stand 12 px out of the head's top: they are painted there and nowhere else, and
    /// the refined selection takes them without the background between them.
    #[test]
    fn strands_above_the_head_are_painted_and_picked_up() {
        let (found, img, sel, canvas) = strokes(|x, y| (90..210).contains(&x) && x.is_multiple_of(5) && (108..120).contains(&y));
        assert!(!found.is_empty(), "the strands are found");
        let points: Vec<(f32, f32)> = found.iter().flat_map(|s| s.points.clone()).collect();
        assert!(points.iter().all(|p| p.1 < 150.0), "only along the top: {points:?}");
        assert!(points.iter().any(|p| p.0 < 120.0) && points.iter().any(|p| p.0 > 180.0), "all along it: {points:?}");
        let brush = EdgeBrush::new(&found, canvas);
        let s = ImageSampler { img: &img, origin: (0, 0) };
        let out = refine_surface(&s, &sel, canvas, &RefineParams::default(), brush.as_ref()).unwrap().unwrap();
        assert!(out.sample_channel(150, 113, 0) > 0.8, "a strand: {}", out.sample_channel(150, 113, 0));
        assert!(out.sample_channel(152, 113, 0) < 0.2, "between strands: {}", out.sample_channel(152, 113, 0));
        assert!(out.sample_channel(150, 200, 0) > 0.99 && out.sample_channel(150, 40, 0) < 0.01);
    }

    #[test]
    fn a_clean_edge_and_a_busy_background_are_left_alone() {
        assert!(strokes(|_, _| false).0.is_empty(), "a clean edge");
        assert!(strokes(|x, y| (x / 3 + y / 3).is_multiple_of(2)).0.is_empty(), "a pattern everywhere is not hair");
    }

    #[test]
    fn an_empty_selection_has_no_edge() {
        let img = RgbImage::new(20, 20);
        let sel = Surface::new(PixelFormat::GRAY8);
        assert!(hair_strokes(&ImageSampler { img: &img, origin: (0, 0) }, &sel, Rect::new(0, 0, 20, 20)).is_empty());
    }
}
