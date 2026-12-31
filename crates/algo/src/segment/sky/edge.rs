//! IbnKabed build: the sky's edge taken from the full-size colours.
//!
//! [`super::select_sky`] decides on a reduced copy, so along a ragged ridge or foliage its edge
//! lies a few pixels inside the sky, and what replaces the sky leaves a rim of the old one. Every
//! pixel in a band around that edge is placed again between the mean sky and the mean foreground
//! near it; where the two look alike the first mask stays. Used by Edit › Sky Replacement.

use photal_geom::Rect;

use super::{Region, Sampler, WORK_PX, scale_for};
use crate::matting::box_mean;

const TILE: i32 = 256;
/// Squared distance between the sky and the foreground below which colour doesn't tell them apart.
const MIN_CONTRAST: f32 = 0.01;

/// Refines the edge of `sky` (a mask over `canvas`) in place.
pub fn refine_sky_edge(sampler: &dyn Sampler, canvas: Rect, sky: &mut Region) {
    let band = (scale_for(canvas, WORK_PX) * 5).clamp(8, 64);
    let bbox = sky.bbox.inflate(band as i32).intersect(&canvas);
    let grown = grow(sky, bbox);
    let mut tiles = Vec::new();
    let mut y = bbox.y0;
    while y < bbox.y1 {
        let mut x = bbox.x0;
        while x < bbox.x1 {
            tiles.push(Rect::new(x, y, (x + TILE).min(bbox.x1), (y + TILE).min(bbox.y1)));
            x += TILE;
        }
        y += TILE;
    }
    let run = |t: &Rect| refine_tile(sampler, canvas, &grown, *t, band).map(|v| (*t, v));
    #[cfg(not(target_arch = "wasm32"))]
    let parts: Vec<(Rect, Vec<u8>)> = {
        use rayon::prelude::*;
        tiles.par_iter().filter_map(run).collect()
    };
    #[cfg(target_arch = "wasm32")]
    let parts: Vec<(Rect, Vec<u8>)> = tiles.iter().filter_map(run).collect();
    *sky = grown;
    let width = bbox.width() as usize;
    for (t, v) in parts {
        for (line, y) in v.chunks_exact(t.width() as usize).zip(t.y0..) {
            let at = (y - bbox.y0) as usize * width + (t.x0 - bbox.x0) as usize;
            if let Some(out) = sky.mask.get_mut(at..at + line.len()) {
                out.copy_from_slice(line);
            }
        }
    }
}

/// `r` over the larger box `bbox`, empty outside its own.
fn grow(r: &Region, bbox: Rect) -> Region {
    Region { bbox, mask: window(r, bbox).iter().map(|v| (v * 255.0).round() as u8).collect() }
}

/// The coverage of `r` over `win`, 0 outside its box.
fn window(r: &Region, win: Rect) -> Vec<f32> {
    let width = r.bbox.width() as i32;
    (win.y0..win.y1)
        .flat_map(|y| (win.x0..win.x1).map(move |x| (x, y)))
        .map(|(x, y)| {
            let inside = x >= r.bbox.x0 && x < r.bbox.x1 && y >= r.bbox.y0 && y < r.bbox.y1;
            let at = (y - r.bbox.y0) as usize * width as usize + (x - r.bbox.x0).max(0) as usize;
            if inside { r.mask.get(at).map_or(0.0, |v| f32::from(*v) / 255.0) } else { 0.0 }
        })
        .collect()
}

/// The mean of `img` over the pixels `sure` within `r`, and how many of them there are (0..1).
fn local_mean(img: &[[f32; 3]], sure: &[f32], (w, h): (usize, usize), r: usize) -> ([Vec<f32>; 3], Vec<f32>) {
    let of = |c: usize| {
        let v: Vec<f32> = img.iter().zip(sure).map(|(p, s)| p[c] * s).collect();
        box_mean(&v, w, h, r)
    };
    ([of(0), of(1), of(2)], box_mean(sure, w, h, r))
}

/// The refined coverage of one tile; `None` where no edge crosses it.
fn refine_tile(sampler: &dyn Sampler, canvas: Rect, sky: &Region, tile: Rect, band: usize) -> Option<Vec<u8>> {
    let win = tile.inflate(band as i32 * 4).intersect(&canvas);
    let size = (win.width() as usize, win.height() as usize);
    let old = window(sky, win);
    let hard: Vec<f32> = old.iter().map(|v| if *v > 0.5 { 1.0 } else { 0.0 }).collect();
    let near = box_mean(&hard, size.0, size.1, band);
    let sure_sky: Vec<f32> = near.iter().map(|v| if *v > 0.999 { 1.0 } else { 0.0 }).collect();
    let sure_ground: Vec<f32> = near.iter().map(|v| if *v < 0.001 { 1.0 } else { 0.0 }).collect();
    let index = |x: i32, y: i32| (y - win.y0) as usize * size.0 + (x - win.x0) as usize;
    let cells = || (tile.y0..tile.y1).flat_map(|y| (tile.x0..tile.x1).map(move |x| (x, y)));
    if cells().all(|(x, y)| near.get(index(x, y)).is_none_or(|v| !(0.001..=0.999).contains(v))) {
        return None;
    }
    let img = sampler.rgb(win).px;
    let (sky_sum, sky_n) = local_mean(&img, &sure_sky, size, band * 3);
    let (ground_sum, ground_n) = local_mean(&img, &sure_ground, size, band * 3);
    let value = |i: usize| -> Option<f32> {
        let (n, m) = (*sky_n.get(i)?, *ground_n.get(i)?);
        if !(0.001..=0.999).contains(near.get(i)?) || n < 1e-4 || m < 1e-4 {
            return None;
        }
        let (mut along, mut length) = (0.0, 0.0);
        for ((s, g), c) in sky_sum.iter().zip(&ground_sum).zip(img.get(i)?) {
            let (s, g) = (s.get(i)? / n, g.get(i)? / m);
            along += (c - g) * (s - g);
            length += (s - g) * (s - g);
        }
        // The foreground's own texture stays foreground: only colours well towards the sky are sky.
        (length > MIN_CONTRAST).then(|| smooth_ramp((along / length - 0.3) / 0.6))
    };
    Some(cells().map(|(x, y)| index(x, y)).map(|i| (value(i).unwrap_or_else(|| old.get(i).copied().unwrap_or(0.0)) * 255.0).round() as u8).collect())
}

fn smooth_ramp(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}
