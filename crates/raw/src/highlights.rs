//! Highlight recovery (IbnKabed build). A white-balanced sensor clips its channels at different
//! levels: green first, red and blue up to a stop or more above it. The default rendering cuts all
//! three at green's level, which is white. When Exposure or Highlights brings that range down, the
//! detail the other channels still hold is kept, and a clipped channel is put back to the level
//! of the ones that are not, so the recovered area turns to a neutral tone instead of magenta. As
//! in Camera Raw, it needs no setting of its own.

use crate::develop::DevelopOptions;
use crate::par;
use crate::sensor::Sensor;

/// How far below its clipping level a channel starts to count as clipped.
const KNEE: f32 = 0.95;

/// How far above white the balanced channels of `s` reach (1: nothing to recover, or not asked for).
pub(crate) fn headroom(s: &Sensor, opts: &DevelopOptions, mult: &[f32; 3]) -> f32 {
    if !wanted(s, opts) {
        return 1.0;
    }
    let most = mult.iter().copied().fold(1.0, f32::max);
    if most.is_finite() && most > 1.01 { most } else { 1.0 }
}

/// Settings that bring the range above white into view. Lens-shading gain maps raise samples by an
/// amount that differs from place to place, so a clipped one is not told by its level: left out.
pub(crate) fn wanted(s: &Sensor, opts: &DevelopOptions) -> bool {
    (opts.exposure < 0.0 || opts.tone.highlights < 0.0) && !s.is_monochrome() && s.gain_maps.is_empty()
}

/// Puts back the clipped channels of `rgb`, demosaiced from samples divided by `headroom`;
/// `mult` are the channels' clipping levels. The result is in the usual scale (1: white) and goes
/// up to `headroom`.
pub(crate) fn reconstruct(rgb: &mut [f32], chunk: usize, mult: &[f32; 3], headroom: f32) {
    par::chunks_mut(rgb, chunk, |_, rows| {
        for p in rows.as_chunks_mut::<3>().0 {
            *p = pixel(p.map(|v| v * headroom), mult, headroom);
        }
    });
}

fn pixel(p: [f32; 3], mult: &[f32; 3], headroom: f32) -> [f32; 3] {
    // 0: whole, 1: at its clipping level.
    let clipped = [0, 1, 2].map(|k| {
        let t = ((p[k] / mult[k] - KNEE) / (1.0 - KNEE)).clamp(0.0, 1.0);
        t * t * (3.0 - 2.0 * t)
    });
    if clipped == [0.0; 3] {
        return p;
    }
    // The level the whole channels agree on; the brightest there is when none is left.
    let (mut sum, mut weight) = (headroom * 0.01, 0.01);
    for k in 0..3 {
        sum += p[k] * (1.0 - clipped[k]);
        weight += 1.0 - clipped[k];
    }
    let level = sum / weight;
    [0, 1, 2].map(|k| p[k] + clipped[k] * (level - p[k]).max(0.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    const MULT: [f32; 3] = [2.0, 1.0, 1.5];

    #[test]
    fn a_clipped_channel_takes_the_level_of_the_others() {
        assert_eq!(pixel([0.5, 0.4, 0.3], &MULT, 2.0), [0.5, 0.4, 0.3], "nothing clipped, nothing changed");
        let p = pixel([1.4, 1.0, 1.4], &MULT, 2.0);
        assert!((p[1] - 1.4).abs() < 0.01 && p[0] == 1.4, "green follows red and blue: {p:?}");
        let p = pixel([2.0, 1.0, 1.5], &MULT, 2.0);
        assert!(p.iter().all(|v| (v - 2.0).abs() < 1e-5), "all three clipped: neutral, the brightest: {p:?}");
        let p = pixel([0.6, 1.0, 0.5], &MULT, 2.0);
        assert_eq!(p[1], 1.0, "a green light stays green");
    }

    /// A grey ramp through the clipping levels stays neutral and never falls.
    #[test]
    fn a_grey_ramp_stays_grey_and_rising() {
        let mut last = 0.0;
        for i in 0..=400 {
            let v = i as f32 / 200.0;
            let p = pixel(MULT.map(|m| v.min(m)), &MULT, 2.0);
            let (lo, hi) = (p.iter().copied().fold(9.0, f32::min), p.iter().copied().fold(0.0, f32::max));
            assert!(hi - lo < 0.06, "{v}: {p:?}");
            assert!(hi + 1e-5 >= last, "{v}: {hi} after {last}");
            last = hi;
        }
        assert!((last - 2.0).abs() < 1e-5);
    }
}
