use super::blur::tent;
use super::distance::{INSIDE_EPS, bevel_dist, par_fill, par_units};
#[cfg(doc)]
use super::paint::satin_lut;
use super::paint::{apply_lut, bevel_contour_lut, contour_lut, lut_at, offset};
use super::{Bevel, BevelStyle, BevelTechnique, GlobalLight, Map, Pattern, Placement, PreparedPatterns, Rect};

/// Where a bevel's maps paint: inside the shape (with the layer), outside it (onto the
/// backdrop), or both (emboss styles: maps 0–1 inside, 2–3 outside).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BevelPaint {
    Inner,
    Outer,
    Both,
}

/// Height below which an outer bevel pixel counts as off the bevel (beyond the blur's reach):
/// above float noise of the running-sum blur (~3e-7), far below anything that shades.
pub const BEVEL_H_EPS: f32 = 1e-5;

/// Bevel geometry shared by the CPU maps and the GPU programs.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BevelGeom {
    pub paint: BevelPaint,
    /// Box width of the smooth height blur (size; half the size, rounded up, for emboss styles).
    pub width: f32,
    /// Height-map gradient scale: depth × width (smooth) or depth × size (chisel), signed by
    /// direction.
    pub depth: f32,
    /// Pillow emboss: the outside slopes face the other way.
    pub pillow: bool,
    /// Chisel Soft: extra tent width over the chiselled height map.
    pub chisel_soft: f32,
}

pub fn bevel_geom(b: &Bevel) -> BevelGeom {
    let size = b.size.max(1.0);
    let emboss = matches!(b.style, BevelStyle::Emboss | BevelStyle::PillowEmboss);
    let paint = match b.style {
        BevelStyle::OuterBevel => BevelPaint::Outer,
        BevelStyle::Emboss | BevelStyle::PillowEmboss => BevelPaint::Both,
        BevelStyle::InnerBevel | BevelStyle::StrokeEmboss => BevelPaint::Inner,
    };
    // Emboss styles straddle the edge with half the size, rounded up to whole pixels: a 41 px
    // emboss blurs over 21 (psd-tools layer_effects: 20.5 left narrow letter parts up to
    // 5.7/255 dark, 21 is within 2.2).
    let width = if emboss { (size / 2.0).ceil() } else { size };
    let smooth = b.technique == BevelTechnique::Smooth;
    let sign = if b.up { 1.0 } else { -1.0 };
    BevelGeom {
        paint,
        width,
        // A bevel rises `depth × width / 2` px: Smooth with a slope falling from `depth` at the
        // edge (the tent), a chisel with the constant slope of its ramp (see `bevel_chisel_h`).
        // The Contour element's normalised transfer leaves its scale here (`bevel_contour_scale`).
        depth: b.depth * if smooth { width } else { size / 2.0 } * sign * b.contour.as_ref().map_or(1.0, |c| super::paint::bevel_contour_scale(c, !emboss)),
        pillow: b.style == BevelStyle::PillowEmboss,
        chisel_soft: if b.technique == BevelTechnique::ChiselSoft { (size / 4.0).max(1.0) } else { 0.0 },
    }
}

/// Bevel height map in `0..=1`. Smooth: the shape blurred by two box passes of the bevel
/// width. Chisel: linear ramps of the distance to the edge (size wide; emboss styles straddle the
/// edge), which [`bevel_dist`] gives. Soften blurs the result.
fn bevel_height(shape: &Map, b: &Bevel, g: &BevelGeom, tex: &TextureCtx, patterns: &PreparedPatterns<'_>) -> Map {
    let size = b.size.max(1.0);
    let mut h = if b.technique == BevelTechnique::Smooth {
        let mut h = shape.clone();
        tent(&mut h, g.width);
        h
    } else {
        let soft = g.chisel_soft > 0.0;
        let v = bevel_dist(shape, soft).into_iter().map(|d| bevel_chisel_h(g.paint, size, d, soft)).collect();
        // Chisel Soft is not blurred in Photoshop: its facets equal Chisel Hard's across a straight
        // edge, for inner and outer bevels and (IbnKabed build, measured on Photoshop 28 at 10 and
        // 20 px) for emboss styles too.
        Map { w: shape.w, h: shape.h, v }
    };
    // Contour element: the height profile through the contour.
    if let Some(c) = &b.contour {
        h = apply_lut(h, Some(bevel_contour_lut(c, g.paint != BevelPaint::Both)));
    }
    // Texture element: the pattern's luminance as extra height, scaled so a full-contrast step
    // at 100 % depth slopes like the bevel at its depth.
    if let Some(t) = &b.texture
        && let Some(tile) = patterns.get(&t.id, &t.name)
    {
        let unit = if b.depth.abs() > 1e-6 { (g.depth / b.depth).abs().max(1e-3) } else { g.width.max(1.0) };
        let place = Placement::anchored(tex.anchor, t.link, t.phase, t.scale, 0.0);
        let k = t.depth / unit;
        let (x0, y0) = (tex.rect.x0, tex.rect.y0);
        let w = h.w;
        par_units(
            h.v.len(),
            &mut h.v,
            w,
            &mut [] as &mut [()],
            0,
            || (),
            |_, y, row, _| {
                for (x, o) in row.iter_mut().enumerate() {
                    let p = tile.sample_area(&place, f64::from(x0 + x as i32) + 0.5, f64::from(y0 + y as i32) + 0.5);
                    let l = (0.299 * p[0] + 0.587 * p[1] + 0.114 * p[2]) * p[3];
                    *o += k * if t.invert { 1.0 - l } else { l };
                }
            },
        );
    }
    if b.soften >= 1.0 {
        tent(&mut h, b.soften);
    }
    h
}

