//! IbnKabed build: free models that run on the user's own machine through ONNX Runtime. BiRefNet_lite (MIT) cuts a subject
//! out, LaMa (Apache-2.0) fills and expands, SAM 2.1 tiny (Apache-2.0) outlines the thing in a box, and Real-ESRGAN
//! (BSD-3-Clause) enlarges. None ships with the program: [`crate::ibnkabed_models`] fetches one when the user allows it.

use std::path::{Path, PathBuf};

use base64::Engine as _;
use image::imageops::{self, FilterType};
use image::{DynamicImage, GrayImage, Luma, Rgba, RgbaImage};
use ort::session::Session;
use ort::session::builder::AutoDevicePolicy;
use ort::value::Tensor;
use serde_json::{Value, json};

use crate::error::{CliError, Result};
use crate::ibnkabed_models::model;
use crate::ibnkabed_pixels as px;

const CUT: &str = "birefnet-lite.onnx";
const FILL: &str = "lama.onnx";
const SAM_ENCODER: &str = "vision_encoder.onnx";
const SAM_DECODER: &str = "prompt_encoder_mask_decoder.onnx";
const UPSCALE_X2: &str = "realesrgan-x2.onnx";
const UPSCALE_X4: &str = "realesrgan-x4.onnx";
const CUT_SIDE: u32 = 1024;
const FILL_SIDE: u32 = 512;
const SAM_SIDE: u32 = 1024;
const MEAN: [f32; 3] = [0.485, 0.456, 0.406];
const STD: [f32; 3] = [0.229, 0.224, 0.225];

fn err(e: impl std::fmt::Display) -> CliError {
    CliError::Other(format!("local model: {e}"))
}

/// ONNX Runtime allows one environment per process: built once and shared by every session.
static ENV: std::sync::OnceLock<std::result::Result<ort::environment::Environment, String>> = std::sync::OnceLock::new();

/// A session on the processor, which gives every machine the same answer.
fn session(path: &Path) -> Result<Session> {
    let env = ENV.get_or_init(|| ort::init().with_name("photal").build().map_err(|e| e.to_string())).as_ref().map_err(err)?;
    let mut builder = Session::builder(env).map_err(err)?;
    // On a Mac, ONNX Runtime takes Core ML by itself, which refuses SAM's empty box input.
    if cfg!(target_os = "macos") {
        builder = builder.with_auto_device(AutoDevicePolicy::PreferCPU).map_err(err)?;
    }
    builder.commit_from_file(path).map_err(err)
}

/// A session on the graphics card through DirectML, or `None` where there is none. `PHOTAL_MODEL_DEVICE=cpu` never asks
/// for it.
#[cfg(windows)]
fn on_card(path: &Path) -> Option<Session> {
    if std::env::var("PHOTAL_MODEL_DEVICE").is_ok_and(|v| v == "cpu") {
        return None;
    }
    let env = ENV.get_or_init(|| ort::init().with_name("photal").build().map_err(|e| e.to_string())).as_ref().ok()?;
    let card = ort::ep::DirectML::default().build().error_on_failure();
    Session::builder(env).ok()?.with_execution_providers([card]).ok()?.commit_from_file(path).ok()
}

#[cfg(not(windows))]
fn on_card(_path: &Path) -> Option<Session> {
    None
}

/// Planar RGB floats, 0..1, optionally normalised with ImageNet's mean and spread.
fn planar(img: &RgbaImage, normalise: bool) -> Vec<f32> {
    let (w, h) = img.dimensions();
    let n = (w * h) as usize;
    let mut out = vec![0.0f32; n * 3];
    for (i, p) in img.pixels().enumerate() {
        for c in 0..3 {
            let v = f32::from(p.0[c]) / 255.0;
            out[c * n + i] = if normalise { (v - MEAN[c]) / STD[c] } else { v };
        }
    }
    out
}

