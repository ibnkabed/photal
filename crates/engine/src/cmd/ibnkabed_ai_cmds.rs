//! IbnKabed build: the AI commands, on free models that run on the user's own machine (`photal-cli ai-local`): LaMa fills and
//! expands, Real-ESRGAN enlarges, BiRefNet cuts and SAM 2.1 outlines. The engine never touches a model or the network: the
//! desktop injects [`Ai::request`], which takes a JSON body and returns a receiver for its JSON reply, like the release check
//! (`updates_cmds`). A command prepares the pixels (the area around the selection, or the whole image) as PNG with a mask,
//! sends them, and returns at once; [`Ai::poll`] (called every frame by the UI and by `ai.status`) applies the reply when it
//! arrives, as one history step:
//!
//! - **Fill from Surroundings** (`ai.fill`, Edit): a new layer over the selection's area, masked by the selection.
//! - **Expand Canvas** (`ai.expand`, Image): the canvas grows by `pixels` on every side and a new layer fills the added
//!   border; the original pixels stay as they were.
//! - **Enlarge** (`ai.upscale`, Image): a new document holding the image two or four times as large.
//! - **Remove Background** (`ai.removeBackground`, Layer): a layer mask on the active pixel layer (non-destructive).
//! - **Select Subject** and **Select Object** (`ai.selectSubject`, `ai.selectObject`, Select): BiRefNet's cut-out of the
//!   visible image as the selection, and SAM 2.1's outline of the thing inside the current selection.
//! - **Cancel** (`ai.cancel`): the running request stops, its model with it, and nothing changes.
//!
//! Only RGB documents are sent. Large areas are scaled down to [`MAX_SIDE`] before sending and the reply scaled back.
//!
//! The models are not part of the program: [`TOOL_MODELS`] says what each command needs, and the window downloads it when the
//! user allows it.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, TryRecvError};

use base64::Engine as _;
use photal_algo::selection::{Region, SelectionMode, combine_region};
use photal_codecs::{ChannelLayout, EncodeOptions, Image};
use photal_color::{ColorMode, PixelFormat};
use photal_doc::{DocId, Layer, LayerContent, LayerId, LayerMask};
use photal_geom::Rect;
use photal_raster::Surface;
use serde_json::{Value, json};

use crate::commands::{CommandSpec, always};
use crate::{EngineError, Result, Session};

/// The reply of one request: its JSON body, or why it failed (in English; the UI translates).
pub type AiResult = std::result::Result<Value, String>;
/// Turns true when the request it was given with is cancelled: the transport stops its models then.
pub type Stop = Arc<AtomicBool>;
/// Starts one request with its JSON body and returns immediately.
pub type RequestFn = Box<dyn FnMut(Value, Stop) -> std::result::Result<Receiver<AiResult>, String> + Send>;

/// Longest side sent to a platform: larger areas are scaled down, and the reply scaled back.
pub const MAX_SIDE: u32 = 1536;
/// Shortest side sent: a tiny selection is sent larger, so the platform has room to draw.
const MIN_SIDE: u32 = 384;

/// A model an AI command needs, kept in [`models_folder`].
#[derive(Debug, PartialEq, Eq)]
pub struct ToolModel {
    pub id: &'static str,
    pub title: &'static str,
    pub licence: &'static str,
    pub page: &'static str,
    pub bytes: u64,
    pub files: &'static [&'static str],
}

pub const TOOL_MODELS: &[ToolModel] = &[
    ToolModel {
        id: "cutout",
        title: "BiRefNet lite",
        licence: "MIT",
        page: "https://huggingface.co/onnx-community/BiRefNet_lite-ONNX",
        bytes: 224_005_088,
        files: &["birefnet-lite.onnx"],
    },
    ToolModel {
        id: "fill",
        title: "LaMa",
        licence: "Apache-2.0",
        page: "https://huggingface.co/Carve/LaMa-ONNX",
        bytes: 208_044_816,
        files: &["lama.onnx"],
    },
    ToolModel {
        id: "select",
        title: "SAM 2.1 tiny",
        licence: "Apache-2.0",
        page: "https://huggingface.co/onnx-community/sam2.1-hiera-tiny-ONNX",
        bytes: 155_610_424,
        files: &["vision_encoder.onnx", "vision_encoder.onnx_data", "prompt_encoder_mask_decoder.onnx", "prompt_encoder_mask_decoder.onnx_data"],
    },
    ToolModel {
        id: "upscale",
        title: "Real-ESRGAN x2",
        licence: "BSD-3-Clause",
        page: "https://huggingface.co/facefusion/models-3.0.0",
        bytes: 69_552_244,
        files: &["realesrgan-x2.onnx"],
    },
    ToolModel {
        id: "upscale4",
        title: "Real-ESRGAN x4",
        licence: "BSD-3-Clause",
        page: "https://huggingface.co/facefusion/models-3.0.0",
        bytes: 69_539_503,
        files: &["realesrgan-x4.onnx"],
    },
];

/// The model the command `id` works with.
pub fn model_of(id: &str, params: &Value) -> Option<&'static ToolModel> {
    let model = match id {
        "ai.fill" | "ai.expand" => "fill",
        "ai.removeBackground" | "ai.selectSubject" | "ai.objectMatte" => "cutout",
        "ai.selectObject" => "select",
        "ai.upscale" if params.get("scale").and_then(Value::as_u64) == Some(4) => "upscale4",
        "ai.upscale" => "upscale",
        _ => return None,
    };
    TOOL_MODELS.iter().find(|m| m.id == model)
}

/// Where the models are kept: `PHOTAL_MODELS_DIR`, else this user's own data folder, which no profile sync carries.
pub fn models_folder() -> Option<PathBuf> {
    let var = |k: &str| std::env::var_os(k).filter(|v| !v.is_empty()).map(PathBuf::from);
    if let Some(dir) = var("PHOTAL_MODELS_DIR") {
        return Some(dir);
    }
    if cfg!(windows) {
        return Some(var("LOCALAPPDATA")?.join("IbnKabed").join("Photal").join("models"));
    }
    let home = var("HOME")?;
    Some(if cfg!(target_os = "macos") {
        home.join("Library/Application Support/io.github.ibnkabed.photal/models")
    } else {
        var("XDG_DATA_HOME").unwrap_or_else(|| home.join(".local/share")).join("ibnkabed-photal/models")
    })
}

impl ToolModel {
    /// Whether all its files are on this machine: together they weigh what the model weighs.
    pub fn is_here(&self) -> bool {
        let Some(dir) = models_folder() else { return false };
        self.files.iter().map(|f| std::fs::metadata(dir.join(f)).ok().filter(std::fs::Metadata::is_file).map(|m| m.len())).sum::<Option<u64>>() == Some(self.bytes)
    }

