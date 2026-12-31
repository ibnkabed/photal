//! IbnKabed build: Edit › Sky Replacement (`edit.skyReplacement`).
//!
//! The sky of the visible image is found the way Select › Sky finds it, and a group «Sky
//! Replacement Group» goes on top of the document, as in Photoshop: the new sky masked to the old
//! one's place, a colour layer that tints the foreground towards it and an exposure adjustment
//! that follows its brightness, both masked to the foreground. Nothing underneath changes, and
//! every part stays editable. The new sky is one of the drawn ones ([`Sky`]) or a picture file.

use photal_algo::matting::{RefineParams, refine_surface};
use photal_algo::segment::sky::{SkyParams, refine_sky_edge, select_sky};
use photal_algo::segment::{RgbImage, Sampler};
use photal_algo::selection::{SelectionMode, combine_region};
use photal_color::{BlendMode, Color, ColorMode, PixelFormat, SampleType};
use photal_doc::{Adjustment, Document, Fill, Layer, LayerContent, LayerMask};
use photal_geom::Rect;
use photal_raster::Surface;
use serde_json::{Value, json};

use crate::commands::CommandSpec;
use crate::{EngineError, Result, Session};

const CMD: &str = "edit.skyReplacement";
/// Rows written at once, so a large canvas is never held whole as floats.
const STRIP: i32 = 128;
/// Longest side of the copy the average colours are measured on.
const MEASURE_SIDE: usize = 512;

struct Composite<'a>(&'a Document);

impl Sampler for Composite<'_> {
    fn rgba(&self, r: Rect) -> Vec<[f32; 4]> {
        photal_compose::render(self.0, r).into_px()
    }
}

/// The drawn skies, each as colours from the top of the canvas down to the horizon.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Sky {
    Blue,
    Sunset,
    Dusk,
    Overcast,
}

impl Sky {
    fn stops(self) -> [[f32; 3]; 4] {
        match self {
            Sky::Blue => [[0.16, 0.38, 0.72], [0.30, 0.55, 0.85], [0.55, 0.75, 0.93], [0.82, 0.91, 0.97]],
            Sky::Sunset => [[0.20, 0.24, 0.45], [0.55, 0.36, 0.50], [0.93, 0.52, 0.36], [0.99, 0.80, 0.50]],
            Sky::Dusk => [[0.05, 0.07, 0.20], [0.12, 0.16, 0.36], [0.33, 0.29, 0.50], [0.68, 0.48, 0.55]],
            Sky::Overcast => [[0.52, 0.56, 0.61], [0.63, 0.67, 0.71], [0.74, 0.77, 0.80], [0.84, 0.86, 0.88]],
        }
    }

    /// The colour `t` of the way (0–1) from the top to the horizon.
    fn at(self, t: f32) -> [f32; 3] {
        let stops = self.stops();
        let v = t.clamp(0.0, 1.0) * (stops.len() - 1) as f32;
        let i = (v as usize).min(stops.len() - 2);
        let k = v - i as f32;
        let (a, b) = (stops.get(i).copied().unwrap_or_default(), stops.get(i + 1).copied().unwrap_or_default());
        [0, 1, 2].map(|c| a[c] + (b[c] - a[c]) * k)
    }
}

struct Params {
    shift_edge: f32,
    fade_edge: f32,
    brightness: f32,
    temperature: f32,
    scale: f64,
    flip: bool,
    lighting: f32,
    color: f32,
}

fn number(p: &Value, key: &str, default: f64, lo: f64, hi: f64) -> Result<f64> {
    match p.get(key) {
        None | Some(Value::Null) => Ok(default),
        Some(v) => v
            .as_f64()
            .filter(|n| (lo..=hi).contains(n))
            .ok_or_else(|| EngineError::BadParams { cmd: CMD.into(), msg: format!("`{key}` must be a number {lo}..{hi}") }),
    }
}

impl Params {
    fn new(p: &Value) -> Result<Params> {
        Ok(Params {
            shift_edge: number(p, "shiftEdge", 0.0, -100.0, 100.0)? as f32,
            fade_edge: number(p, "fadeEdge", 50.0, 0.0, 100.0)? as f32,
            brightness: number(p, "brightness", 0.0, -100.0, 100.0)? as f32 / 100.0,
            temperature: number(p, "temperature", 0.0, -100.0, 100.0)? as f32 / 100.0,
            scale: number(p, "scale", 100.0, 100.0, 400.0)? / 100.0,
            flip: p.get("flip").and_then(Value::as_bool).unwrap_or(false),
            lighting: number(p, "foregroundLighting", 50.0, 0.0, 100.0)? as f32 / 100.0,
            color: number(p, "colorAdjustment", 50.0, 0.0, 100.0)? as f32 / 100.0,
        })
    }

