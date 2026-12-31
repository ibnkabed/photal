//! IbnKabed build: what makes a layer look
//! made and not drawn. A `finish` is a named material (satin, card, gold, glass, inset, ...) built from the app's own
//! layer styles: a lit edge, a shaded foot, a soft bevel and a coloured shadow, all from the element's own colours. No
//! model runs, so every colour and place stays exactly as the spec says.

use serde_json::{Value, json};

use super::layout::Rect;
use super::spec::{Fx, Gradient, Kind, Paint, Rgba, Shadow};

pub(super) const FINISHES: &[&str] = &["satin", "card", "tile", "glass", "inset", "gold", "silver", "copper", "neon"];

/// One layer style: the engine command and its parameters, without the layer.
pub(super) type Style = (&'static str, Value);

fn mix(a: Rgba, b: Rgba, t: f64) -> Rgba {
    [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t, 1.0]
}

pub(super) fn hex(c: Rgba) -> String {
    let b = |v: f64| (v * 255.0).round().clamp(0.0, 255.0) as u8;
    format!("#{:02x}{:02x}{:02x}", b(c[0]), b(c[1]), b(c[2]))
}

const WHITE: Rgba = [1.0; 4];
const BLACK: Rgba = [0.0, 0.0, 0.0, 1.0];

/// The lightest and darkest colour an element is painted with.
fn tones(paint: Option<&Paint>) -> (Rgba, Rgba) {
    let light = |c: &Rgba| c[0] * 0.3 + c[1] * 0.59 + c[2] * 0.11;
    match paint {
        None => ([0.8, 0.8, 0.8, 1.0], [0.4, 0.4, 0.4, 1.0]),
        Some(Paint::Solid(c)) => (*c, *c),
        Some(Paint::Gradient(Gradient { stops, .. })) => {
            let mut all: Vec<Rgba> = stops.iter().map(|s| s.1).collect();
            all.sort_by(|a, b| light(a).total_cmp(&light(b)));
            (all.last().copied().unwrap_or(WHITE), all.first().copied().unwrap_or(BLACK))
        }
    }
}

/// The colours of a metal from its lit top down.
fn metal(name: &str) -> Option<[&'static str; 5]> {
    Some(match name {
        "gold" => ["#fff0b8", "#f3cd6d", "#d9a03a", "#b97a22", "#e9bd5c"],
        "silver" => ["#ffffff", "#dfe5ec", "#a9b3c0", "#7d8896", "#ccd4de"],
        "copper" => ["#ffd9c0", "#eba27a", "#c56f45", "#93482a", "#dd9068"],
        _ => return None,
    })
}

/// A metal as the paint of a line: a layer style colours only what is filled, never a shape's own stroke.
pub(super) fn metal_line(name: &str, light: f64) -> Option<Value> {
    let stops: Vec<Value> = [0.0, 0.3, 0.62, 0.86, 1.0].iter().zip(metal(name)?).map(|(t, c)| json!([t, c])).collect();
    Some(json!({"gradient": {"stops": stops, "angle": light - 180.0, "style": "linear"}}))
}

pub(super) fn is_metal(name: &str) -> bool {
    metal(name).is_some()
}

struct Build {
    out: Vec<Style>,
    /// Where the light comes from, in the engine's degrees.
    light: f64,
}

impl Build {
    fn put(&mut self, id: &'static str, v: Value) {
        self.out.push((id, v));
    }

    /// A line of light along the edge that faces it.
    fn rim(&mut self, c: Rgba, width: f64, opacity: f64) {
        let v = json!({"color": hex(c), "opacity": opacity * c[3], "blend": "screen", "angle": self.light, "useGlobalLight": false, "distance": width, "size": width, "choke": 30, "add": true});
        self.put("layer.layerStyle.innerShadow", v);
    }

    /// Shade that gathers at the foot, away from the light.
    fn foot(&mut self, c: Rgba, reach: f64, opacity: f64, blend: &str) {
        let v = json!({"color": hex(c), "opacity": opacity, "blend": blend, "angle": self.light - 180.0, "useGlobalLight": false, "distance": reach * 0.45, "size": reach, "add": true});
        self.put("layer.layerStyle.innerShadow", v);
    }

    fn drop(&mut self, c: Rgba, far: f64, blur: f64, opacity: f64, blend: &str) {
        let v = json!({"color": hex(c), "opacity": opacity, "blend": blend, "angle": self.light, "useGlobalLight": false, "distance": far, "size": blur.min(250.0), "add": true});
        self.put("layer.layerStyle.dropShadow", v);
    }

    fn bevel(&mut self, size: f64, depth: f64, soften: f64, high: (Rgba, f64), low: (Rgba, f64)) {
        let v = json!({"style": "inner", "technique": "smooth", "size": size, "depth": depth, "soften": soften, "angle": self.light, "altitude": 35, "useGlobalLight": false,
                       "highlightColor": hex(high.0), "highlightOpacity": high.1, "shadowColor": hex(low.0), "shadowOpacity": low.1});
        self.put("layer.layerStyle.bevelEmboss", v);
    }

    fn named(&mut self, name: &str, u: f64, paint: Option<&Paint>, own_shadow: bool) {
        let (top, foot) = tones(paint);
        let lit = mix(top, WHITE, 0.6);
        let deep = mix(foot, BLACK, 0.65);
        let fall = mix(foot, BLACK, 0.88);
        match name {
            "satin" => {
                self.rim(lit, 3.2 * u, 90.0);
                self.foot(deep, 34.0 * u, 38.0, "multiply");
                self.bevel(9.0 * u, 60.0, 5.0 * u, (lit, 40.0), (deep, 34.0));
                if !own_shadow {
                    self.drop(fall, 9.0 * u, 28.0 * u, 48.0, "multiply");
                }
            }
            "card" => {
                self.rim(WHITE, 3.0 * u, 100.0);
                self.bevel(5.0 * u, 45.0, 3.0 * u, (WHITE, 55.0), (mix(foot, BLACK, 0.5), 20.0));
                if !own_shadow {
                    self.drop(BLACK, 8.0 * u, 26.0 * u, 42.0, "multiply");
                }
            }
            "tile" => {
                self.rim(mix(top, WHITE, 0.45), 2.4 * u, 55.0);
                self.foot(deep, 60.0 * u, 30.0, "multiply");
                if !own_shadow {
                    self.drop(BLACK, 14.0 * u, 40.0 * u, 45.0, "multiply");
                }
            }
            "glass" => {
                self.rim(WHITE, 3.0 * u, 95.0);
                self.foot(lit, 30.0 * u, 45.0, "screen");
                self.put("layer.layerStyle.innerGlow", json!({"color": "#ffffff", "opacity": 30, "blend": "screen", "size": 22.0 * u, "source": "edge"}));
                if !own_shadow {
                    self.drop(fall, 10.0 * u, 30.0 * u, 35.0, "multiply");
                }
            }
            "inset" => {
                self.put(
                    "layer.layerStyle.innerShadow",
                    json!({"color": hex(mix(foot, BLACK, 0.72)), "opacity": 62, "blend": "multiply", "angle": self.light, "useGlobalLight": false, "distance": 6.0 * u, "size": 13.0 * u, "add": true}),
                );
                if !own_shadow {
                    self.drop(mix(top, WHITE, 0.5), 2.2 * u, 2.2 * u, 55.0, "screen");
                }
            }
            "neon" => {
                self.put("layer.layerStyle.innerGlow", json!({"color": hex(lit), "opacity": 85, "blend": "screen", "size": 10.0 * u, "source": "center"}));
                if !own_shadow {
                    self.put("layer.layerStyle.outerGlow", json!({"color": hex(top), "opacity": 80, "blend": "screen", "size": 46.0 * u, "spread": 4}));
                }
            }
            _ => {
                let Some(m) = metal(name) else { return };
                let stops: Vec<Value> = [0.0, 0.3, 0.62, 0.86, 1.0].iter().zip(m).map(|(t, c)| json!([t, c])).collect();
                // The engine's gradient runs along its angle, so from the light it is turned round.
                self.put(
                    "layer.layerStyle.gradientOverlay",
                    json!({"stops": stops, "angle": self.light - 180.0, "style": "linear", "blend": "normal", "opacity": 100}),
                );
                let c = |i: usize| super::spec::hex(m[i]).unwrap_or(WHITE);
                self.rim(c(0), 2.4 * u, 90.0);
                self.bevel(10.0 * u, 90.0, 3.0 * u, (c(0), 75.0), (mix(c(3), BLACK, 0.5), 50.0));
                if !own_shadow {
                    self.drop(BLACK, 7.0 * u, 11.0 * u, 58.0, "multiply");
                }
            }
        }
    }
}

/// The scale of an element's finish: a small or thin thing takes a smaller edge than a large one.
fn unit(short: f64, rect: Rect, thickness: Option<f64>) -> f64 {
    let thick = thickness.unwrap_or_else(|| rect.w.min(rect.h));
    (short / 1024.0) * (thick / (short * 0.12)).clamp(0.18, 1.0).sqrt()
}

/// The layer styles of one element, in the order they are put on.
pub(super) fn styles(fx: &Fx, kind: &Kind, shadow: bool, stroke: Option<(Rgba, f64)>, rect: Rect, short: f64, light: f64) -> Vec<Style> {
    let line;
    let (paint, thickness) = match kind {
        Kind::Shape(s) if s.fill.is_none() => {
            line = stroke.map(|(c, _)| Paint::Solid(c));
            (line.as_ref(), stroke.map(|(_, w)| w))
        }
        Kind::Shape(s) => (s.fill.as_ref(), None),
        Kind::Group(g) => (g.fill.as_ref(), None),
        Kind::Text(t) => (Some(&t.fill), Some(rect.h * 0.2)),
        Kind::Picture(p) => {
            line = p.tint.map(Paint::Solid);
            (line.as_ref(), None)
        }
    };
    let mut b = Build { out: Vec::new(), light };
    if let Some((name, depth)) = &fx.finish {
        b.named(name, unit(short, rect, thickness) * depth, paint, shadow || fx.no_shadow);
    }
    if let Some((c, width)) = &fx.rim {
        b.rim(*c, *width, 100.0);
    }
    if let Some(s) = &fx.inner_shadow {
        let (far, angle) = from(s, light);
        b.put(
            "layer.layerStyle.innerShadow",
            json!({"color": hex(s.color), "opacity": s.opacity * s.color[3], "blend": "normal", "angle": angle, "useGlobalLight": false, "distance": far, "choke": s.spread, "size": s.blur.min(250.0), "add": true}),
        );
    }
    if let Some(g) = &fx.inner_glow {
        b.put(
            "layer.layerStyle.innerGlow",
            json!({"color": hex(g.color), "opacity": g.opacity * g.color[3], "blend": "normal", "size": g.blur.min(250.0), "choke": g.spread, "source": "edge"}),
        );
    }
    if let Some(g) = &fx.glow {
        b.put(
            "layer.layerStyle.outerGlow",
            json!({"color": hex(g.color), "opacity": g.opacity * g.color[3], "blend": "normal", "size": g.blur.min(250.0), "spread": g.spread}),
        );
    }
    if let Some(v) = &fx.bevel {
        b.bevel(v.size, v.depth, v.soften, (v.highlight, v.highlight[3] * 100.0), (v.shade, v.shade[3] * 100.0));
    }
    b.out
}

/// A shadow's distance, and the angle its light comes from.
pub(super) fn from(s: &Shadow, still: f64) -> (f64, f64) {
    let far = s.x.hypot(s.y);
    (far, if far > 0.0 { s.y.atan2(-s.x).to_degrees() } else { still })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_finish_takes_its_colours_from_the_element_and_metals_bring_their_own() {
        let blue = Paint::Solid([0.1, 0.3, 0.9, 1.0]);
        for name in FINISHES {
            let mut b = Build { out: Vec::new(), light: 90.0 };
            b.named(name, 1.0, Some(&blue), false);
            assert!(!b.out.is_empty(), "{name} does nothing");
            assert_eq!(b.out.iter().any(|(id, _)| id.ends_with("gradientOverlay")), is_metal(name), "{name}");
            let mut quiet = Build { out: Vec::new(), light: 90.0 };
            quiet.named(name, 1.0, Some(&blue), true);
            assert!(!quiet.out.iter().any(|(id, _)| id.ends_with("dropShadow") || id.ends_with("outerGlow")), "{name}: the element's own shadow wins");
        }
    }

    #[test]
    fn a_thin_line_takes_a_smaller_edge() {
        let big = unit(1024.0, Rect::new(0.0, 0.0, 600.0, 500.0), None);
        let line = unit(1024.0, Rect::new(0.0, 0.0, 600.0, 500.0), Some(12.0));
        assert!((big - 1.0).abs() < 1e-9 && line < 0.45 && line > 0.1, "{big} {line}");
    }
}