    /// Deletes it from this machine.
    pub fn remove(&self) -> std::result::Result<(), String> {
        let dir = models_folder().ok_or("no folder for the models was found")?;
        for f in self.files {
            match std::fs::remove_file(dir.join(f)) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.to_string()),
                _ => {}
            }
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Op {
    Fill,
    Expand,
    Upscale,
    RemoveBackground,
    Subject(SelectionMode),
    Object(SelectionMode),
    /// Select and Mask's Object Aware: a matte around the selection, handed back rather than applied.
    Matte,
}

impl Op {
    fn name(self) -> &'static str {
        match self {
            Op::Fill => "inpaint",
            Op::Expand => "outpaint",
            Op::Upscale => "upscale",
            Op::RemoveBackground | Op::Subject(_) | Op::Matte => "remove-background",
            Op::Object(_) => "select-object",
        }
    }
    fn label(self) -> &'static str {
        match self {
            Op::Fill => "Fill from Surroundings (AI)",
            Op::Expand => "Expand Canvas (AI)",
            Op::Upscale => "Enlarge (AI)",
            Op::RemoveBackground => "Remove Background (AI)",
            Op::Subject(_) => "Select Subject (AI)",
            Op::Object(_) => "Select Object (AI)",
            Op::Matte => "Object Aware",
        }
    }
}

/// What a sent request needs to be applied when its reply arrives.
struct Pending {
    op: Op,
    doc: DocId,
    /// Document area the sent picture covers (Fill: around the selection; Expand: the grown canvas
    /// in the old canvas's coordinates; Upscale and Remove Background: the canvas).
    area: Rect,
    /// The layer it was made for (Fill: placed above it; Remove Background: masked).
    layer: Option<LayerId>,
    /// Object Aware: the params it was asked with.
    asked: Value,
    /// Generative Expand: pixels added on every side.
    grow: u32,
    rx: Receiver<AiResult>,
    stop: Stop,
    since: web_time::Instant,
}

/// The request state shared by the commands and the UI.
#[derive(Default)]
pub struct Ai {
    /// The desktop's transport to the local models (`photal-cli ai-local`); `None` (CLI, web, tests) disables the
    /// commands.
    pub request: Option<RequestFn>,
    pending: Option<Pending>,
    /// The last finished request's outcome, for `ai.status` and the UI's status line.
    pub last: Option<std::result::Result<String, String>>,
    /// Object Aware's finished answer: the document it was made for and the `matte` edit for `select.refineEdge`.
    pub matte: Option<(DocId, Value)>,
}

impl Ai {
    /// Whether a request is on its way.
    pub fn busy(&self) -> bool {
        self.pending.is_some()
    }

    /// The running request's name (its command's label), if any.
    pub fn running(&self) -> Option<&'static str> {
        self.pending.as_ref().map(|p| p.op.label())
    }

    /// The seconds the running request has taken.
    pub fn seconds(&self) -> Option<u64> {
        self.pending.as_ref().map(|p| p.since.elapsed().as_secs())
    }

    /// Stops the running request; its answer, if one still comes, is thrown away.
    pub fn cancel(&mut self) -> bool {
        let Some(p) = self.pending.take() else { return false };
        p.stop.store(true, Ordering::Relaxed);
        self.last = Some(Err("Cancelled".into()));
        true
    }
}

/// Apply a finished request, if one has arrived. Returns its outcome once (`Ok` a status line,
/// `Err` why it failed), `None` while nothing finished.
pub fn poll(s: &mut Session) -> Option<std::result::Result<String, String>> {
    let pending = s.ai.pending.as_ref()?;
    let reply = match pending.rx.try_recv() {
        Ok(r) => r,
        Err(TryRecvError::Empty) => return None,
        Err(TryRecvError::Disconnected) => Err("The image request stopped before returning a result".into()),
    };
    let pending = s.ai.pending.take()?;
    let outcome = reply.and_then(|v| apply(s, &pending, &v).map_err(|e| e.to_string()));
    s.ai.last = Some(outcome.clone());
    Some(outcome)
}

fn rgb_doc(s: &Session) -> std::result::Result<&crate::DocState, String> {
    let d = s.active().ok_or("no document open")?;
    if d.doc.mode != ColorMode::Rgb {
        return Err("AI features need an RGB document (Image › Mode › RGB Color)".into());
    }
    Ok(d)
}

fn ready(s: &Session) -> std::result::Result<&crate::DocState, String> {
    if s.ai.request.is_none() {
        return Err("AI features are unavailable in this frontend".into());
    }
    if s.ai.busy() {
        return Err("An AI request is already running".into());
    }
    rgb_doc(s)
}

fn fill_enabled(s: &Session) -> std::result::Result<(), String> {
    let d = ready(s)?;
    if d.doc.selection.as_ref().is_none_or(|m| m.content_bounds().intersect(&d.doc.bounds()).is_empty()) {
        return Err("Make a selection first".into());
    }
    Ok(())
}

fn doc_enabled(s: &Session) -> std::result::Result<(), String> {
    ready(s).map(|_| ())
}

fn layer_enabled(s: &Session) -> std::result::Result<(), String> {
    ready(s)?;
    let l = crate::active_layer_of(s)?;
    if !matches!(l.content, LayerContent::Raster(_)) {
        return Err("Select a pixel layer".into());
    }
    Ok(())
}

/// `src`'s pixels in `area` as straight RGBA bytes (outside the surface: transparent).
fn rgba8(src: &Surface, area: Rect) -> Result<Vec<u8>> {
    let fmt = src.format();
    let n = fmt.channels().max(1);
    let px = crate::allocation::read_region(src, area, "preparing the picture")?;
    let mut out = Vec::with_capacity(area.width() as usize * area.height() as usize * 4);
    for p in px.chunks_exact(n) {
        let (rgb, a) = match (n, fmt.alpha) {
            (4, true) => ([p[0], p[1], p[2]], p[3]),
            (3, false) => ([p[0], p[1], p[2]], 1.0),
            (2, true) => ([p[0], p[0], p[0]], p[1]),
            (1, false) => ([p[0], p[0], p[0]], 1.0),
            _ => ([p[0], p.get(1).copied().unwrap_or(p[0]), p.get(2).copied().unwrap_or(p[0])], 1.0),
        };
        out.extend(rgb.iter().map(|v| to8(*v)));
        out.push(to8(a));
    }
    Ok(out)
}