fn gray(w: u32, h: u32, values: &[f32]) -> GrayImage {
    GrayImage::from_fn(w, h, |x, y| Luma([(values[(y * w + x) as usize].clamp(0.0, 1.0) * 255.0).round() as u8]))
}

/// The subject's soft matte (0..255) at the picture's size, from BiRefNet_lite.
pub(crate) fn cut(img: &RgbaImage) -> Result<GrayImage> {
    let mut s = session(&model(CUT)?)?;
    let small = imageops::resize(img, CUT_SIDE, CUT_SIDE, FilterType::Triangle);
    let side = CUT_SIDE as usize;
    let input = Tensor::from_array(([1usize, 3, side, side], planar(&small, true))).map_err(err)?;
    let out = s.run(ort::inputs![input]).map_err(err)?;
    let (_, logits) = out[0].try_extract_tensor::<f32>().map_err(err)?;
    let matte: Vec<f32> = logits.iter().map(|v| 1.0 / (1.0 + (-v).exp())).collect();
    Ok(imageops::resize(&gray(CUT_SIDE, CUT_SIDE, &matte), img.width(), img.height(), FilterType::Triangle))
}

/// The picture with the masked place (255) filled by LaMa, at the picture's size; the rest is LaMa's own rendering, so
/// a caller blends it back only over the hole.
pub(crate) fn fill(img: &RgbaImage, mask: &[u8]) -> Result<RgbaImage> {
    let mut s = session(&model(FILL)?)?;
    fill_in(&mut s, img, mask)
}

/// [`fill`] with a LaMa session already loaded, for callers that fill many times (the expand's tiles).
fn fill_in(s: &mut Session, img: &RgbaImage, mask: &[u8]) -> Result<RgbaImage> {
    let (w, h) = img.dimensions();
    let small = imageops::resize(img, FILL_SIDE, FILL_SIDE, FilterType::Lanczos3);
    let hole = px::resize_mask(mask, (w, h), (FILL_SIDE, FILL_SIDE));
    let side = FILL_SIDE as usize;
    let image = Tensor::from_array(([1usize, 3, side, side], planar(&small, false))).map_err(err)?;
    let mask = Tensor::from_array(([1usize, 1, side, side], hole.iter().map(|&v| if v >= 128 { 1.0f32 } else { 0.0 }).collect::<Vec<_>>())).map_err(err)?;
    let out = s.run(ort::inputs!["image" => image, "mask" => mask]).map_err(err)?;
    let (_, rgb) = out[0].try_extract_tensor::<f32>().map_err(err)?;
    // This export answers 0..255; another may answer 0..1.
    let scale = if rgb.iter().copied().fold(0.0f32, f32::max) <= 1.5 { 255.0 } else { 1.0 };
    let n = side * side;
    let filled = RgbaImage::from_fn(FILL_SIDE, FILL_SIDE, |x, y| {
        let i = (y * FILL_SIDE + x) as usize;
        let c = |k: usize| (rgb[k * n + i] * scale).clamp(0.0, 255.0).round() as u8;
        image::Rgba([c(0), c(1), c(2), 255])
    });
    Ok(imageops::resize(&filled, w, h, FilterType::Lanczos3))
}

/// Width of the band the expand fills in one pass, and the stride of its LaMa tiles.
const RING: u32 = 128;
const STRIDE: u32 = 384;

/// Whether each pixel lies within `r` pixels (a square reach) of a `true` one.
fn reach(on: &[bool], w: u32, h: u32, r: u32) -> Vec<bool> {
    let (w, h, r) = (w as usize, h as usize, r as usize);
    let spread = |line: &[bool]| -> Vec<bool> {
        let mut sum = vec![0u32; line.len() + 1];
        for (i, &v) in line.iter().enumerate() {
            sum[i + 1] = sum[i] + u32::from(v);
        }
        (0..line.len()).map(|i| sum[(i + r + 1).min(line.len())] > sum[i.saturating_sub(r)]).collect()
    };
    let mut rows = vec![false; w * h];
    for y in 0..h {
        rows[y * w..(y + 1) * w].copy_from_slice(&spread(&on[y * w..(y + 1) * w]));
    }
    let mut out = vec![false; w * h];
    for x in 0..w {
        let col: Vec<bool> = (0..h).map(|y| rows[y * w + x]).collect();
        for (y, v) in spread(&col).into_iter().enumerate() {
            out[y * w + x] = v;
        }
    }
    out
}