/// Where a bevel texture tiles: the maps' rectangle, the document's patterns and the linked
/// origin (the effects reference point, else the layer's top-left).
pub struct TextureCtx<'a> {
    pub rect: Rect,
    pub patterns: &'a [Pattern],
    pub anchor: (f64, f64),
}

/// Chiselled height from the signed distance `d` of [`bevel_dist`] (keep in sync with `fs_mbevelh`).
///
/// Measured on Photoshop 27.11 and 28 across straight edges and ellipses (sizes 8 to 20): a chisel
/// facet has the constant slope `depth × size / (2 (size + 1))`, i.e. one height step of
/// `1 / (size + 1)` per pixel at the `depth × size / 2` scale of [`bevel_geom`], an emboss one of
/// `1 / (size + 2)` with its middle at the edge. IbnKabed build: the ramp runs on past
/// the edge, below 0 outside an inner bevel and above 1 inside an outer one, which gives the edge
/// pixels their slope; it stops a few pixels on, further than any slope reads it.
pub fn bevel_chisel_h(paint: BevelPaint, size: f32, d: f32, soft: bool) -> f32 {
    let ramp = size + 1.0;
    match paint {
        BevelPaint::Outer => ((ramp + d) / ramp).clamp(0.0, (ramp + 3.0) / ramp),
        BevelPaint::Both => 0.5 + 0.5 * (d / (size / 2.0 + 1.0)).clamp(-1.0, 1.0),
        // Soft starts a pixel further out and ends there too.
        BevelPaint::Inner if soft => ((d + 1.0) / ramp).clamp(-2.0 / ramp, (size + 2.0) / ramp),
        BevelPaint::Inner => (d / ramp).clamp(-2.0 / ramp, 1.0),
    }
}