fn to8(v: f32) -> u8 {
    (v.clamp(0.0, 1.0) * 255.0).round() as u8
}

/// Bilinear resize of `n`-channel bytes from `w`×`h` to `nw`×`nh`.
fn resize(src: &[u8], w: u32, h: u32, n: usize, nw: u32, nh: u32) -> Vec<u8> {
    if (w, h) == (nw, nh) {
        return src.to_vec();
    }
    let mut out = vec![0u8; nw as usize * nh as usize * n];
    let (sx, sy) = (w as f32 / nw as f32, h as f32 / nh as f32);
    for y in 0..nh {
        let fy = ((y as f32 + 0.5) * sy - 0.5).clamp(0.0, (h - 1) as f32);
        let (y0, ty) = (fy.floor() as u32, fy.fract());
        let y1 = (y0 + 1).min(h - 1);
        for x in 0..nw {
            let fx = ((x as f32 + 0.5) * sx - 0.5).clamp(0.0, (w - 1) as f32);
            let (x0, tx) = (fx.floor() as u32, fx.fract());
            let x1 = (x0 + 1).min(w - 1);
            for c in 0..n {
                let at = |xx: u32, yy: u32| src[(yy as usize * w as usize + xx as usize) * n + c] as f32;
                let top = at(x0, y0) * (1.0 - tx) + at(x1, y0) * tx;
                let bottom = at(x0, y1) * (1.0 - tx) + at(x1, y1) * tx;
                out[(y as usize * nw as usize + x as usize) * n + c] = (top * (1.0 - ty) + bottom * ty).round() as u8;
            }
        }
    }
    out
}

/// The size a `w`×`h` picture is sent at: at most [`MAX_SIDE`] long, at least [`MIN_SIDE`] short
/// (a tiny area is enlarged, as long as that keeps the long side in bounds).
fn send_size(w: u32, h: u32) -> (u32, u32) {
    send_size_within(w, h, MAX_SIDE)
}

fn send_size_within(w: u32, h: u32, max_side: u32) -> (u32, u32) {
    let long = w.max(h).max(1) as f32;
    let short = w.min(h).max(1) as f32;
    let mut k = 1.0f32;
    if long > max_side as f32 {
        k = max_side as f32 / long;
    } else if short < MIN_SIDE as f32 {
        k = (MIN_SIDE as f32 / short).min(max_side as f32 / long);
    }
    (((w as f32 * k).round() as u32).max(1), ((h as f32 * k).round() as u32).max(1))
}

fn png(w: u32, h: u32, layout: ChannelLayout, bytes: Vec<u8>) -> Result<String> {
    let img = Image::from_u8(w, h, layout, bytes).map_err(|e| EngineError::Other(format!("could not prepare the picture: {e}")))?;
    let data = photal_codecs::encode(&img, photal_codecs::Format::Png, &EncodeOptions::default())
        .map_err(|e| EngineError::Other(format!("could not encode the picture: {e}")))?;
    Ok(base64::engine::general_purpose::STANDARD.encode(data))
}

/// The reply's picture as RGBA bytes at `w`×`h`.
fn reply_rgba(v: &Value, w: u32, h: u32) -> Result<Vec<u8>> {
    let b64 = v.get("image").and_then(Value::as_str).ok_or_else(|| EngineError::Other("the reply has no image".into()))?;
    let bytes = base64::engine::general_purpose::STANDARD.decode(b64).map_err(|e| EngineError::Other(format!("the reply's image is not base64: {e}")))?;
    let img = photal_codecs::decode(&bytes).map_err(|e| EngineError::Other(format!("could not read the reply's image: {e}")))?;
    let (iw, ih) = (img.width(), img.height());
    if iw == 0 || ih == 0 {
        return Err(EngineError::Other("the reply's image is empty".into()));
    }
    Ok(resize(&img.to_rgba8(), iw, ih, 4, w, h))
}

fn send(s: &mut Session, mut pending_of: impl FnMut(Receiver<AiResult>) -> Pending, body: Value) -> Result<Value> {
    let start = s.ai.request.as_mut().ok_or_else(|| EngineError::Other("AI features are unavailable in this frontend".into()))?;
    let stop = Stop::default();
    let rx = start(body, stop.clone()).map_err(EngineError::Other)?;
    let pending = Pending { stop, ..pending_of(rx) };
    let label = pending.op.label();
    s.ai.pending = Some(pending);
    s.ai.last = None;
    Ok(json!({"status": "working", "request": label}))
}

fn generative_fill(s: &mut Session, _p: &Value) -> Result<Value> {
    fill_enabled(s).map_err(EngineError::Other)?;
    let d = s.active().ok_or(EngineError::NoDocument)?;
    let canvas = d.doc.bounds();
    let sel = d.doc.selection.as_ref().ok_or_else(|| EngineError::Other("Make a selection first".into()))?;
    let b = sel.content_bounds().intersect(&canvas);
    // Context around the selection, so the model sees what it is filling into.
    let pad = ((b.width().max(b.height()) as f32 * 0.35).round() as i32).max(48);
    let area = Rect::new(b.x0 - pad, b.y0 - pad, b.x1 + pad, b.y1 + pad).intersect(&canvas);
    let merged = merged_rgba(&d.doc, area)?;
    let mask: Vec<u8> = crate::allocation::read_region(sel, area, "preparing the mask")?
        .chunks_exact(sel.format().channels().max(1))
        .map(|c| if c[0] > 0.02 { 255 } else { 0 })
        .collect();
    let (w, h) = (area.width(), area.height());
    let (sw, sh) = send_size(w, h);
    let body = json!({
        "op": Op::Fill.name(),
        "image": png(sw, sh, ChannelLayout::Rgba, resize(&merged, w, h, 4, sw, sh))?,
        "mask": png(sw, sh, ChannelLayout::Gray, resize(&mask, w, h, 1, sw, sh))?,
    });
    let (doc, layer) = (d.doc.id, d.active_layer);
    send(s, |rx| Pending { op: Op::Fill, doc, area, layer, asked: Value::Null, grow: 0, rx, stop: Stop::default(), since: web_time::Instant::now() }, body)
}