    /// Brightness and Temperature on one sky colour.
    fn tone(&self, c: [f32; 3]) -> [f32; 3] {
        let gain = 1.0 + self.brightness * 0.5;
        let warm = self.temperature * 0.2;
        [c[0] * gain * (1.0 + warm), c[1] * gain, c[2] * gain * (1.0 - warm)].map(|v| v.clamp(0.0, 1.0))
    }
}

/// The old sky's place on the canvas: its coverage and the box it fills.
fn sky_mask(doc: &Document, p: &Params) -> Result<(Surface, Rect)> {
    let canvas = doc.bounds();
    let none = || EngineError::Other("no sky was found in the image".into());
    let mut region = select_sky(&Composite(doc), canvas, SkyParams { threshold: 50.0, softness: p.fade_edge }).ok_or_else(none)?;
    refine_sky_edge(&Composite(doc), canvas, &mut region);
    let sel = combine_region(None, Some(&region), SelectionMode::Replace).ok_or_else(none)?;
    let feather = p.fade_edge / 100.0 * (canvas.width().max(canvas.height()) as f32 / 400.0).max(1.0);
    let refine = RefineParams { feather, shift_edge: p.shift_edge, ..RefineParams::default() };
    let mask = refine_surface(&Composite(doc), &sel, canvas, &refine, None).map_err(|e| EngineError::Other(e.to_string()))?.ok_or_else(none)?;
    let bounds = mask.content_bounds().intersect(&canvas);
    if bounds.is_empty() { Err(none()) } else { Ok((mask, bounds)) }
}

/// A picture file as pixels of the document's format and colours, covering `area` (`scale` times),
/// centred across it and from its top.
fn picture(s: &Session, path: &str, doc: &Document, area: Rect, p: &Params) -> Result<Surface> {
    let bytes = std::fs::read(path).map_err(|e| EngineError::Other(format!("could not read {path}: {e}")))?;
    let name = path.rsplit(['/', '\\']).next().unwrap_or(path);
    let mut sky = crate::cmd::file_cmds::import(name, &bytes)?;
    let settings = &s.color.settings;
    crate::cmd::color_cmds::convert_document(&mut sky, &crate::cmd::color_cmds::document_profile(doc), settings.intent(), settings.bpc)?;
    let fmt = doc.pixel_format();
    let flat = photal_compose::flatten_to_surface(&sky, PixelFormat::new(fmt.mode, fmt.sample, true), None);
    let (w, h) = (f64::from(sky.size.width.max(1)), f64::from(sky.size.height.max(1)));
    let k = (f64::from(area.width()) / w).max(f64::from(area.height()) / h) * p.scale;
    let sized = photal_algo::resample::resize_surface_in_canvas(&flat, k, k, photal_algo::resample::Resample::Bicubic, sky.bounds());
    let (sw, sh) = ((w * k).round() as i32, (h * k).round() as i32);
    // Centred both ways when enlarged past the place it fills.
    let (dx, dy) = (area.x0 - (sw - area.width() as i32) / 2, area.y0 - (sh - area.height() as i32) / 2);
    fill(doc, area, |row| {
        let from = Rect::new(row.x0 - dx, row.y0 - dy, row.x1 - dx, row.y1 - dy);
        let from = if p.flip { Rect::new(sw - from.x1, from.y0, sw - from.x0, from.y1) } else { from };
        let px = sized.read_region(from);
        let width = row.width() as usize;
        let mut out = Vec::with_capacity(px.len());
        for line in px.chunks_exact(width * 4) {
            for x in 0..width {
                let at = if p.flip { width - 1 - x } else { x } * 4;
                let c = line.get(at..at + 4).unwrap_or(&[0.0; 4]);
                let t = p.tone([c[0], c[1], c[2]]);
                out.extend([t[0], t[1], t[2], c[3]]);
            }
        }
        out
    })
}

/// Pixels over `area`, made strip by strip (RGBA).
fn fill(doc: &Document, area: Rect, strip: impl Fn(Rect) -> Vec<f32>) -> Result<Surface> {
    let fmt = doc.pixel_format();
    let mut out = Surface::new(PixelFormat::new(fmt.mode, fmt.sample, true));
    let mut y = area.y0;
    while y < area.y1 {
        let row = Rect::new(area.x0, y, area.x1, (y + STRIP).min(area.y1));
        out.try_write_region(row, &strip(row)).map_err(|e| EngineError::Other(format!("not enough memory for the new sky ({e})")))?;
        y = row.y1;
    }
    Ok(out)
}

