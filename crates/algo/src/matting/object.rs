//! IbnKabed build: Select and Mask's Object Aware refine mode. A learned matte of the
//! same picture (from the caller; nothing here runs a model) replaces the selection within a band
//! along its edge, so what was selected stays selected and only the edge follows the object.

use photal_geom::Rect;
use photal_raster::Surface;

use super::box_mean;

/// A matte laid over `area` (x, y, width, height in document px), `w`×`h` coverage bytes.
#[derive(Clone, Copy, Debug)]
pub struct Matte<'a> {
    pub area: [f32; 4],
    pub w: usize,
    pub h: usize,
    pub alpha: &'a [u8],
}

impl Matte<'_> {
    fn valid(&self) -> bool {
        let [x, y, w, h] = self.area;
        self.w > 0 && self.h > 0 && self.alpha.len() == self.w * self.h && [x, y, w, h].iter().all(|v| v.is_finite()) && w >= 1.0 && h >= 1.0
    }

    /// Document px per matte px.
    fn scale(&self) -> (f32, f32) {
        (self.area[2] / self.w as f32, self.area[3] / self.h as f32)
    }

    /// The selection's coverage at the middle of each matte pixel.
    fn sampled(&self, sel: &Surface) -> Vec<f32> {
        let (kx, ky) = self.scale();
        let at = |i: usize, k: f32, o: f32| (o + (i as f32 + 0.5) * k).floor() as i32;
        (0..self.h)
            .flat_map(|y| (0..self.w).map(move |x| (x, y)))
            .map(|(x, y)| sel.sample_channel(at(x, kx, self.area[0]), at(y, ky, self.area[1]), 0))
            .collect()
    }
}

/// The share of what `sel` selects that the matte covers too: low when the matte is of another thing.
pub fn matte_agreement(sel: &Surface, m: &Matte) -> f32 {
    if !m.valid() {
        return 0.0;
    }
    let (both, own) = m.sampled(sel).iter().zip(m.alpha).fold((0.0f64, 0.0f64), |(b, o), (s, a)| {
        let a = f64::from(*a) / 255.0;
        (b + f64::from(*s).min(a), o + f64::from(*s))
    });
    if own > 0.0 { (both / own) as f32 } else { 0.0 }
}

/// A bilinear reading of a `w`×`h` grid at (`x`, `y`) in its pixels, held at its sides.
fn bilinear(v: &[f32], w: usize, h: usize, x: f32, y: f32) -> f32 {
    let (x, y) = (x.clamp(0.0, (w - 1) as f32), y.clamp(0.0, (h - 1) as f32));
    let (x0, y0) = (x as usize, y as usize);
    let (x1, y1) = ((x0 + 1).min(w - 1), (y0 + 1).min(h - 1));
    let (tx, ty) = (x - x0 as f32, y - y0 as f32);
    let get = |x: usize, y: usize| v.get(y * w + x).copied().unwrap_or(0.0);
    let top = get(x0, y0) * (1.0 - tx) + get(x1, y0) * tx;
    let bottom = get(x0, y1) * (1.0 - tx) + get(x1, y1) * tx;
    top * (1.0 - ty) + bottom * ty
}

