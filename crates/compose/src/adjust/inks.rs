//! IbnKabed build: the adjustments Photoshop works out on a CMYK document's own four
//! inks and on a Lab document's own L, a and b, beyond the ones `channels` already carries.
//!
//! Every rule here was read off Photoshop 28's channel values on a 17-level colour chart
//! (5184 colours a file, 8 and 16 bits). Largest error at
//! 16 bits, in 255ths: Channel Mixer 0.5, Selective Color 0.5, Colorize 0.1, Lab Hue/Saturation 0.1,
//! Lab Photo Filter 0.2. CMYK Photo Filter goes through the document's profile and is 1 to 2
//! levels off on average.

use photal_color::blend::{lum, set_lum};
use photal_color::convert::{CmykLab, cmyk_to_rgb_naive, rgb_to_cmyk, srgb_to_lab};
use photal_doc::adjust::{InkMatrix, NativeStops};

use super::color::{filter_scale, hdr_saturation_factor, hsl_to_rgb, hue_range_tables, selective_color_weights};
use super::tone::lut;
use super::{Adjustment, LAB_NEUTRAL, SampleType};

/// A ramp in a document's own channels, sorted by position.
type Ramp = Vec<(f32, [f32; 4])>;

/// An adjustment on straight inks (C, M, Y, K; 0 none) that also moves or remakes black.
pub enum InkAdjust<'a> {
    Mixer { rows: &'a InkMatrix, monochrome: bool },
    Selective { relative: bool, adjustments: &'a [[f32; 4]; 9] },
    Gradient { ramp: Ramp, reverse: bool },
    Colorize { hue: f32, saturation: f32, lightness: f32 },
    Filter { scale: [f32; 3], preserve: bool, profile: CmykLab },
}

/// Whether [`InkAdjust::new`] evaluates `adj`.
pub fn ink_adjusts(adj: &Adjustment) -> bool {
    matches!(
        adj,
        Adjustment::ChannelMixer { inks: Some(_), .. }
            | Adjustment::SelectiveColor { .. }
            | Adjustment::GradientMap { .. }
            | Adjustment::HueSaturation { colorize: true, .. }
            | Adjustment::PhotoFilter { .. }
    )
}

/// `stops` in the document's own channels: `native` when it is of that kind, else each display
/// colour converted by `own`.
fn ramp(stops: &[(f32, [f32; 3])], native: Option<&NativeStops>, lab: bool, own: impl Fn([f32; 3]) -> [f32; 4]) -> Ramp {
    let mut ramp: Ramp = match native {
        Some(n) if n.lab == lab => n.stops.clone(),
        _ => stops.iter().map(|(t, c)| (*t, own(*c))).collect(),
    };
    ramp.sort_by(|a, b| a.0.total_cmp(&b.0));
    ramp
}

/// `ramp` at `t`, straight between its stops.
fn ramp_at(ramp: &[(f32, [f32; 4])], t: f32) -> Option<[f32; 4]> {
    let (first, last) = (ramp.first()?, ramp.last()?);
    if t <= first.0 {
        return Some(first.1);
    }
    for w in ramp.windows(2) {
        let [a, b] = w else { continue };
        if t <= b.0 {
            let k = if b.0 > a.0 { (t - a.0) / (b.0 - a.0) } else { 0.0 };
            return Some(std::array::from_fn(|i| a.1[i] + (b.1[i] - a.1[i]) * k));
        }
    }
    Some(last.1)
}

/// Lightness raised towards 1 or lowered towards 0 by `l` (-1..=1).
fn lighten(v: f32, l: f32) -> f32 {
    if l > 0.0 { v + (1.0 - v) * l } else { v * (1.0 + l) }
}

/// L, a, b through a multiplication of its white-relative XYZ.
fn filter_lab(lab: [f32; 3], scale: [f32; 3]) -> [f32; 3] {
    const KNEE: f32 = 6.0 / 29.0;
    let fy = (lab[0] + 16.0) / 116.0;
    let f = [fy + lab[1] / 500.0, fy, fy - lab[2] / 200.0];
    let g: [f32; 3] = std::array::from_fn(|i| {
        let t = f[i];
        let v = if t > KNEE { t * t * t } else { 3.0 * KNEE * KNEE * (t - 4.0 / 29.0) } * scale[i];
        if v > KNEE * KNEE * KNEE { v.cbrt() } else { v / (3.0 * KNEE * KNEE) + 4.0 / 29.0 }
    });
    [116.0 * g[1] - 16.0, 500.0 * (g[0] - g[1]), 200.0 * (g[1] - g[2])]
}

impl<'a> InkAdjust<'a> {
    /// `None` for an adjustment the inks don't carry this way ([`ink_adjusts`]). Colours separate
    /// through the CMYK profile active on the thread, so make it inside the document's scope.
    pub fn new(adj: &'a Adjustment) -> Option<Self> {
        Some(match adj {
            Adjustment::ChannelMixer { inks: Some(rows), monochrome, .. } => InkAdjust::Mixer { rows, monochrome: *monochrome },
            Adjustment::SelectiveColor { relative, adjustments } => InkAdjust::Selective { relative: *relative, adjustments },
            Adjustment::GradientMap { stops, reverse, native, .. } => {
                InkAdjust::Gradient { ramp: ramp(stops, native.as_ref(), false, rgb_to_cmyk), reverse: *reverse }
            }
            Adjustment::HueSaturation { hue, saturation, lightness, colorize: true, .. } => InkAdjust::Colorize {
                hue: hue.rem_euclid(360.0) / 360.0,
                saturation: (saturation / 100.0).abs().min(1.0),
                lightness: (lightness / 100.0).clamp(-1.0, 1.0),
            },
            Adjustment::PhotoFilter { color, density, preserve_luminosity } => {
                InkAdjust::Filter { scale: filter_scale(*color, *density), preserve: *preserve_luminosity, profile: CmykLab::active() }
            }
            _ => return None,
        })
    }

    /// One pixel's inks, adjusted.
    pub fn apply(&self, ink: [f32; 4]) -> [f32; 4] {
        let ink = ink.map(|v| if v.is_finite() { v.clamp(0.0, 1.0) } else { 0.0 });
        let out = match self {
            // Linear on the inks, black a source and an output like the others.
            InkAdjust::Mixer { rows, monochrome } => {
                let mix = |r: &[f32; 5]| r[0] * ink[0] + r[1] * ink[1] + r[2] * ink[2] + r[3] * ink[3] + r[4];
                if *monochrome { [0.0, 0.0, 0.0, mix(&rows[0])] } else { [mix(&rows[0]), mix(&rows[1]), mix(&rows[2]), mix(&rows[3])] }
            }
            InkAdjust::Selective { relative, adjustments } => selective_inks(ink, *relative, adjustments),
            // Driven by the luminosity of the inks' plain complement, black multiplied in.
            InkAdjust::Gradient { ramp, reverse } => {
                let t = lum(cmyk_to_rgb_naive(ink));
                ramp_at(ramp, if *reverse { 1.0 - t } else { t }).unwrap_or(ink)
            }
            InkAdjust::Colorize { hue, saturation, lightness } => {
                let c = cmyk_to_rgb_naive(ink);
                let l = (c[0].max(c[1]).max(c[2]) + c[0].min(c[1]).min(c[2])) / 2.0;
                separate(hsl_to_rgb(*hue, *saturation, lighten(l, *lightness)))
            }
            InkAdjust::Filter { scale, preserve, profile } => {
                let f = profile.to_cmyk(filter_lab(profile.to_lab(ink), *scale));
                if *preserve {
                    // Black stays; the other inks keep the luminosity of their complement.
                    let own = [1.0 - ink[0], 1.0 - ink[1], 1.0 - ink[2]];
                    let c = set_lum([1.0 - f[0], 1.0 - f[1], 1.0 - f[2]], lum(own));
                    [1.0 - c[0], 1.0 - c[1], 1.0 - c[2], ink[3]]
                } else {
                    f
                }
            }
        };
        out.map(|v| v.clamp(0.0, 1.0))
    }
}

/// Photoshop's plain separation of an adjusted colour: black is what the brightest channel lacks,
/// and below a quarter brightness the other inks fade out in proportion (Colorize, exact).
fn separate(c: [f32; 3]) -> [f32; 4] {
    let max = c[0].max(c[1]).max(c[2]);
    if max <= 0.0 {
        return [0.0, 0.0, 0.0, 1.0];
    }
    let fade = (max * 4.0).min(1.0) / max;
    [(max - c[0]) * fade, (max - c[1]) * fade, (max - c[2]) * fade, 1.0 - max]
}

/// Selective Color on inks: the ranges weigh the inks' plain complement, and each slider moves its
/// own ink alone (Black only black, unlike RGB, where it darkens the three channels), a range never
/// past the ink's room.
fn selective_inks(ink: [f32; 4], relative: bool, adj: &[[f32; 4]; 9]) -> [f32; 4] {
    let w = selective_color_weights(cmyk_to_rgb_naive(ink));
    std::array::from_fn(|i| {
        let moved: f32 = w
            .iter()
            .zip(adj)
            .map(|(w, a)| {
                let raw = a[i] / 100.0 * if relative { ink[i] } else { 1.0 };
                w * if raw > 0.0 { raw.min(1.0 - ink[i]) } else { raw.max(-ink[i]) }
            })
            .sum();
        ink[i] + moved
    })
}

/// Hue on Photoshop's Lab colour wheel, in eighths of a turn (0..8): it runs round the square
/// `max(|a|, |b|) = s`, not a circle, from the corner a = b = s.
fn wheel_position(a: f32, b: f32) -> (f32, f32) {
    let s = a.abs().max(b.abs());
    if s <= 0.0 {
        return (0.0, 0.0);
    }
    let p = if b >= s && a > -s {
        1.0 - a / s
    } else if a <= -s && b > -s {
        3.0 - b / s
    } else if b <= -s && a < s {
        5.0 + a / s
    } else {
        7.0 + b / s
    };
    (p, s)
}

/// The a and b at a [`wheel_position`].
fn wheel_colour(p: f32, s: f32) -> [f32; 2] {
    let p = p.rem_euclid(8.0);
    let (a, b) = if p < 2.0 {
        (1.0 - p, 1.0)
    } else if p < 4.0 {
        (-1.0, 3.0 - p)
    } else if p < 6.0 {
        (p - 5.0, -1.0)
    } else {
        (1.0, p - 7.0)
    };
    [a * s, b * s]
}

/// Whether [`lab_op`] evaluates `adj`.
pub fn lab_adjusts(adj: &Adjustment) -> bool {
    matches!(adj, Adjustment::HueSaturation { .. } | Adjustment::PhotoFilter { .. } | Adjustment::GradientMap { .. })
}

/// Hue/Saturation, Photo Filter and Gradient Map on a Lab document's stored L, a and b.
pub fn lab_op(adj: &Adjustment, depth: Option<SampleType>) -> Option<super::LabOp<'_>> {
    // The largest a or b the samples hold: 127 at 8 bits, 128 at 16.
    let top = if depth.is_none_or(|d| d == SampleType::U8) { 127.0 } else { 128.0 };
    let store = move |ab: f32| (ab.clamp(-128.0, top) + 128.0) / 255.0;
    let read = |v: f32| v * 255.0 - 128.0;
    Some(match adj {
        Adjustment::HueSaturation { hue, saturation, lightness, colorize: true, .. } => {
            // One a and b for every pixel, in whole units, rounded down (-22.2 is -23 in the
            // photoshop corpus's lab16 hue-saturation-colorize.psd).
            let [a, b] = wheel_colour(hue.rem_euclid(360.0) / 45.0, saturation.abs().min(100.0)).map(f32::floor);
            let l = (lightness / 100.0).clamp(-1.0, 1.0);
            Box::new(move |ch| *ch = [lighten(ch[0], l), store(a), store(b)])
        }
        Adjustment::HueSaturation { hue, saturation, lightness, ranges, .. } => {
            let table = ranges.iter().any(|r| !r.is_neutral()).then(|| hue_range_tables(ranges));
            let (hue, sat, light) = (*hue, saturation / 100.0, (lightness / 100.0).clamp(-1.0, 1.0));
            Box::new(move |ch| {
                ch[0] = lighten(ch[0], light);
                let (p, s) = wheel_position(read(ch[1]), read(ch[2]));
                if s <= 0.0 {
                    return;
                }
                let at = |t: &[f32]| lut(t, p / 8.0);
                let [dh, ds, dl] = table.as_ref().map_or([0.0; 3], |[h, s, l]| [at(h), at(s), at(l)]);
                ch[0] = lighten(ch[0], dl.clamp(-1.0, 1.0));
                let s = (s * hdr_saturation_factor(sat + ds)).min(128.0);
                let [a, b] = wheel_colour(p + (hue + dh) / 45.0, s);
                (ch[1], ch[2]) = (store(a), store(b));
            })
        }
        Adjustment::PhotoFilter { color, density, preserve_luminosity } => {
            let (scale, preserve) = (filter_scale(*color, *density), *preserve_luminosity);
            Box::new(move |ch| {
                let f = filter_lab([ch[0] * 100.0, read(ch[1]), read(ch[2])], scale);
                // Preserve Luminosity keeps the pixel's own L.
                *ch = [if preserve { ch[0] } else { (f[0] / 100.0).clamp(0.0, 1.0) }, store(f[1]), store(f[2])];
            })
        }
        // Driven by L; between two stops the ramp runs straight in L, a and b.
        Adjustment::GradientMap { stops, reverse, native, .. } => {
            let own = |c: [f32; 3]| {
                let l = srgb_to_lab(c);
                [l[0] / 100.0, (l[1] + 128.0) / 255.0, (l[2] + 128.0) / 255.0, 0.0]
            };
            let (ramp, reverse) = (ramp(stops, native.as_ref(), true, own), *reverse);
            Box::new(move |ch| {
                let l = ch[0].clamp(0.0, 1.0);
                *ch = match ramp_at(&ramp, if reverse { 1.0 - l } else { l }) {
                    Some([l, a, b, _]) => [l, a, b],
                    // No stops: the plain lightness.
                    None => [if reverse { 1.0 - l } else { l }, LAB_NEUTRAL, LAB_NEUTRAL],
                };
            })
        }
        _ => return None,
    })
}