fn drawn(doc: &Document, sky: Sky, area: Rect, p: &Params) -> Result<Surface> {
    let height = (f64::from(area.height()) * p.scale).max(1.0) as f32;
    fill(doc, area, |row| {
        (row.y0..row.y1)
            .flat_map(|y| {
                let c = p.tone(sky.at(((y - area.y0) as f32 + 0.5) / height));
                std::iter::repeat_n([c[0], c[1], c[2], 1.0], row.width() as usize).flatten()
            })
            .collect()
    })
}

/// The coverage left over by `mask`: the foreground.
fn foreground(mask: &Surface, canvas: Rect) -> Result<Surface> {
    let mut out = Surface::new(PixelFormat::GRAY8);
    let mut y = canvas.y0;
    while y < canvas.y1 {
        let row = Rect::new(canvas.x0, y, canvas.x1, (y + STRIP).min(canvas.y1));
        let left: Vec<f32> = mask.read_region(row).iter().map(|v| 1.0 - v).collect();
        out.try_write_region(row, &left).map_err(|e| EngineError::Other(format!("not enough memory for the foreground's mask ({e})")))?;
        y = row.y1;
    }
    Ok(out)
}

/// The mean colour of `img` (`canvas` reduced by `step`) under `mask`.
fn mean(img: &RgbImage, mask: &Surface, canvas: Rect, step: usize) -> [f32; 3] {
    let (mut sum, mut weight) = ([0.0f32; 3], 0.0f32);
    for y in 0..img.h {
        for x in 0..img.w {
            let at = |v: usize, o: i32, end: i32| (o + (v * step + step / 2) as i32).min(end - 1);
            let m = mask.sample_channel(at(x, canvas.x0, canvas.x1), at(y, canvas.y0, canvas.y1), 0);
            weight += m;
            for (t, c) in sum.iter_mut().zip(img.at(x, y)) {
                *t += c * m;
            }
        }
    }
    sum.map(|v| if weight > 0.0 { v / weight } else { 0.5 })
}

fn luma(c: [f32; 3]) -> f32 {
    c[0] * 0.299 + c[1] * 0.587 + c[2] * 0.114
}

struct Pixels<'a>(&'a Surface);

impl Sampler for Pixels<'_> {
    fn rgba(&self, r: Rect) -> Vec<[f32; 4]> {
        self.0.read_region(r).as_chunks::<4>().0.to_vec()
    }
}

fn enabled(s: &Session) -> std::result::Result<(), String> {
    let d = s.active().ok_or("no document open")?;
    if d.doc.mode != ColorMode::Rgb {
        return Err("Sky Replacement needs an RGB document".into());
    }
    if d.doc.depth == SampleType::F32 {
        return Err("Sky Replacement needs 8 or 16 bits per channel".into());
    }
    Ok(())
}

fn masked(mut layer: Layer, mask: &Surface, doc: &Document) -> Result<Layer> {
    layer.mask = Some(crate::commands::mask_at_depth(LayerMask { surface: mask.clone(), ..LayerMask::reveal_all() }, doc.depth)?);
    Ok(layer)
}