fn generative_expand(s: &mut Session, p: &Value) -> Result<Value> {
    doc_enabled(s).map_err(EngineError::Other)?;
    let grow = p.get("pixels").and_then(Value::as_u64).unwrap_or(256).clamp(8, 4096) as u32;
    let d = s.active().ok_or(EngineError::NoDocument)?;
    let canvas = d.doc.bounds();
    let g = grow as i32;
    let area = Rect::new(canvas.x0 - g, canvas.y0 - g, canvas.x1 + g, canvas.y1 + g);
    // The grown canvas: the image in the middle, transparent around it; the mask is the border.
    let inner = merged_rgba(&d.doc, canvas)?;
    let (w, h) = (area.width(), area.height());
    let mut picture = vec![0u8; w as usize * h as usize * 4];
    let mut mask = vec![255u8; w as usize * h as usize];
    for y in 0..canvas.height() as usize {
        let src = &inner[y * canvas.width() as usize * 4..(y + 1) * canvas.width() as usize * 4];
        let row = (y + grow as usize) * w as usize + grow as usize;
        picture[row * 4..row * 4 + src.len()].copy_from_slice(src);
        mask[row..row + canvas.width() as usize].fill(0);
    }
    let (sw, sh) = send_size(w, h);
    let body = json!({
        "op": Op::Expand.name(),
        "image": png(sw, sh, ChannelLayout::Rgba, resize(&picture, w, h, 4, sw, sh))?,
        "mask": png(sw, sh, ChannelLayout::Gray, resize(&mask, w, h, 1, sw, sh))?,
    });
    let (doc, layer) = (d.doc.id, d.active_layer);
    send(s, |rx| Pending { op: Op::Expand, doc, area, layer, asked: Value::Null, grow, rx, stop: Stop::default(), since: web_time::Instant::now() }, body)
}

fn upscale(s: &mut Session, p: &Value) -> Result<Value> {
    doc_enabled(s).map_err(EngineError::Other)?;
    let d = s.active().ok_or(EngineError::NoDocument)?;
    let canvas = d.doc.bounds();
    let (w, h) = (canvas.width(), canvas.height());
    if w.max(h) > 2048 {
        return Err(EngineError::Other("The image is already larger than 2048 pixels: Enlarge takes smaller images".into()));
    }
    let picture = merged_rgba(&d.doc, canvas)?;
    let scale = match p.get("scale").map_or(Some(2), Value::as_u64) {
        Some(k @ (2 | 4)) => k,
        _ => return Err(EngineError::Other("`scale` is 2 or 4".into())),
    };
    let body = json!({"op": Op::Upscale.name(), "scale": scale, "image": png(w, h, ChannelLayout::Rgba, picture)?});
    let doc = d.doc.id;
    send(
        s,
        |rx| Pending {
            op: Op::Upscale,
            doc,
            area: canvas,
            layer: None,
            asked: Value::Null,
            grow: 0,
            rx,
            stop: Stop::default(),
            since: web_time::Instant::now(),
        },
        body,
    )
}

fn remove_background(s: &mut Session, _p: &Value) -> Result<Value> {
    layer_enabled(s).map_err(EngineError::Other)?;
    let d = s.active().ok_or(EngineError::NoDocument)?;
    let id = d.active_layer.ok_or_else(|| EngineError::Other("no active layer".into()))?;
    let surf = d.doc.layer(id).and_then(Layer::surface).ok_or_else(|| EngineError::Other("the active layer has no pixels".into()))?;
    let area = d.doc.bounds();
    let picture = rgba8(surf, area)?;
    let (w, h) = (area.width(), area.height());
    let (sw, sh) = send_size(w, h);
    let body = json!({
        "op": Op::RemoveBackground.name(),
        "image": png(sw, sh, ChannelLayout::Rgba, resize(&picture, w, h, 4, sw, sh))?,
    });
    let doc = d.doc.id;
    send(
        s,
        |rx| Pending {
            op: Op::RemoveBackground,
            doc,
            area,
            layer: Some(id),
            asked: Value::Null,
            grow: 0,
            rx,
            stop: Stop::default(),
            since: web_time::Instant::now(),
        },
        body,
    )
}

/// The `mode` parameter: how the result joins the selection there is.
fn mode(p: &Value) -> Result<SelectionMode> {
    Ok(match p.get("mode").and_then(Value::as_str).unwrap_or("replace") {
        "replace" => SelectionMode::Replace,
        "add" => SelectionMode::Add,
        "subtract" => SelectionMode::Subtract,
        "intersect" => SelectionMode::Intersect,
        other => return Err(EngineError::Other(format!("`mode` is replace, add, subtract or intersect, not `{other}`"))),
    })
}

fn select_subject(s: &mut Session, p: &Value) -> Result<Value> {
    doc_enabled(s).map_err(EngineError::Other)?;
    let op = Op::Subject(mode(p)?);
    let d = s.active().ok_or(EngineError::NoDocument)?;
    let area = d.doc.bounds();
    let picture = merged_rgba(&d.doc, area)?;
    let (w, h) = (area.width(), area.height());
    let (sw, sh) = send_size(w, h);
    let body = json!({
        "op": op.name(),
        "image": png(sw, sh, ChannelLayout::Rgba, resize(&picture, w, h, 4, sw, sh))?,
    });
    let doc = d.doc.id;
    send(s, |rx| Pending { op, doc, area, layer: None, asked: Value::Null, grow: 0, rx, stop: Stop::default(), since: web_time::Instant::now() }, body)
}

fn select_object(s: &mut Session, p: &Value) -> Result<Value> {
    fill_enabled(s).map_err(EngineError::Other)?;
    let op = Op::Object(mode(p)?);
    let d = s.active().ok_or(EngineError::NoDocument)?;
    let canvas = d.doc.bounds();
    let sel = d.doc.selection.as_ref().ok_or_else(|| EngineError::Other("Make a selection first".into()))?;
    let b = sel.content_bounds().intersect(&canvas);
    // Half the box around it on every side: enough of the surroundings to tell the thing from them.
    let (px, py) = ((b.width() / 2) as i32, (b.height() / 2) as i32);
    let area = Rect::new(b.x0 - px, b.y0 - py, b.x1 + px, b.y1 + py).intersect(&canvas);
    let picture = merged_rgba(&d.doc, area)?;
    let (w, h) = (area.width(), area.height());
    let (sw, sh) = send_size(w, h);
    let (kx, ky) = (f64::from(sw) / f64::from(w), f64::from(sh) / f64::from(h));
    let at = |v: i32, o: i32, k: f64| f64::from(v - o) * k;
    let body = json!({
        "op": op.name(),
        "image": png(sw, sh, ChannelLayout::Rgba, resize(&picture, w, h, 4, sw, sh))?,
        "box": [at(b.x0, area.x0, kx), at(b.y0, area.y0, ky), at(b.x1, area.x0, kx), at(b.y1, area.y0, ky)],
    });
    let doc = d.doc.id;
    send(s, |rx| Pending { op, doc, area, layer: None, asked: Value::Null, grow: 0, rx, stop: Stop::default(), since: web_time::Instant::now() }, body)
}