/// Tile starts covering `len` with LaMa's own side and [`STRIDE`] (the last tile flush with the end).
fn starts(len: u32) -> Vec<u32> {
    if len <= FILL_SIDE {
        return vec![0];
    }
    let mut v: Vec<u32> = (0..).map(|i| i * STRIDE).take_while(|&x| x + FILL_SIDE < len).collect();
    v.push(len - FILL_SIDE);
    v
}

/// Generative Expand: the masked place (255, the
/// added border) is filled by LaMa a band of [`RING`] pixels at a time, outward from the picture, in tiles at LaMa's own
/// 512 px so nothing is drawn at a lower resolution; each tile sees what the tiles before it already filled.
fn outpaint(img: &RgbaImage, mask: &[u8]) -> Result<RgbaImage> {
    let (w, h) = img.dimensions();
    let mut known: Vec<bool> = mask.iter().map(|&v| v < 128).collect();
    if known.len() != (w * h) as usize {
        return Err(err("the expand's mask is not the picture's size"));
    }
    if !known.contains(&false) {
        return Ok(img.clone());
    }
    if !known.contains(&true) {
        return Err(err("nothing to expand from"));
    }
    let mut s = session(&model(FILL)?)?;
    let mut canvas = img.clone();
    for p in canvas.pixels_mut() {
        p.0[3] = 255;
    }
    while known.contains(&false) {
        let near = reach(&known, w, h, RING);
        let mut grew = false;
        for ty in starts(h) {
            for tx in starts(w) {
                let (tw, th) = (FILL_SIDE.min(w - tx), FILL_SIDE.min(h - ty));
                let at = |x: u32, y: u32| ((ty + y) * w + tx + x) as usize;
                let cells = || (0..th).flat_map(move |y| (0..tw).map(move |x| (x, y)));
                if !cells().any(|(x, y)| near[at(x, y)] && !known[at(x, y)]) || !cells().any(|(x, y)| known[at(x, y)]) {
                    continue;
                }
                let part = imageops::crop_imm(&canvas, tx, ty, tw, th).to_image();
                let hole: Vec<u8> = cells().map(|(x, y)| if known[at(x, y)] { 0 } else { 255 }).collect();
                let filled = fill_in(&mut s, &part, &hole)?;
                for (x, y) in cells() {
                    let i = at(x, y);
                    if near[i] && !known[i] {
                        canvas.put_pixel(tx + x, ty + y, *filled.get_pixel(x, y));
                        known[i] = true;
                        grew = true;
                    }
                }
            }
        }
        if !grew {
            return Err(err("the expand could not reach the whole border"));
        }
    }
    Ok(canvas)
}

/// One of SAM's masks: its score, its low-resolution logits, and their width and height.
type SamMask = (f32, Vec<f32>, usize, usize);