fn run(s: &mut Session, p: &Value) -> Result<Value> {
    enabled(s).map_err(EngineError::Other)?;
    let params = Params::new(p)?;
    let path = p.get("path").and_then(Value::as_str).filter(|v| !v.is_empty());
    let name = p.get("sky").and_then(Value::as_str).unwrap_or(if path.is_some() { "picture" } else { "blue" });
    let sky = match name {
        "blue" => Some(Sky::Blue),
        "sunset" => Some(Sky::Sunset),
        "dusk" => Some(Sky::Dusk),
        "overcast" => Some(Sky::Overcast),
        "picture" => None,
        other => return Err(EngineError::BadParams { cmd: CMD.into(), msg: format!("`sky` is blue, sunset, dusk, overcast or picture, not `{other}`") }),
    };
    let doc = s.active().ok_or(EngineError::NoDocument)?.doc.clone();
    let canvas = doc.bounds();
    let (mask, area) = sky_mask(&doc, &params)?;
    let pixels = match (sky, path) {
        (Some(sky), _) => drawn(&doc, sky, area, &params)?,
        (None, Some(path)) => picture(s, path, &doc, area, &params)?,
        (None, None) => return Err(EngineError::Other("choose the sky's picture first".into())),
    };
    let step = (canvas.width().max(canvas.height()) as usize).div_ceil(MEASURE_SIDE).max(1);
    let old = mean(&Composite(&doc).rgb_scaled(canvas, step), &mask, canvas, step);
    let new = mean(&Pixels(&pixels).rgb_scaled(canvas, step), &mask, canvas, step);
    let rest = foreground(&mask, canvas)?;
    // The foreground follows the sky by up to one stop.
    let exposure = ((luma(new).max(0.02) / luma(old).max(0.02)).log2() * params.lighting).clamp(-1.0, 1.0);
    let lighting = Layer::new("Foreground Lighting", LayerContent::Adjustment(Adjustment::Exposure { exposure, offset: 0.0, gamma: 1.0 }));
    let mut color = Layer::new("Foreground Color", LayerContent::Fill(Fill::Solid(Color::rgb(new[0], new[1], new[2]))));
    color.blend = BlendMode::Color;
    color.opacity = params.color * 0.3;
    let children = vec![masked(lighting, &rest, &doc)?, masked(color, &rest, &doc)?, masked(Layer::new("Sky", LayerContent::Raster(pixels)), &mask, &doc)?];
    let group = Layer::group("Sky Replacement Group", children);
    let id = group.id;
    s.edit("Sky Replacement", |doc, active| {
        let top = doc.layers.last().map(|l| l.id);
        let id = crate::layer_place::insert_new(doc, top, group, crate::layer_place::Place::Above);
        *active = Some(id);
        Ok(())
    })?;
    Ok(json!({"group": id.0, "bounds": [area.x0, area.y0, area.width(), area.height()], "exposure": exposure}))
}