/// Bevel highlight and shadow maps: `[hi, sh]` (inner or outer) or `[hi, sh, hi_out, sh_out]`
/// (emboss styles).
pub(super) fn bevel_maps(shape: &Map, b: &Bevel, light: &GlobalLight, tex: &TextureCtx, patterns: &PreparedPatterns<'_>) -> (Vec<Map>, BevelPaint) {
    let g = bevel_geom(b);
    let hmap = bevel_height(shape, b, &g, tex, patterns);
    let (angle, altitude) = if b.use_global_light { (light.angle, light.altitude) } else { (b.angle, b.altitude) };
    let (sa, ca) = angle.to_radians().sin_cos();
    let (se, ce) = altitude.to_radians().sin_cos();
    let light_v = [ca * ce, -sa * ce, se];
    // Region: 0 = inside (× the shape's alpha), 1 = under the layer's edge and outside.
    // A pixel is on the bevel where its height is raised. Emboss styles also shade the last pixel
    // past the blur's reach (a raised neighbour: it still slopes; psd-tools layer_effects'
    // emboss shadow runs one row past it), outer bevels don't (Photoshop oracle
    // bevel-outer-smooth).
    // Outer chisel bevels too: the pixel where their ramp reaches zero still slopes (Photoshop
    // 27.11 shades it, half strength, at `size + 1½` px out).
    let reach_past = g.paint == BevelPaint::Both || (g.paint == BevelPaint::Outer && b.technique != BevelTechnique::Smooth);
    let on_bevel = |x: i64, y: i64| hmap.get(x, y) > BEVEL_H_EPS || (reach_past && (0..9).any(|k| hmap.get(x + k % 3 - 1, y + k / 3 - 1) > BEVEL_H_EPS));
    // The gloss contour remaps the shading `n · light` before it splits into highlight (above
    // what it maps a flat face's `sin(altitude)` to) and shadow. Applied to the highlight and shadow amounts
    // instead, a contour that starts high (Rolling Slope - Descending) lit every pixel the light
    // missed, so a bevelled glyph's flat face took the full highlight (#7360) where Photoshop
    // leaves it at the layer's colour. The Linear contour changes nothing either way.
    let gloss = contour_lut(&b.gloss_contour);
    let shade_into = |depth: f32, region_kind: u8| -> (Map, Map) {
        let (mut hi, mut sh) = (Map::new(shape.w, shape.h, 0.0), Map::new(shape.w, shape.h, 0.0));
        // Rows on threads: every pixel reads only `hmap` and `shape`.
        par_units(
            hi.v.len(),
            &mut hi.v,
            shape.w,
            &mut sh.v,
            shape.w,
            || (),
            |_, y, hi_row, sh_row| {
                let y = y as i64;
                for x in 0..shape.w as i64 {
                    let i = y as usize * shape.w + x as usize;
                    // IbnKabed build: the slope is the mean of the three central
                    // differences across the 3 × 3 pixels around it; with the 5 × 5 chamfer distance
                    // it gives every pixel of a Chisel Hard bevel on an ellipse within 1.2 levels
                    // (an ellipse with a 20 px Chisel Hard inner bevel).
                    let at = |dx: i64, dy: i64| hmap.get(x + dx, y + dy);
                    let gx = ((at(1, -1) - at(-1, -1)) + (at(1, 0) - at(-1, 0)) + (at(1, 1) - at(-1, 1))) / 6.0 * depth;
                    let gy = ((at(-1, 1) - at(-1, -1)) + (at(0, 1) - at(0, -1)) + (at(1, 1) - at(1, -1))) / 6.0 * depth;
                    let n = [-gx, -gy, 1.0];
                    let len = (n[0] * n[0] + n[1] * n[1] + 1.0).sqrt();
                    let shade = (n[0] * light_v[0] + n[1] * light_v[1] + n[2] * light_v[2]) / len;
                    let region = if region_kind == 0 { shape.v[i] } else { f32::from(shape.v[i] < 1.0 - INSIDE_EPS && on_bevel(x, y)) };
                    // IbnKabed build: the mapped shading is compared with the flat face's
                    // unmapped `sin(altitude)`: Ramp-Peak gloss lights a flat face fully in Photoshop
                    // (photoshop corpus bevel-inner-gloss-ramp-peak.psd: 0.839 = 75 % white screened
                    // over the face), where subtracting the mapped flat face left it unlit.
                    let k = gloss.as_ref().map_or(shade - se, |l| lut_at(l, shade) - se);
                    if k > 0.0 {
                        hi_row[x as usize] = (k / (1.0 - se).max(1e-3)).clamp(0.0, 1.0) * region;
                    } else {
                        sh_row[x as usize] = (-k / se.max(1e-3)).clamp(0.0, 1.0) * region;
                    }
                }
            },
        );
        (hi, sh)
    };
    let maps = match g.paint {
        BevelPaint::Inner | BevelPaint::Outer => {
            let (hi, sh) = shade_into(g.depth, u8::from(g.paint == BevelPaint::Outer));
            vec![hi, sh]
        }
        BevelPaint::Both => {
            // One map per colour over the whole bevel: the inside half where the shape is (× its
            // alpha), the outside half (pillow: facing the other way) for the rest of each pixel.
            // A 1 % edge pixel of a pillow emboss takes the outside shading (Photoshop oracle
            // bevel-pillow-smooth), a 75 % one of an emboss mostly the inside (layer_effects).
            let (hi, sh) = shade_into(g.depth, 0);
            let (ho, so) = shade_into(if g.pillow { -g.depth } else { g.depth }, 1);
            let mix = |a: Map, b: Map| -> Map {
                let v = par_fill(a.w, a.h, 0.0, |y, row| {
                    for (x, o) in row.iter_mut().enumerate() {
                        let i = y * a.w + x;
                        let (x, y, s) = (a.v[i], b.v[i], shape.v[i]);
                        *o = if s > INSIDE_EPS { x } else { 0.0 } + y * (1.0 - s.min(1.0));
                    }
                });
                Map { w: a.w, h: a.h, v }
            };
            vec![mix(hi, ho), mix(sh, so)]
        }
    };
    (maps, g.paint)
}

/// The distance the two satin copies are offset by. Photoshop draws Distance 0 as 1 px (an
/// edge band of 2/size, measured in Photoshop 27.11), not as two copies cancelling out.
pub fn satin_distance(s: &photal_doc::effects::Satin) -> f32 {
    s.distance.max(1.0)
}

pub(super) fn satin_map(shape: &Map, s: &photal_doc::effects::Satin) -> Map {
    let (dx, dy) = offset(s.angle, satin_distance(s));
    let mut a = shape.shifted(dx, dy, 0.0);
    let mut b = shape.shifted(-dx, -dy, 0.0);
    // Two box passes of the satin size (fitted: 0.2 % mean error on psd-tools layer_effects).
    tent(&mut a, s.size);
    tent(&mut b, s.size);
    // IbnKabed build, measured on Photoshop 28:
    // the contour shapes each blurred copy before their difference, `|c(a) - c(b)|`, and Invert
    // flips that result. Where one copy is solid (b = 1) this is the mirrored lookup
    // `|c(1 - v) - c(1)|` of [`satin_lut`]; across a narrow part (a Peak contour at 20 px size, 10
    // distance) only this form matches: 22.5 % → 0 % of the pixels off.
    let l = contour_lut(&s.contour);
    let c = |v: f32| l.as_ref().map_or(v, |l| lut_at(l, v));
    let v =
        a.v.iter()
            .zip(&b.v)
            .zip(&shape.v)
            .map(|((x, y), sh)| {
                let m = (c(*x) - c(*y)).abs();
                (if s.invert { 1.0 - m } else { m }) * sh
            })
            .collect();
    Map { w: shape.w, h: shape.h, v }
}