/// SAM's three masks for the prompt, each as (score, low-resolution logits 256×256).
fn sam(img: &RgbaImage, points: &[((f32, f32), i64)], rect: Option<(f32, f32, f32, f32)>) -> Result<Vec<SamMask>> {
    let (w, h) = (img.width() as f32, img.height() as f32);
    let (kx, ky) = (SAM_SIDE as f32 / w, SAM_SIDE as f32 / h);
    let small = imageops::resize(img, SAM_SIDE, SAM_SIDE, FilterType::Triangle);
    let side = SAM_SIDE as usize;
    let mut encoder = session(&model(SAM_ENCODER)?)?;
    let input = Tensor::from_array(([1usize, 3, side, side], planar(&small, true))).map_err(err)?;
    let enc = encoder.run(ort::inputs!["pixel_values" => input]).map_err(err)?;
    let mut embeddings = Vec::new();
    for name in ["image_embeddings.0", "image_embeddings.1", "image_embeddings.2"] {
        let v = enc.get(name).ok_or_else(|| err(format!("no output {name}")))?;
        let (shape, data) = v.try_extract_tensor::<f32>().map_err(err)?;
        let dims: Vec<usize> = shape.iter().map(|&d| d as usize).collect();
        embeddings.push((dims, data.to_vec()));
    }
    drop(enc);
    // A box alone is given as its two corners with SAM's corner labels (2, 3), the way SAM's own prompt encoder reads a box.
    let mut pts: Vec<f32> = Vec::new();
    let mut labels: Vec<i64> = Vec::new();
    for ((x, y), l) in points {
        pts.extend([x * kx, y * ky]);
        labels.push(*l);
    }
    if let Some((x0, y0, x1, y1)) = rect {
        pts.extend([x0 * kx, y0 * ky, x1 * kx, y1 * ky]);
        labels.extend([2, 3]);
    }
    let n = labels.len();
    let mut decoder = session(&model(SAM_DECODER)?)?;
    let points_t = Tensor::from_array(([1usize, 1, n, 2], pts)).map_err(err)?;
    let labels_t = Tensor::from_array(([1usize, 1, n], labels)).map_err(err)?;
    let boxes_t = Tensor::from_array(([1usize, 0, 4], Vec::<f32>::new())).map_err(err)?;
    let mut e = embeddings.into_iter();
    let mut next = || -> Result<Tensor<f32>> {
        let (dims, data) = e.next().ok_or_else(|| err("missing embedding"))?;
        Tensor::from_array((dims, data)).map_err(err)
    };
    let (e0, e1, e2) = (next()?, next()?, next()?);
    let out = decoder
        .run(ort::inputs![
            "input_points" => points_t,
            "input_labels" => labels_t,
            "input_boxes" => boxes_t,
            "image_embeddings.0" => e0,
            "image_embeddings.1" => e1,
            "image_embeddings.2" => e2
        ])
        .map_err(err)?;
    let scores = out.get("iou_scores").ok_or_else(|| err("no iou_scores"))?.try_extract_tensor::<f32>().map_err(err)?.1.to_vec();
    let (shape, masks) = out.get("pred_masks").ok_or_else(|| err("no pred_masks"))?.try_extract_tensor::<f32>().map_err(err)?;
    let (mh, mw) = (shape[shape.len() - 2] as usize, shape[shape.len() - 1] as usize);
    let count = shape[shape.len() - 3] as usize;
    Ok((0..count).map(|k| (scores.get(k).copied().unwrap_or(0.0), masks[k * mh * mw..(k + 1) * mh * mw].to_vec(), mw, mh)).collect())
}

/// SAM's logits brought up to the picture's size (bilinear, then > 0): one byte a pixel, 0 or 255.
fn upscale_logits(logits: &[f32], mw: usize, mh: usize, w: u32, h: u32) -> Vec<u8> {
    let mut out = vec![0u8; (w * h) as usize];
    for y in 0..h as usize {
        let fy = ((y as f32 + 0.5) * mh as f32 / h as f32 - 0.5).clamp(0.0, (mh - 1) as f32);
        let (y0, ty) = (fy.floor() as usize, fy - fy.floor());
        let y1 = (y0 + 1).min(mh - 1);
        for x in 0..w as usize {
            let fx = ((x as f32 + 0.5) * mw as f32 / w as f32 - 0.5).clamp(0.0, (mw - 1) as f32);
            let (x0, tx) = (fx.floor() as usize, fx - fx.floor());
            let x1 = (x0 + 1).min(mw - 1);
            let v = logits[y0 * mw + x0] * (1.0 - tx) * (1.0 - ty)
                + logits[y0 * mw + x1] * tx * (1.0 - ty)
                + logits[y1 * mw + x0] * (1.0 - tx) * ty
                + logits[y1 * mw + x1] * tx * ty;
            if v > 0.0 {
                out[y * w as usize + x] = 255;
            }
        }
    }
    out
}