/// Select and Mask's Object Aware: asks for a matte of what is around the selection the workspace has now (`p` is
/// `select.refineEdge`'s params). The answer is an edit in [`Ai::matte`]; the document does not change.
fn object_matte(s: &mut Session, p: &Value) -> Result<Value> {
    doc_enabled(s).map_err(EngineError::Other)?;
    let area = matte_selection(s, p)?.1;
    let d = s.active().ok_or(EngineError::NoDocument)?;
    let picture = merged_rgba(&d.doc, area)?;
    let (w, h) = (area.width(), area.height());
    let (sw, sh) = send_size(w, h);
    let body = json!({
        "op": Op::Matte.name(),
        "image": png(sw, sh, ChannelLayout::Rgba, resize(&picture, w, h, 4, sw, sh))?,
    });
    let doc = d.doc.id;
    s.ai.matte = None;
    // The workspace's params ride along to compare the answer with the selection it was asked for.
    send(
        s,
        |rx| Pending { op: Op::Matte, doc, area, layer: None, asked: p.clone(), grow: 0, rx, stop: Stop::default(), since: web_time::Instant::now() },
        body,
    )
}

/// The selection `select.refineEdge` would refine with `p`, and the area around it a matte is made of.
fn matte_selection(s: &Session, p: &Value) -> Result<(Surface, Rect)> {
    let edits = crate::select_mask_edits::parse(p)?;
    let d = s.active().ok_or(EngineError::NoDocument)?;
    crate::select_mask_edits::check_size(&edits, d.doc.bounds())?;
    let active = d.active_layer.filter(|id| d.doc.layer(*id).is_some());
    let nothing = || EngineError::Other("Make a selection first".into());
    let sel = crate::smartselect_cmds::select_mask_start(&d.doc, active, p, &edits).ok_or_else(nothing)?;
    let canvas = d.doc.bounds();
    let b = sel.content_bounds().intersect(&canvas);
    if b.is_empty() {
        return Err(nothing());
    }
    let pad = ((b.width().max(b.height()) as f32 * 0.2).round() as i32).max(32);
    Ok((sel, Rect::new(b.x0 - pad, b.y0 - pad, b.x1 + pad, b.y1 + pad).intersect(&canvas)))
}

/// Least share of the selection the model's object must cover to be the same thing.
const SAME_OBJECT: f32 = 0.6;

/// The `matte` edit of a finished Object Aware request.
fn matte_edit(s: &Session, p: &Pending, reply: &Value) -> Result<Value> {
    let (sel, _) = matte_selection(s, &p.asked)?;
    let (w, h) = send_size(p.area.width(), p.area.height());
    let alpha: Vec<u8> = reply_rgba(reply, w, h)?.as_chunks::<4>().0.iter().map(|c| c[3]).collect();
    let area = [p.area.x0 as f32, p.area.y0 as f32, p.area.width() as f32, p.area.height() as f32];
    let m = photal_algo::matting::Matte { area, w: w as usize, h: h as usize, alpha: &alpha };
    if photal_algo::matting::matte_agreement(&sel, &m) < SAME_OBJECT {
        return Err(EngineError::Other("The model did not find the selected object, so the edge was left as it is".into()));
    }
    let b = sel.content_bounds();
    let band = (f64::from(b.width()) * f64::from(b.height())).sqrt() * 0.04;
    Ok(json!({"tool": "matte", "rect": area, "size": band.clamp(6.0, 250.0).round(), "png": png(w, h, ChannelLayout::Gray, alpha)?}))
}

/// The visible document's composite in `area` as RGBA bytes.
fn merged_rgba(doc: &photal_doc::Document, area: Rect) -> Result<Vec<u8>> {
    let fmt = doc.pixel_format();
    let merged = photal_compose::flatten_to_surface(doc, PixelFormat::new(fmt.mode, fmt.sample, true), None);
    rgba8(&merged, area)
}

/// RGBA bytes as normalized samples in `fmt` (RGB with alpha).
fn samples(rgba: &[u8]) -> Vec<f32> {
    rgba.iter().map(|b| *b as f32 / 255.0).collect()
}