pub fn specs() -> Vec<CommandSpec> {
    vec![CommandSpec {
        id: CMD,
        label: "Sky Replacement…",
        menu: &["Edit"],
        shortcut: None,
        params: r##"{"sky":"blue|sunset|dusk|overcast|picture"="blue","path":str? (the picture),"shiftEdge":-100..100=0,"fadeEdge":0..100=50,"brightness":-100..100=0,"temperature":-100..100=0,"scale":100..400=100,"flip":bool=false,"foregroundLighting":0..100=50,"colorAdjustment":0..100=50} → {"group","bounds","exposure"} (IbnKabed build: a group on top with the new sky masked to the old one's place and two layers that match the foreground to it)"##,
        enabled,
        run,
        journal: true,
    }]
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A 200 × 120 landscape: a pale sky over dark, textured ground from row 70.
    fn landscape(depth: u64) -> Session {
        let mut s = Session::new();
        s.execute("file.new", json!({"width": 200, "height": 120, "depth": depth})).unwrap();
        s.edit("paint", |doc, active| {
            let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
            let n = surf.channels();
            for y in 0..120 {
                for x in 0..200 {
                    let t = y as f32 / 70.0;
                    let grain = (((x * 7919 + y * 104_729) % 97) as f32 / 97.0 - 0.5) * 0.2;
                    let c = if y < 70 { [0.35 + 0.3 * t, 0.55 + 0.25 * t, 0.9] } else { [0.3 + grain, 0.28 + grain, 0.14] };
                    let mut px = vec![1.0f32; n];
                    px[..3].copy_from_slice(&c);
                    surf.write_pixel(x, y, &px);
                }
            }
            Ok(())
        })
        .unwrap();
        s
    }

    fn at(s: &Session, x: i32, y: i32) -> [f32; 4] {
        photal_compose::render(&s.active().unwrap().doc, Rect::from_xywh(x, y, 1, 1)).into_px()[0]
    }

    #[test]
    fn a_sunset_replaces_the_sky_in_one_editable_group() {
        for depth in [8, 16] {
            let mut s = landscape(depth);
            let (sky, ground) = (at(&s, 100, 20), at(&s, 100, 100));
            let steps = s.active().unwrap().history.past_len();
            s.execute(CMD, json!({"sky": "sunset", "foregroundLighting": 0, "colorAdjustment": 0})).unwrap();
            let d = s.active().unwrap();
            assert_eq!(d.history.past_len(), steps + 1);
            let group = d.doc.layers.last().unwrap();
            let names: Vec<&str> = group.children().unwrap().iter().map(|l| l.name.as_str()).collect();
            assert_eq!(names, ["Foreground Lighting", "Foreground Color", "Sky"]);
            let (after, below) = (at(&s, 100, 20), at(&s, 100, 100));
            assert!(after[0] > after[2] - 0.2 && (after[2] - sky[2]).abs() > 0.2, "{depth}: {sky:?} → {after:?}");
            assert!(ground.iter().zip(&below).all(|(a, b)| (a - b).abs() < 0.01), "{depth}: the ground stays: {ground:?} → {below:?}");
            s.execute("edit.undo", json!({})).unwrap();
            assert_eq!(at(&s, 100, 20), sky);
        }
    }

    /// The old sky leaves no rim along a ragged ridge: right above it the new one covers.
    #[test]
    fn a_ragged_ridge_keeps_no_rim_of_the_old_sky() {
        let ridge = |x: i32| 300 + (x * 37 % 23) - (x / 9 % 7) * 4;
        let mut s = Session::new();
        s.execute("file.new", json!({"width": 900, "height": 600})).unwrap();
        s.edit("paint", |doc, active| {
            let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
            let n = surf.channels();
            for (x, y) in (0..600).flat_map(|y| (0..900).map(move |x| (x, y))) {
                let grain = ((x * 7919 + y * 104_729) % 97) as f32 / 970.0;
                let c = if y < ridge(x) { [0.62, 0.76, 0.88] } else { [0.2 + grain, 0.28 + grain, 0.15] };
                let mut px = vec![1.0f32; n];
                px[..3].copy_from_slice(&c);
                surf.write_pixel(x, y, &px);
            }
            Ok(())
        })
        .unwrap();
        s.execute(CMD, json!({"sky": "sunset", "foregroundLighting": 0, "colorAdjustment": 0})).unwrap();
        // The sunset near the horizon is far warmer than the old sky's blue 0.88.
        let blue = |dy: i32| (20..880).step_by(7).map(|x| at(&s, x, ridge(x) + dy)[2]).sum::<f32>() / 123.0;
        assert!(blue(-3) < 0.6, "above the ridge: {}", blue(-3));
        assert!(blue(4) < 0.3, "the ground stays: {}", blue(4));
    }

    #[test]
    fn the_foreground_follows_a_darker_sky() {
        let mut s = landscape(8);
        let before = at(&s, 100, 100);
        let r = s.execute(CMD, json!({"sky": "dusk", "foregroundLighting": 100})).unwrap();
        assert!(r["exposure"].as_f64().unwrap() < -0.5, "{r}");
        assert!(luma([before[0], before[1], before[2]]) > luma([at(&s, 100, 100)[0], at(&s, 100, 100)[1], at(&s, 100, 100)[2]]) + 0.03);
    }

    #[test]
    fn a_picture_covers_the_sky_and_flips() {
        // Left half red, right half blue, 40 × 20.
        let px: Vec<u8> = (0..800).flat_map(|i| if i % 40 < 20 { [255, 0, 0, 255] } else { [0, 0, 255, 255] }).collect();
        let img = photal_codecs::Image::from_u8(40, 20, photal_codecs::ChannelLayout::Rgba, px).unwrap();
        let file = std::env::temp_dir().join(format!("photal-sky-{}.png", std::process::id()));
        std::fs::write(&file, photal_codecs::encode(&img, photal_codecs::Format::Png, &photal_codecs::EncodeOptions::default()).unwrap()).unwrap();
        let path = file.to_string_lossy().to_string();
        for (flip, left_is_red) in [(false, true), (true, false)] {
            let mut s = landscape(8);
            s.execute(CMD, json!({"sky": "picture", "path": path, "flip": flip, "foregroundLighting": 0, "colorAdjustment": 0})).unwrap();
            let (l, r) = (at(&s, 20, 15), at(&s, 180, 15));
            assert_eq!(l[0] > 0.8 && r[2] > 0.8, left_is_red, "flip {flip}: {l:?} {r:?}");
            assert!(at(&s, 100, 100)[0] < 0.5, "the ground stays");
        }
        std::fs::remove_file(&file).unwrap();
        let mut s = landscape(8);
        assert!(s.execute(CMD, json!({"sky": "picture"})).is_err(), "no picture chosen");
    }

    #[test]
    fn what_it_cannot_do_is_refused() {
        let mut s = Session::new();
        s.execute("file.new", json!({"width": 60, "height": 60, "background": "black"})).unwrap();
        assert!(s.execute(CMD, json!({})).is_err(), "no sky");
        let mut s = landscape(8);
        assert!(s.execute(CMD, json!({"sky": "green"})).is_err());
        assert!(s.execute(CMD, json!({"scale": 20})).is_err());
        s.execute("image.mode.cmyk", json!({})).unwrap();
        assert!(s.execute(CMD, json!({})).is_err(), "CMYK");
    }
}