/// SAM's own best mask for the thing the points (1 on it, 0 not) and the box `(x0, y0, x1, y1)` show, one byte a pixel (0
/// or 255).
pub(crate) fn outline(img: &RgbaImage, points: &[((f32, f32), i64)], rect: Option<(f32, f32, f32, f32)>) -> Result<Vec<u8>> {
    let answers = sam(img, points, rect)?;
    let (_, logits, mw, mh) = answers.iter().max_by(|a, b| a.0.total_cmp(&b.0)).ok_or_else(|| err("SAM answered no mask"))?;
    Ok(upscale_logits(logits, *mw, *mh, img.width(), img.height()))
}

/// The four corners of a request's `box` (`[x0, y0, x1, y1]` in the picture's pixels).
fn corners(v: &Value) -> Result<(f32, f32, f32, f32)> {
    let v: Vec<f32> = v.as_array().into_iter().flatten().filter_map(Value::as_f64).map(|v| v as f32).collect();
    match v.as_slice() {
        [x0, y0, x1, y1] if x1 > x0 && y1 > y0 => Ok((*x0, *y0, *x1, *y1)),
        _ => Err(err("a select-object body needs `box`: [x0, y0, x1, y1]")),
    }
}

/// The input tile side for Real-ESRGAN, how far a tile sees into its neighbours, and how far to each side of the line
/// between two tiles one passes into the other.
const TILE: u32 = 192;
const OVERLAP: u32 = 32;
const BLEND: f32 = 24.0;

/// What a tile that starts at `from` counts for at `at` (in the picture's pixels, along one side `len` long): neighbours
/// always add up to one, so no line shows where the model drew them differently.
fn share(at: f32, from: u32, len: u32) -> f32 {
    let end = from + TILE;
    let near = if from == 0 { 1.0 } else { ((at - from as f32 + BLEND) / (2.0 * BLEND)).clamp(0.0, 1.0) };
    let far = if end >= len { 1.0 } else { ((end as f32 + BLEND - at) / (2.0 * BLEND)).clamp(0.0, 1.0) };
    near * far
}

/// The picture enlarged `scale` times by Real-ESRGAN, tile by tile, each passing gradually into the next.
pub(crate) fn upscale_image(img: &RgbaImage, scale: u32) -> Result<RgbaImage> {
    if img.pixels().all(|p| p.0[3] == 255) {
        return upscale_colours(img, scale);
    }
    // The model knows no transparency: it gets the colours alone, and the transparency is enlarged beside them.
    let big = upscale_colours(&spread_colours(img), scale)?;
    let alpha = GrayImage::from_fn(img.width(), img.height(), |x, y| Luma([img.get_pixel(x, y).0[3]]));
    Ok(with_alpha(&big, imageops::resize(&alpha, big.width(), big.height(), FilterType::CatmullRom).as_raw()))
}

/// How far the colours of what shows are carried into the empty part: past what the model mixes into an edge.
const SPREAD: u32 = 12;