fn apply(s: &mut Session, p: &Pending, reply: &Value) -> Result<String> {
    let d = s.active().ok_or(EngineError::NoDocument)?;
    if d.doc.id != p.doc {
        return Err(EngineError::Other("The document changed before the result arrived; nothing was applied".into()));
    }
    let provider = reply.get("provider").and_then(Value::as_str).unwrap_or("").to_string();
    let fmt = d.doc.pixel_format();
    let layer_fmt = PixelFormat::new(fmt.mode, fmt.sample, true);
    match p.op {
        Op::Matte => {
            let edit = matte_edit(s, p, reply)?;
            s.ai.matte = Some((p.doc, edit));
        }
        Op::Fill => {
            let (w, h) = (p.area.width(), p.area.height());
            let px = samples(&reply_rgba(reply, w, h)?);
            let area = p.area;
            let above = p.layer;
            s.edit(Op::Fill.label(), |doc, active| {
                let mut l = Layer::raster(Op::Fill.label(), layer_fmt);
                crate::pixels_mut(&mut l)?
                    .try_write_region(area, &px)
                    .map_err(|e| EngineError::Other(format!("not enough memory for the generated pixels ({e})")))?;
                if let Some(sel) = doc.selection.clone() {
                    l.mask = Some(crate::commands::mask_at_depth(LayerMask { surface: sel, ..LayerMask::reveal_all() }, doc.depth)?);
                }
                let nid = crate::layer_place::insert_new(doc, above, l, crate::layer_place::Place::Above);
                *active = Some(nid);
                Ok(())
            })?;
        }
        Op::Expand => {
            let g = p.grow;
            let old = d.doc.bounds();
            let (w, h) = (old.width() + 2 * g, old.height() + 2 * g);
            let mut rgba = reply_rgba(reply, w, h)?;
            // Only the added border is generated: the original pixels stay as they were.
            for y in g..g + old.height() {
                let row = (y * w + g) as usize * 4;
                rgba[row..row + old.width() as usize * 4].fill(0);
            }
            s.execute("image.canvasSize", json!({"width": w, "height": h, "anchor": "center"}))?;
            let canvas = s.active().ok_or(EngineError::NoDocument)?.doc.bounds();
            let px = samples(&rgba);
            s.edit(Op::Expand.label(), |doc, active| {
                let mut l = Layer::raster(Op::Expand.label(), layer_fmt);
                crate::pixels_mut(&mut l)?
                    .try_write_region(Rect::from_xywh(canvas.x0, canvas.y0, w, h), &px)
                    .map_err(|e| EngineError::Other(format!("not enough memory for the generated pixels ({e})")))?;
                let top = doc.layers.last().map(|l| l.id);
                let nid = crate::layer_place::insert_new(doc, top, l, crate::layer_place::Place::Above);
                *active = Some(nid);
                Ok(())
            })?;
        }
        Op::Upscale => {
            let b64 = reply.get("image").and_then(Value::as_str).ok_or_else(|| EngineError::Other("the reply has no image".into()))?;
            let bytes =
                base64::engine::general_purpose::STANDARD.decode(b64).map_err(|e| EngineError::Other(format!("the reply's image is not base64: {e}")))?;
            let img = photal_codecs::decode(&bytes).map_err(|e| EngineError::Other(format!("could not read the reply's image: {e}")))?;
            let (w, h) = (img.width(), img.height());
            let (res, name) = (d.doc.resolution_dpi, format!("{} ({})", d.doc.name, Op::Upscale.label()));
            s.execute("file.new", json!({"width": w, "height": h, "resolution": res, "name": name, "background": "transparent"}))?;
            let px = samples(&img.to_rgba8());
            s.edit(Op::Upscale.label(), |doc, active| {
                let mut l = Layer::raster(doc.next_layer_name("Layer"), layer_fmt);
                crate::pixels_mut(&mut l)?
                    .try_write_region(Rect::from_xywh(0, 0, w, h), &px)
                    .map_err(|e| EngineError::Other(format!("not enough memory for the upscaled pixels ({e})")))?;
                let top = doc.layers.last().map(|l| l.id);
                let nid = crate::layer_place::insert_new(doc, top, l, crate::layer_place::Place::Above);
                *active = Some(nid);
                Ok(())
            })?;
        }
        Op::RemoveBackground => {
            let id = p.layer.ok_or_else(|| EngineError::Other("the layer is gone".into()))?;
            let (w, h) = (p.area.width(), p.area.height());
            let alpha: Vec<u8> = reply_rgba(reply, w, h)?.as_chunks::<4>().0.iter().map(|c| c[3]).collect();
            let mask_surface = Surface::from_interleaved(PixelFormat::GRAY8, p.area, &alpha);
            s.edit(Op::RemoveBackground.label(), |doc, _| {
                doc.layer(id).ok_or(EngineError::NoLayer(id))?;
                crate::extra_cmds::background_to_layer_for_mask(doc, id);
                let mask = crate::commands::mask_at_depth(LayerMask { surface: mask_surface, ..LayerMask::reveal_all() }, doc.depth)?;
                doc.layer_mut(id).ok_or(EngineError::NoLayer(id))?.mask = Some(mask);
                Ok(())
            })?;
        }
        Op::Subject(mode) | Op::Object(mode) => {
            let (w, h) = (p.area.width(), p.area.height());
            let mask: Vec<u8> = reply_rgba(reply, w, h)?.as_chunks::<4>().0.iter().map(|c| c[3]).collect();
            if mask.iter().all(|v| *v < 128) {
                return Err(EngineError::Other("The model found nothing to select".into()));
            }
            // A picked thing replaces the box it was picked with.
            let region = Region { bbox: p.area, mask };
            s.edit(p.op.label(), |doc, _| {
                doc.selection = combine_region(doc.selection.as_ref(), Some(&region), mode);
                Ok(())
            })?;
        }
    }
    Ok(if provider.is_empty() { format!("{} done", p.op.label()) } else { format!("{} done ({provider})", p.op.label()) })
}