/// `sel` with the matte's coverage within `band` document px of its edge, easing back to `sel` at
/// the band's sides. Worked out at the matte's size and written a tile's row at a time.
pub fn matte_edge(sel: &Surface, m: &Matte, band: f32, canvas: Rect) -> Surface {
    let mut out = sel.clone();
    if !m.valid() || sel.channels() != 1 || !band.is_finite() {
        return out;
    }
    let (kx, ky) = m.scale();
    let r = ((band / kx.min(ky)).round().max(1.0) as usize).min(m.w.max(m.h));
    let on: Vec<f32> = m.sampled(sel).iter().map(|v| if *v >= 0.5 { 1.0 } else { 0.0 }).collect();
    // 1 at the edge (half the window selected), 0 from `r` pixels away; full over most of the band.
    let weight: Vec<f32> = box_mean(&on, m.w, m.h, r).iter().map(|v| ((1.0 - (2.0 * v - 1.0).abs()) * 3.0).clamp(0.0, 1.0)).collect();
    let alpha: Vec<f32> = m.alpha.iter().map(|a| f32::from(*a) / 255.0).collect();
    let [x, y, w, h] = m.area;
    let area = Rect::new(x.floor() as i32, y.floor() as i32, (x + w).ceil() as i32, (y + h).ceil() as i32).intersect(&canvas);
    const SIDE: i32 = 256;
    let mut y0 = area.y0;
    while y0 < area.y1 {
        let y1 = (y0 + SIDE).min(area.y1);
        let mut x0 = area.x0;
        while x0 < area.x1 {
            let part = Rect::new(x0, y0, (x0 + SIDE).min(area.x1), y1);
            let mut px = sel.read_region(part);
            let mut changed = false;
            for (i, v) in px.iter_mut().enumerate() {
                let (dx, dy) = ((i % part.width() as usize) as i32, (i / part.width() as usize) as i32);
                let (gx, gy) = (((part.x0 + dx) as f32 + 0.5 - x) / kx - 0.5, ((part.y0 + dy) as f32 + 0.5 - y) / ky - 0.5);
                let t = bilinear(&weight, m.w, m.h, gx, gy);
                if t > 0.0 {
                    *v += (bilinear(&alpha, m.w, m.h, gx, gy) - *v) * t;
                    changed = true;
                }
            }
            if changed {
                out.write_region(part, &px);
            }
            x0 += SIDE;
        }
        y0 = y1;
    }
    out.prune();
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn square(x0: i32, y0: i32, x1: i32, y1: i32) -> Surface {
        let mut s = Surface::new(photal_color::PixelFormat::GRAY8);
        s.fill_rect(Rect::new(x0, y0, x1, y1), &[1.0]);
        s
    }

    /// The selection is 6 px too wide and has a hole the matte misses: the edge moves to the object,
    /// the hole's far inside and everything past the band stay.
    #[test]
    fn the_edge_follows_the_matte_and_the_rest_stays() {
        let canvas = Rect::new(0, 0, 400, 400);
        let sel = square(94, 94, 306, 306);
        // The object is 100..300; the matte is at half size and also shows another thing far away.
        let (w, h) = (200usize, 200usize);
        let alpha: Vec<u8> = (0..w * h)
            .map(|i| {
                let (x, y) = (i % w, i / w);
                let object = (50..150).contains(&x) && (50..150).contains(&y) && !((95..105).contains(&x) && (95..105).contains(&y));
                if object || (x > 180 && y > 180) { 255 } else { 0 }
            })
            .collect();
        let m = Matte { area: [0.0, 0.0, 400.0, 400.0], w, h, alpha: &alpha };
        assert!(matte_agreement(&sel, &m) > 0.85);
        let out = matte_edge(&sel, &m, 16.0, canvas);
        let at = |x, y| out.sample_channel(x, y, 0);
        assert!(at(96, 200) < 0.05 && at(303, 200) < 0.05, "the rim outside the object is gone");
        assert!(at(103, 200) > 0.95 && at(297, 200) > 0.95);
        assert!(at(200, 200) > 0.99, "inside, past the band, nothing changes");
        assert!(at(380, 380) < 0.01, "another thing in the matte is not taken in");
    }

    #[test]
    fn a_matte_of_something_else_disagrees_and_bad_ones_change_nothing() {
        let sel = square(0, 0, 50, 50);
        let canvas = Rect::new(0, 0, 100, 100);
        let alpha: Vec<u8> = (0..100 * 100).map(|i| if i % 100 > 60 { 255 } else { 0 }).collect();
        let m = Matte { area: [0.0, 0.0, 100.0, 100.0], w: 100, h: 100, alpha: &alpha };
        assert!(matte_agreement(&sel, &m) < 0.01);
        for bad in [Matte { w: 0, ..m }, Matte { h: 7, ..m }, Matte { area: [f32::NAN, 0.0, 1.0, 1.0], ..m }] {
            assert_eq!(matte_agreement(&sel, &bad), 0.0);
            assert_eq!(matte_edge(&sel, &bad, 8.0, canvas).read_region(canvas), sel.read_region(canvas));
        }
    }
}