/// `img` opaque, with the colours beside its empty part carried into it, so no dark line is drawn along the edge.
fn spread_colours(img: &RgbaImage) -> RgbaImage {
    let (w, h) = img.dimensions();
    let mut out = img.clone();
    let mut known: Vec<bool> = img.pixels().map(|p| p.0[3] > 0).collect();
    for _ in 0..SPREAD {
        let (from, was) = (out.clone(), known.clone());
        for y in 0..h {
            for x in 0..w {
                let i = (y * w + x) as usize;
                if was[i] {
                    continue;
                }
                let (mut sum, mut count) = ([0u32; 3], 0);
                for ny in y.saturating_sub(1)..(y + 2).min(h) {
                    for nx in x.saturating_sub(1)..(x + 2).min(w) {
                        if was[(ny * w + nx) as usize] {
                            let p = from.get_pixel(nx, ny).0;
                            (0..3).for_each(|k| sum[k] += u32::from(p[k]));
                            count += 1;
                        }
                    }
                }
                if count > 0 {
                    let c = sum.map(|v| (v / count) as u8);
                    out.put_pixel(x, y, Rgba([c[0], c[1], c[2], 255]));
                    known[i] = true;
                }
            }
        }
    }
    out.pixels_mut().for_each(|p| p.0[3] = 255);
    out
}

fn upscale_colours(img: &RgbaImage, scale: u32) -> Result<RgbaImage> {
    let path = model(if scale == 4 { UPSCALE_X4 } else { UPSCALE_X2 })?;
    // The card is many times faster here. A driver that answers wrongly is caught on one small piece first.
    if let Some(mut card) = on_card(&path)
        && let Ok(piece) = enlarge(&mut card, &imageops::crop_imm(img, 0, 0, 64.min(img.width()), 64.min(img.height())).to_image(), scale)
        && looks_like(&piece, img, scale)
        && let Ok(big) = enlarge(&mut card, img, scale)
    {
        return Ok(big);
    }
    enlarge(&mut session(&path)?, img, scale)
}

/// Whether `piece`, the enlarged top-left corner of `img`, still shows that corner.
fn looks_like(piece: &RgbaImage, img: &RgbaImage, scale: u32) -> bool {
    let small = imageops::resize(piece, piece.width() / scale, piece.height() / scale, FilterType::Triangle);
    let apart: u64 = small.enumerate_pixels().map(|(x, y, p)| (0..3).map(|c| u64::from(p.0[c].abs_diff(img.get_pixel(x, y).0[c]))).sum::<u64>()).sum();
    apart < u64::from(small.width() * small.height()) * 3 * 16
}

fn enlarge(s: &mut Session, img: &RgbaImage, scale: u32) -> Result<RgbaImage> {
    let (w, h) = img.dimensions();
    let mut out = RgbaImage::from_pixel(w * scale, h * scale, Rgba([0, 0, 0, 255]));
    // The rows still being drawn, from row `top` of the result: a tile's height is enough.
    let wide = (w * scale * 3) as usize;
    let mut rows = vec![0f32; wide * ((TILE + 2 * OVERLAP) * scale) as usize];
    let mut top = 0;
    let mut ty = 0;
    while ty < h {
        let mut tx = 0;
        while tx < w {
            let (x0, y0) = (tx.saturating_sub(OVERLAP), ty.saturating_sub(OVERLAP));
            let (x1, y1) = ((tx + TILE + OVERLAP).min(w), (ty + TILE + OVERLAP).min(h));
            let (tw, th) = (x1 - x0, y1 - y0);
            // The x2 model folds its input by two: an odd side came back with its rows sheared, so the last line is repeated.
            let (tw, th) = if scale == 2 { (tw.next_multiple_of(2), th.next_multiple_of(2)) } else { (tw, th) };
            let part = RgbaImage::from_fn(tw, th, |x, y| *img.get_pixel((x0 + x).min(w - 1), (y0 + y).min(h - 1)));
            let n = (tw * th) as usize;
            let mut planes = vec![0f32; n * 3];
            for (i, p) in part.pixels().enumerate() {
                for c in 0..3 {
                    planes[c * n + i] = f32::from(p.0[c]) / 255.0;
                }
            }
            let input = Tensor::from_array(([1usize, 3, th as usize, tw as usize], planes)).map_err(err)?;
            let res = s.run(ort::inputs!["input" => input]).map_err(err)?;
            let (shape, v) = res[0].try_extract_tensor::<f32>().map_err(err)?;
            let (ow, oh) = (shape[3] as u32, shape[2] as u32);
            let on = (ow * oh) as usize;
            let across: Vec<f32> = (0..ow).map(|x| share(x0 as f32 + (x as f32 + 0.5) / scale as f32, tx, w)).collect();
            for y in 0..oh.min((h - y0) * scale) {
                let down = share(y0 as f32 + (y as f32 + 0.5) / scale as f32, ty, h);
                let row = (y0 * scale + y - top) as usize * wide;
                for x in 0..ow.min((w - x0) * scale) {
                    let (i, part) = ((y * ow + x) as usize, down * across[x as usize]);
                    let to = row + ((x0 * scale + x) * 3) as usize;
                    for k in 0..3 {
                        rows[to + k] += v[k * on + i].clamp(0.0, 1.0) * part;
                    }
                }
            }
            tx += TILE;
        }
        ty += TILE;
        // What the next row of tiles does not reach is finished.
        let next = if ty < h { (ty - OVERLAP) * scale } else { h * scale };
        let done = (next - top) as usize * wide;
        for (i, p) in rows[..done].chunks_exact(3).enumerate() {
            let c = |k: usize| (p[k] * 255.0).round().min(255.0) as u8;
            out.put_pixel(i as u32 % (w * scale), top + i as u32 / (w * scale), Rgba([c(0), c(1), c(2), 255]));
        }
        rows.copy_within(done.., 0);
        let kept = rows.len() - done;
        rows[kept..].fill(0.0);
        top = next;
    }
    Ok(out)
}