pub fn specs() -> Vec<CommandSpec> {
    vec![
        CommandSpec {
            id: "ai.fill",
            label: "Fill from Surroundings (AI)",
            menu: &["Edit"],
            shortcut: None,
            params: r##"{} → {status,request} (the local LaMa continues the surroundings over the selection; the result arrives as a new masked layer)"##,
            enabled: fill_enabled,
            run: generative_fill,
            journal: false,
        },
        CommandSpec {
            id: "ai.expand",
            label: "Expand Canvas (AI)…",
            menu: &["Image"],
            shortcut: None,
            params: r##"{"pixels":8..4096=256} → {status,request} (grows the canvas by `pixels` on every side and fills the border with the local LaMa, band by band)"##,
            enabled: doc_enabled,
            run: generative_expand,
            journal: false,
        },
        CommandSpec {
            id: "ai.upscale",
            label: "Enlarge (AI)…",
            menu: &["Image"],
            shortcut: None,
            params: r##"{"scale":2|4=2} → {status,request} (a new document with the image enlarged by the local Real-ESRGAN, at most 2048 px in)"##,
            enabled: doc_enabled,
            run: upscale,
            journal: false,
        },
        CommandSpec {
            id: "ai.removeBackground",
            label: "Remove Background (AI)",
            menu: &["Layer"],
            shortcut: None,
            params: r##"{} → {status,request} (a layer mask on the active pixel layer from the local BiRefNet cut-out)"##,
            enabled: layer_enabled,
            run: remove_background,
            journal: false,
        },
        CommandSpec {
            id: "ai.selectSubject",
            label: "Select Subject (AI)",
            menu: &["Select"],
            shortcut: None,
            params: r##"{"mode":"replace|add|subtract|intersect"="replace"} → {status,request} (the subject of the visible image as a soft-edged selection, from the local BiRefNet)"##,
            enabled: doc_enabled,
            run: select_subject,
            journal: false,
        },
        CommandSpec {
            id: "ai.selectObject",
            label: "Select Object (AI)",
            menu: &["Select"],
            shortcut: None,
            params: r##"{"mode":"replace|add|subtract|intersect"="replace"} → {status,request} (the outline of the thing inside the current selection's box, from the local SAM 2.1)"##,
            enabled: fill_enabled,
            run: select_object,
            journal: false,
        },
        CommandSpec {
            id: "ai.objectMatte",
            label: "Object Aware",
            menu: &[],
            shortcut: None,
            params: r##"{…select.refineEdge params} → {status,request} (Select and Mask's Object Aware; the local BiRefNet's matte around the selection comes back in ai.status as a `matte` edit for select.refineEdge's `edits`)"##,
            enabled: doc_enabled,
            run: object_matte,
            journal: false,
        },
        CommandSpec {
            id: "ai.cancel",
            label: "Cancel AI Request",
            menu: &[],
            shortcut: None,
            params: "{} → {cancelled} (stops the running AI request and its model; the document stays as it is)",
            enabled: always,
            run: |s, _| Ok(json!({"cancelled": s.ai.cancel()})),
            journal: false,
        },
        CommandSpec {
            id: "ai.status",
            label: "AI Request Status",
            menu: &[],
            shortcut: None,
            params: "{}",
            enabled: always,
            run: |s, _| {
                let done = poll(s);
                Ok(json!({
                    "supported": s.ai.request.is_some(),
                    "running": s.ai.running(),
                    "seconds": s.ai.seconds(),
                    "matte": s.ai.matte.as_ref().map(|(_, e)| e),
                    "finished": done.map(|r| match r { Ok(m) => json!({"ok": m}), Err(e) => json!({"error": e}) }),
                }))
            },
            journal: false,
        },
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex, mpsc};

    type Sent = Arc<Mutex<Vec<Value>>>;

    /// A session whose transport records each body and answers with `answer(body)`.
    fn session(answer: impl Fn(&Value) -> AiResult + Send + 'static) -> (Session, Sent) {
        let mut s = Session::new();
        let sent: Sent = Arc::default();
        let log = sent.clone();
        s.ai.request = Some(Box::new(move |body: Value, _| {
            let (tx, rx) = mpsc::channel();
            let _ = tx.send(answer(&body));
            log.lock().unwrap().push(body);
            Ok(rx)
        }));
        (s, sent)
    }

    fn png_of(w: u32, h: u32, rgba: [u8; 4]) -> String {
        png(w, h, ChannelLayout::Rgba, rgba.repeat((w * h) as usize)).unwrap()
    }

    #[test]
    fn fill_sends_the_area_and_mask_and_adds_a_masked_layer() {
        let (mut s, sent) = session(|b| {
            let img = photal_codecs::decode(&base64::engine::general_purpose::STANDARD.decode(b["image"].as_str().unwrap()).unwrap()).unwrap();
            Ok(json!({"image": png_of(img.width(), img.height(), [255, 0, 0, 255]), "provider": "fake"}))
        });
        s.execute("file.new", json!({"width": 200, "height": 100})).unwrap();
        assert!(s.execute("ai.fill", json!({})).is_err(), "no selection");
        s.execute("select.all", json!({})).unwrap();
        s.execute("ai.fill", json!({})).unwrap();
        let body = sent.lock().unwrap()[0].clone();
        assert_eq!(body["op"], "inpaint");
        assert!(body["mask"].is_string());
        let layers_before = s.active().unwrap().doc.layers.len();
        let done = poll(&mut s).unwrap().unwrap();
        assert!(done.contains("fake"), "{done}");
        let d = s.active().unwrap();
        assert_eq!(d.doc.layers.len(), layers_before + 1);
        let top = d.doc.layers.last().unwrap();
        assert_eq!(top.name, "Fill from Surroundings (AI)");
        assert!(top.mask.is_some(), "masked by the selection");
    }

    #[test]
    fn a_cancelled_request_stops_its_models_and_leaves_the_document() {
        let mut s = Session::new();
        type Given = Option<(Stop, mpsc::Sender<AiResult>)>;
        let given: Arc<Mutex<Given>> = Arc::default();
        let log = given.clone();
        s.ai.request = Some(Box::new(move |_, stop| {
            let (tx, rx) = mpsc::channel();
            *log.lock().unwrap() = Some((stop, tx));
            Ok(rx)
        }));
        s.execute("file.new", json!({"width": 64, "height": 64})).unwrap();
        let steps = s.active().unwrap().history.entries().len();
        assert_eq!(s.execute("ai.cancel", json!({})).unwrap()["cancelled"], false);
        s.execute("ai.upscale", json!({"scale": 4})).unwrap();
        assert!(s.ai.busy() && s.ai.seconds().is_some());
        assert_eq!(s.execute("ai.cancel", json!({})).unwrap()["cancelled"], true);
        let (stop, tx) = given.lock().unwrap().take().unwrap();
        assert!(stop.load(Ordering::Relaxed));
        let _ = tx.send(Ok(json!({"image": png_of(128, 128, [1, 2, 3, 255])})));
        assert!(poll(&mut s).is_none() && !s.ai.busy(), "a late answer is thrown away");
        assert_eq!((s.docs.len(), s.active().unwrap().history.entries().len()), (1, steps));
        assert!(s.execute("ai.upscale", json!({"scale": 3})).is_err());
    }

    #[test]
    fn expand_grows_the_canvas_and_keeps_the_original_pixels() {
        let (mut s, sent) = session(|b| {
            let img = photal_codecs::decode(&base64::engine::general_purpose::STANDARD.decode(b["image"].as_str().unwrap()).unwrap()).unwrap();
            Ok(json!({"image": png_of(img.width(), img.height(), [0, 0, 255, 255])}))
        });
        s.execute("file.new", json!({"width": 100, "height": 80})).unwrap();
        s.execute("ai.expand", json!({"pixels": 20})).unwrap();
        assert_eq!(sent.lock().unwrap()[0]["op"], "outpaint");
        poll(&mut s).unwrap().unwrap();
        let d = s.active().unwrap();
        assert_eq!((d.doc.size.width, d.doc.size.height), (140, 120));
        let top = d.doc.layers.last().unwrap();
        let px = crate::allocation::read_region(top.surface().unwrap(), Rect::from_xywh(70, 60, 1, 1), "test").unwrap();
        assert_eq!(*px.last().unwrap(), 0.0, "the original area of the new layer is empty");
    }

    /// Object Aware: a rough box around a disc comes back as an edit that puts the edge on the disc, in one step; a
    /// matte of something else is refused.
    #[test]
    fn object_aware_puts_the_edge_on_the_object() {
        let disc = |x: f32, y: f32| (x - 100.0).hypot(y - 100.0) < 60.0;
        let found = Arc::new(Mutex::new(true));
        let answer = found.clone();
        let (mut s, sent) = session(move |b| {
            let img = photal_codecs::decode(&base64::engine::general_purpose::STANDARD.decode(b["image"].as_str().unwrap()).unwrap()).unwrap();
            let (w, h) = (img.width(), img.height());
            // The crop is 32 px around the 124 px box: 188 px a side from (6, 6).
            let k = 188.0 / w as f32;
            let px = (0..w * h)
                .flat_map(|i| {
                    let on = disc(6.0 + ((i % w) as f32 + 0.5) * k, 6.0 + ((i / w) as f32 + 0.5) * k);
                    [9, 9, 9, if on && *answer.lock().unwrap() { 255 } else { 0 }]
                })
                .collect();
            Ok(json!({"image": png(w, h, ChannelLayout::Rgba, px).unwrap()}))
        });
        s.execute("file.new", json!({"width": 200, "height": 200})).unwrap();
        assert!(s.execute("ai.objectMatte", json!({})).is_err(), "no selection");
        s.execute("select.rect", json!({"x": 38, "y": 38, "width": 124, "height": 124, "ellipse": true})).unwrap();
        s.execute("ai.objectMatte", json!({})).unwrap();
        assert_eq!(sent.lock().unwrap()[0]["op"], "remove-background");
        poll(&mut s).unwrap().unwrap();
        let edit = s.ai.matte.take().unwrap().1;
        assert_eq!((edit["tool"].as_str(), &edit["rect"]), (Some("matte"), &json!([6.0, 6.0, 188.0, 188.0])));
        let before = s.active().unwrap().doc.selection.clone().unwrap();
        s.execute("select.refineEdge", json!({"edits": [edit]})).unwrap();
        let after = s.active().unwrap().doc.selection.clone().unwrap();
        let at = |m: &Surface, x, y| m.sample_channel(x, y, 0);
        assert!(at(&before, 160, 100) > 0.9 && at(&after, 160, 100) < 0.5, "the rim is gone");
        assert!(at(&after, 157, 100) > 0.9 && at(&after, 100, 100) > 0.99 && at(&after, 150, 150) < 0.1);
        assert!(s.undo());
        *found.lock().unwrap() = false;
        s.execute("ai.objectMatte", json!({})).unwrap();
        assert!(poll(&mut s).unwrap().unwrap_err().contains("did not find"));
        assert!(s.ai.matte.is_none());
    }

    #[test]
    fn remove_background_masks_the_layer_from_the_cut_out_alpha() {
        let (mut s, _) = session(|b| {
            let img = photal_codecs::decode(&base64::engine::general_purpose::STANDARD.decode(b["image"].as_str().unwrap()).unwrap()).unwrap();
            Ok(json!({"image": png_of(img.width(), img.height(), [10, 10, 10, 0])}))
        });
        s.execute("file.new", json!({"width": 64, "height": 64})).unwrap();
        s.execute("ai.removeBackground", json!({})).unwrap();
        poll(&mut s).unwrap().unwrap();
        let d = s.active().unwrap();
        assert!(d.doc.layers.iter().any(|l| l.mask.is_some()));
    }

    /// Every pixel of the reply left of `x` (of 1) is opaque.
    fn left_part(b: &Value, x: f32) -> AiResult {
        let img = photal_codecs::decode(&base64::engine::general_purpose::STANDARD.decode(b["image"].as_str().unwrap()).unwrap()).unwrap();
        let (w, h) = (img.width(), img.height());
        let row: Vec<u8> = (0..w).flat_map(|i| [9, 9, 9, if (i as f32) < x * w as f32 { 255 } else { 0 }]).collect();
        Ok(json!({"image": png(w, h, ChannelLayout::Rgba, row.repeat(h as usize)).unwrap()}))
    }

    #[test]
    fn select_subject_makes_the_cut_out_the_selection() {
        let (mut s, sent) = session(|b| left_part(b, 0.25));
        s.execute("file.new", json!({"width": 400, "height": 200})).unwrap();
        let steps = s.active().unwrap().history.entries().len();
        s.execute("ai.selectSubject", json!({})).unwrap();
        assert_eq!(sent.lock().unwrap()[0]["op"], "remove-background");
        poll(&mut s).unwrap().unwrap();
        let d = s.active().unwrap();
        let b = d.doc.selection.as_ref().unwrap().content_bounds();
        assert!((b.x0, b.y0, b.y1) == (0, 0, 200) && (99..=102).contains(&b.x1), "{b:?}");
        assert_eq!(d.history.entries().len(), steps + 1, "one step");
        assert!(s.execute("ai.selectSubject", json!({"mode": "sideways"})).is_err());
    }

    #[test]
    fn select_object_sends_the_box_and_replaces_it_with_the_thing() {
        let (mut s, sent) = session(|b| left_part(b, 0.5));
        s.execute("file.new", json!({"width": 1000, "height": 1000})).unwrap();
        assert!(s.execute("ai.selectObject", json!({})).is_err(), "no box yet");
        s.execute("select.rect", json!({"x": 400, "y": 400, "width": 400, "height": 400})).unwrap();
        s.execute("ai.selectObject", json!({})).unwrap();
        let body = sent.lock().unwrap()[0].clone();
        assert_eq!((body["op"].as_str(), &body["box"]), (Some("select-object"), &json!([200.0, 200.0, 600.0, 600.0])), "in the sent picture");
        poll(&mut s).unwrap().unwrap();
        let b = s.active().unwrap().doc.selection.as_ref().unwrap().content_bounds();
        assert_eq!((b.x0, b.y0, b.y1), (200, 200, 1000), "the box itself is gone");
        assert!((599..=602).contains(&b.x1), "{b:?}");
    }

    #[test]
    fn a_model_that_finds_nothing_leaves_the_selection() {
        let (mut s, _) = session(|b| left_part(b, 0.0));
        s.execute("file.new", json!({"width": 64, "height": 64})).unwrap();
        s.execute("select.all", json!({})).unwrap();
        s.execute("ai.selectObject", json!({})).unwrap();
        assert!(poll(&mut s).unwrap().is_err());
        assert!(s.active().unwrap().doc.selection.is_some());
    }

    #[test]
    fn failures_and_missing_transport_are_reported() {
        let mut s = Session::new();
        s.execute("file.new", json!({"width": 32, "height": 32})).unwrap();
        assert!(s.execute("ai.upscale", json!({})).is_err(), "no transport");
        let (mut s, _) = session(|_| Err("no image platform answered".into()));
        s.execute("file.new", json!({"width": 32, "height": 32})).unwrap();
        s.execute("ai.upscale", json!({})).unwrap();
        assert!(s.execute("ai.upscale", json!({})).is_err(), "one request at a time");
        assert_eq!(poll(&mut s), Some(Err("no image platform answered".into())));
        assert!(!s.ai.busy());
    }

    #[test]
    fn every_command_names_its_model() {
        for spec in specs().iter().filter(|c| !["ai.cancel", "ai.status"].contains(&c.id)) {
            assert!(model_of(spec.id, &json!({})).is_some(), "{}", spec.id);
        }
        assert_eq!(model_of("ai.upscale", &json!({"scale": 4})).unwrap().id, "upscale4");
        assert!(model_of("file.new", &json!({})).is_none());
    }

    #[test]
    fn send_size_stays_in_bounds() {
        assert_eq!(send_size(4000, 2000), (1536, 768));
        assert_eq!(send_size(100, 50), (768, 384));
        assert_eq!(send_size(800, 600), (800, 600));
    }
}