/// The picture a request carries.
fn sent(body: &Value, key: &str) -> Result<RgbaImage> {
    let b64 = body[key].as_str().ok_or_else(|| err(format!("the request has no `{key}`")))?;
    px::decode_rgba(&base64::engine::general_purpose::STANDARD.decode(b64).map_err(err)?)
}

fn png(img: &RgbaImage) -> Result<String> {
    Ok(base64::engine::general_purpose::STANDARD.encode(px::png_bytes(&DynamicImage::ImageRgba8(img.clone()))?))
}

/// `img` with `alpha` as its transparency.
fn with_alpha<'a>(img: &RgbaImage, alpha: impl IntoIterator<Item = &'a u8>) -> RgbaImage {
    let mut out = img.clone();
    for (p, m) in out.pixels_mut().zip(alpha) {
        p.0[3] = *m;
    }
    out
}

/// `img` with everything but its subject transparent.
pub(crate) fn cut_out(img: &RgbaImage) -> Result<RgbaImage> {
    Ok(with_alpha(img, cut(img)?.as_raw()))
}

/// One request of the window's AI commands (`op`, `image`, `mask` or `box`) and its reply (`image`, `provider`).
fn answer(body: &Value) -> Result<Value> {
    let img = sent(body, "image")?;
    let (made, by) = match body["op"].as_str() {
        Some("remove-background") => (cut_out(&img)?, "BiRefNet"),
        Some("select-object") => (with_alpha(&img, &outline(&img, &[], Some(corners(&body["box"])?))?), "SAM 2.1"),
        Some("inpaint") => {
            let hole: Vec<u8> = sent(body, "mask")?.pixels().map(|p| if p.0[0] >= 128 { 255 } else { 0 }).collect();
            (fill(&img, &hole)?, "LaMa")
        }
        Some("outpaint") => {
            let hole: Vec<u8> = sent(body, "mask")?.pixels().map(|p| p.0[0]).collect();
            (outpaint(&img, &hole)?, "LaMa")
        }
        Some("upscale") => (upscale_image(&img, if body["scale"].as_u64() == Some(4) { 4 } else { 2 })?, "Real-ESRGAN"),
        other => return Err(err(format!("no local model for {other:?}"))),
    };
    Ok(json!({"image": png(&made)?, "provider": by}))
}

/// Answers one request of the window's AI commands
#[derive(clap::Args)]
pub(crate) struct AiLocalArgs {
    /// The request's JSON file; read from standard input when absent
    #[arg(long)]
    pub(crate) body: Option<PathBuf>,
}

pub(crate) fn ai_local(a: &AiLocalArgs, out: &mut dyn std::io::Write) -> Result {
    let text = match &a.body {
        Some(p) => std::fs::read_to_string(p)?,
        None => std::io::read_to_string(std::io::stdin())?,
    };
    let body: Value = serde_json::from_str(&text)?;
    writeln!(out, "{}", answer(&body)?)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use image::{Rgba, RgbaImage};

    use super::{planar, reach, starts};

    #[test]
    fn reach_spreads_a_square_band() {
        let mut on = vec![false; 9 * 3];
        on[9 + 4] = true;
        let r = reach(&on, 9, 3, 2);
        let row: Vec<bool> = (0..9).map(|x| r[9 + x]).collect();
        assert_eq!(row, [false, false, true, true, true, true, true, false, false]);
        assert!(r[2] && r[6] && !r[1], "the band reaches up and down too");
    }

    #[test]
    fn tiles_cover_the_side_and_end_flush() {
        assert_eq!(starts(300), [0]);
        assert_eq!(starts(512), [0]);
        assert_eq!(starts(1000), [0, 384, 488]);
    }

    #[test]
    fn colours_are_carried_past_the_edge_of_what_shows() {
        let img = RgbaImage::from_fn(40, 4, |x, _| if x < 10 { Rgba([200, 100, 50, 255]) } else { Rgba([0, 0, 0, 0]) });
        let out = super::spread_colours(&img);
        assert!(out.pixels().all(|p| p.0[3] == 255));
        assert_eq!(out.get_pixel(10 + super::SPREAD - 1, 2).0, [200, 100, 50, 255]);
        assert_eq!(out.get_pixel(9, 2).0, [200, 100, 50, 255], "what shows is left alone");
        assert_eq!(out.get_pixel(39, 2).0, [0, 0, 0, 255], "far from it nothing changes");
    }

    #[test]
    fn neighbouring_tiles_add_up_to_one() {
        for len in [100u32, 192, 193, 215, 384, 400, 1000] {
            for x in 0..len * 2 {
                let at = (x as f32 + 0.5) / 2.0;
                let (mut sum, mut from) = (0.0, 0);
                while from < len {
                    let part = super::share(at, from, len);
                    let seen = at > from as f32 - super::OVERLAP as f32 && at < (from + super::TILE + super::OVERLAP) as f32;
                    assert!(part == 0.0 || seen, "{len} {at}: a tile counts only where it was drawn");
                    sum += part;
                    from += super::TILE;
                }
                assert!((sum - 1.0).abs() < 1e-4, "{len} {at}: {sum}");
            }
        }
    }

    #[test]
    fn a_wrong_answer_from_the_card_is_told() {
        let img = RgbaImage::from_fn(32, 32, |x, y| Rgba([(x * 8) as u8, (y * 8) as u8, 90, 255]));
        let big = image::imageops::resize(&img, 64, 64, image::imageops::FilterType::Triangle);
        assert!(super::looks_like(&big, &img, 2));
        assert!(!super::looks_like(&RgbaImage::from_pixel(64, 64, Rgba([0, 0, 0, 255])), &img, 2));
    }

    #[test]
    fn planar_puts_each_channel_in_its_own_plane() {
        let img = RgbaImage::from_fn(2, 1, |x, _| if x == 0 { Rgba([255, 0, 0, 255]) } else { Rgba([0, 0, 255, 255]) });
        let p = planar(&img, false);
        assert_eq!(p, vec![1.0, 0.0, 0.0, 0.0, 0.0, 1.0]);
    }
}
