//! IbnKabed build: draws a laid-out `design` with the app's own commands, so every element is a
//! live, named layer: type, shapes, embedded pictures with vector masks, and layer styles.

use std::collections::BTreeMap;

use photal_automation::Headless;
use photal_text::TextLayout;
use serde_json::{Value, json};

use super::finish::{self, hex};
use super::layout::{Placed, Rect};
use super::spec::{Element, Gradient, Group, Kind, Len, Paint, Picture, Rgba, Shadow, Shape, ShapeBox, Spec, Stroke, Text, Texture};
use super::text::{Prepared, Setter, bearing};
use crate::error::{CliError, Result};
use crate::ibnkabed_pixels::Folder;
use crate::ibnkabed_pixels as px;

/// What the checker needs from the drawing.
#[derive(Default)]
pub(super) struct Drawn {
    /// Element id to its type layer.
    pub(super) type_layers: BTreeMap<usize, u64>,
    /// Element id to how much its picture was enlarged (1 = its own pixels). The background is `usize::MAX`.
    pub(super) enlarged: BTreeMap<usize, f64>,
}

/// The layers an element became: the ones at the top level, and every one that can be turned.
#[derive(Default)]
struct Layers {
    top: Vec<u64>,
    leaves: Vec<u64>,
}

impl Layers {
    fn add(&mut self, other: Self) {
        self.top.extend(other.top);
        self.leaves.extend(other.leaves);
    }

    fn one(id: u64) -> Self {
        Self { top: vec![id], leaves: vec![id] }
    }
}

pub(super) struct Builder<'a> {
    pub(super) h: &'a mut Headless,
    pub(super) spec: &'a Spec,
    pub(super) placed: &'a BTreeMap<usize, Placed>,
    pub(super) texts: &'a BTreeMap<usize, Prepared>,
    pub(super) drawn: Drawn,
    /// This run's own files.
    pub(super) folder: &'a Folder,
    /// The textures brought in so far: name and tint to the pattern's id.
    pub(super) textures: BTreeMap<String, String>,
}

fn rgba(c: Rgba) -> Value {
    json!(c)
}

fn gradient(g: &Gradient) -> Value {
    let stops: Vec<Value> = g.stops.iter().map(|(t, c)| json!([t, hex(*c)])).collect();
    let opacity: Vec<Value> = g.stops.iter().map(|(t, c)| json!([t, c[3]])).collect();
    let offset = [g.center[0] - 0.5, g.center[1] - 0.5];
    json!({"stops": stops, "opacityStops": opacity, "angle": if g.radial { 0.0 } else { g.angle }, "style": if g.radial { "radial" } else { "linear" },
           "scale": g.scale, "offset": if g.radial { offset } else { [0.0, 0.0] }, "dither": true, "align": true})
}

fn paint(p: &Paint) -> Value {
    match p {
        Paint::Solid(c) => rgba(*c),
        Paint::Gradient(g) => json!({"gradient": gradient(g)}),
    }
}

/// Corner radii that fit the box.
fn radii(r: &[Len; 4], b: Rect) -> [f64; 4] {
    let short = b.w.min(b.h);
    r.map(|l| l.of(short).clamp(0.0, short / 2.0))
}

fn is_square(r: &[f64; 4]) -> bool {
    r.iter().all(|v| *v < 0.01)
}

impl Builder<'_> {
    fn run(&mut self, id: &str, params: Value) -> Result<Value> {
        self.h.command_run(id, params).map_err(|source| CliError::Command { id: id.into(), source })
    }

    /// Runs a command that makes a layer, above everything made so far.
    fn make(&mut self, id: &str, params: Value) -> Result<(u64, Value)> {
        self.run("layer.selectTop", json!({}))?;
        let r = self.run(id, params)?;
        let layer = r["layer"].as_u64().ok_or_else(|| CliError::Other(format!("`{id}` made no layer")))?;
        Ok((layer, r))
    }

    pub(super) fn all(&mut self) -> Result {
        let s = self.spec;
        let b = &s.background;
        let clear = b.color[3] < 1.0;
        let ground = if clear { "transparent".to_string() } else { hex(b.color) };
        self.run("file.new", json!({"width": s.size[0], "height": s.size[1], "resolution": s.dpi, "background": ground}))?;
        let canvas = Rect::new(0.0, 0.0, s.size[0], s.size[1]);
        if clear && b.color[3] > 0.0 {
            self.shape_layer("Background colour", &rect_shape(), canvas, [0.0; 4], Some(&Paint::Solid(b.color)), None)?;
        }
        if let Some(g) = &b.gradient {
            self.shape_layer("Background gradient", &rect_shape(), canvas, [0.0; 4], Some(&Paint::Gradient(g.clone())), None)?;
        }
        if let Some(p) = &b.picture {
            let (_, k) = self.picture_layer("Background picture", p, canvas, true)?;
            if !p.vector {
                self.drawn.enlarged.insert(usize::MAX, k);
            }
        }
        if let Some(t) = &b.texture {
            self.texture_layer("Background texture", t, &rect_shape(), canvas, [0.0; 4])?;
        }
        if let Some(p) = &b.scrim {
            self.shape_layer("Background scrim", &rect_shape(), canvas, [0.0; 4], Some(p), None)?;
        }
        for e in &s.elements {
            self.element(e)?;
        }
        Ok(())
    }

    fn element(&mut self, e: &Element) -> Result<Layers> {
        let Some(placed) = self.placed.get(&e.id) else { return Ok(Layers::default()) };
        let rect = placed.rect;
        let mut layers = match &e.kind {
            Kind::Text(t) => self.text(e, t, placed)?,
            Kind::Picture(p) => self.picture(e, p, rect)?,
            Kind::Shape(s) => self.shape(e, s, rect)?,
            Kind::Group(g) => self.group(e, g, rect)?,
        };
        if e.clipped {
            // One layer has to stand for it before it can be clipped.
            let many = layers.top.len() > 1;
            if let Some(top) = self.gathered(&mut layers, &e.name, many)? {
                self.run("layer.createClippingMask", json!({"layer": top}))?;
            }
        }
        if let Some(top) = self.gathered(&mut layers, &e.name, !e.clipped && matches!(e.kind, Kind::Group(_)))?
            && (e.opacity < 1.0 || e.blend.is_some())
        {
            let mut props = json!({"layer": top, "opacity": e.opacity});
            if let Some(b) = &e.blend {
                props["blend"] = json!(b.replace('-', " ").replace("linear dodge", "linear dodge (add)"));
            }
            self.run("layer.setProps", props)?;
        }
        if e.rotate != 0.0 && !layers.leaves.is_empty() {
            // CSS turns clockwise, and so does the engine.
            self.run("edit.transform", json!({"layers": layers.leaves, "rotate": e.rotate, "reference": [rect.x + rect.w / 2.0, rect.y + rect.h / 2.0]}))?;
        }
        Ok(layers)
    }

    /// Puts an element's layers in one group named after it; the id that stands for the element.
    fn gathered(&mut self, layers: &mut Layers, name: &str, always: bool) -> Result<Option<u64>> {
        match layers.top.as_slice() {
            [] => return Ok(None),
            [one] if !always => return Ok(Some(*one)),
            _ => {}
        }
        for (i, id) in layers.top.iter().enumerate() {
            let mode = if i == 0 { "replace" } else { "add" };
            self.run("layer.select", json!({"layer": id, "mode": mode}))?;
        }
        let g = self.run("layer.groupLayers", json!({"name": name}))?["layer"].as_u64();
        layers.top = g.into_iter().collect();
        Ok(g)
    }

    fn shadow(&mut self, layer: u64, s: &Shadow) -> Result {
        let (far, angle) = finish::from(s, 90.0);
        self.run(
            "layer.layerStyle.dropShadow",
            json!({"layer": layer, "color": hex(s.color), "opacity": s.opacity * s.color[3], "blend": "normal", "angle": angle, "useGlobalLight": false,
                   "distance": far, "spread": s.spread, "size": s.blur.min(250.0)}),
        )?;
        Ok(())
    }

    fn effects(&mut self, layer: u64, shadow: Option<&Shadow>, stroke: Option<&Stroke>) -> Result {
        if let Some(s) = shadow {
            self.shadow(layer, s)?;
        }
        if let Some(s) = stroke {
            self.run(
                "layer.layerStyle.stroke",
                json!({"layer": layer, "size": s.width, "position": s.position, "color": hex(s.color), "opacity": s.color[3] * 100.0, "blend": "normal"}),
            )?;
        }
        Ok(())
    }

    /// The element's finish and the single parts it names.
    fn body(&mut self, layer: u64, e: &Element, rect: Rect) -> Result {
        let short = self.spec.size[0].min(self.spec.size[1]);
        let stroke = e.stroke.as_ref().map(|s| (s.color, s.width));
        for (id, mut params) in finish::styles(&e.fx, &e.kind, e.shadow.is_some(), stroke, rect, short, self.spec.light) {
            params["layer"] = json!(layer);
            self.run(id, params)?;
        }
        Ok(())
    }

    // ------------------------------------------------------------ shapes

    fn shape_layer(&mut self, name: &str, s: &Shape, b: Rect, r: [f64; 4], fill: Option<&Paint>, stroke: Option<&Stroke>) -> Result<(u64, Value)> {
        let mut p = json!({"rect": [b.x, b.y, b.w, b.h], "fill": fill.map_or(Value::Null, paint), "stroke": null, "name": name});
        if let Some(s) = stroke {
            p["stroke"] = json!({"width": s.width, "color": rgba(s.color), "opacity": 100, "align": s.position, "cap": if s.round { "round" } else { "butt" }, "join": if s.round { "round" } else { "miter" }});
        }
        let (kind, extra) = match s.kind.as_str() {
            "rect" | "line" if is_square(&r) => ("rect", json!({})),
            "rect" | "line" => ("roundedRect", json!({"radii": r})),
            "ellipse" => ("ellipse", json!({})),
            "circle" => {
                let side = b.w.min(b.h);
                ("ellipse", json!({"rect": [b.x + (b.w - side) / 2.0, b.y + (b.h - side) / 2.0, side, side]}))
            }
            "triangle" => ("polygon", json!({"sides": 3, "cornerRadius": r[0]})),
            "polygon" => ("polygon", json!({"sides": s.sides, "cornerRadius": r[0]})),
            "star" => ("star", json!({"sides": s.sides, "starRatio": s.ratio, "cornerRadius": r[0]})),
            "path" => {
                let Some(o) = &s.outline else { return Err(CliError::Other("a free shape without its path".into())) };
                let ([x, y, w, h], mut path) = (o.bounds, o.path.clone());
                let (kx, ky) = (b.w / w, b.h / h);
                for k in path.subpaths.iter_mut().flat_map(|s| s.knots.iter_mut()) {
                    for q in [&mut k.anchor, &mut k.in_ctrl, &mut k.out_ctrl] {
                        (q.x, q.y) = (b.x + (q.x - x) * kx, b.y + (q.y - y) * ky);
                    }
                }
                ("path", json!({"path": photal_engine::vector_cmds::path_json(&path)}))
            }
            preset => {
                p["preset"] = json!(preset);
                return self.make("shape.presets.place", p);
            }
        };
        p["kind"] = json!(kind);
        if let (Some(into), Some(more)) = (p.as_object_mut(), extra.as_object()) {
            into.extend(more.clone());
        }
        self.make("shape.create", p)
    }

    /// The outline of a shape, made by the engine and taken from a layer that does not stay.
    fn outline(&mut self, s: &Shape, b: Rect, r: [f64; 4]) -> Result<Value> {
        let (id, info) = self.shape_layer("outline", s, b, r, Some(&Paint::Solid([0.0, 0.0, 0.0, 1.0])), None)?;
        self.run("layer.delete", json!({"layer": id}))?;
        Ok(info["path"].clone())
    }

    fn shape(&mut self, e: &Element, s: &ShapeBox, rect: Rect) -> Result<Layers> {
        let (mut id, _) = self.shape_layer(&e.name, &s.shape, rect, radii(&s.radius, rect), s.fill.as_ref(), e.stroke.as_ref())?;
        if let (Some((name, _)), None, Some(_)) = (e.fx.finish, &s.fill, &e.stroke)
            && let Some(color) = finish::metal_line(name, self.spec.light)
        {
            self.run("shape.edit", json!({"layer": id, "stroke": {"color": color}}))?;
        }
        if s.blur > 0.0 {
            let r = self.run("layer.smartObjects.convertToSmartObject", json!({"layer": id}))?;
            id = r["layer"].as_u64().unwrap_or(id);
            self.run("layer.select", json!({"layer": id}))?;
            self.run("filter.blur.gaussianBlur", json!({"radius": s.blur.clamp(0.1, 1000.0)}))?;
        }
        self.effects(id, e.shadow.as_ref(), None)?;
        self.body(id, e, rect)?;
        let mut layers = Layers::one(id);
        if let Some(t) = &e.texture {
            let over = self.texture_layer(&format!("{} texture", e.name), t, &s.shape, rect, radii(&s.radius, rect))?;
            layers.add(Layers::one(over));
        }
        Ok(layers)
    }

    /// The pattern of a texture, brought in once: tinted copies are patterns of their own.
    fn pattern(&mut self, t: &Texture) -> Result<String> {
        let key = t.tint.map_or_else(|| t.name.clone(), |c| format!("{} {}", t.name, hex(c)));
        if let Some(id) = self.textures.get(&key) {
            return Ok(id.clone());
        }
        let mut src = t.src.clone();
        if let Some(c) = t.tint {
            let mut tile = px::open_rgba(&src)?;
            // The colour takes the place of the tile's own; its light and dark stay, around the tile's middle.
            let light = |p: &image::Rgba<u8>| f64::from(p.0[0]) * 0.299 + f64::from(p.0[1]) * 0.587 + f64::from(p.0[2]) * 0.114;
            let seen: f64 = tile.pixels().map(|p| f64::from(p.0[3])).sum::<f64>().max(1.0);
            let mean = (tile.pixels().map(|p| light(p) * f64::from(p.0[3])).sum::<f64>() / seen).max(1.0);
            for p in tile.pixels_mut() {
                let k = light(p) / mean;
                for (v, c) in p.0.iter_mut().zip(c) {
                    *v = (c * 255.0 * k).round().clamp(0.0, 255.0) as u8;
                }
            }
            src = self.folder.path(&format!("tile-{}.png", self.textures.len()));
            px::save(&tile, &src)?;
        }
        let pat = self.folder.path(&format!("tile-{}.pat", self.textures.len()));
        let mut own = Headless::trusted_local();
        own.open(&src)?;
        let mut run = |id: &str, p: Value| own.command_run(id, p).map_err(|source| CliError::Command { id: id.into(), source });
        let id = run("edit.definePattern", json!({"name": key}))?["pattern"].clone();
        run("pattern.export", json!({"path": pat, "patterns": [id]}))?;
        let got = self.run("pattern.import", json!({"path": pat}))?;
        let id = got["imported"][0].as_str().ok_or_else(|| CliError::Other(format!("the texture {key} did not become a pattern")))?.to_string();
        self.textures.insert(key, id.clone());
        Ok(id)
    }

    /// The texture as a pattern layer of its own, seen inside the shape alone.
    fn texture_layer(&mut self, name: &str, t: &Texture, s: &Shape, b: Rect, r: [f64; 4]) -> Result<u64> {
        let pattern = self.pattern(t)?;
        let path = self.outline(s, b, r)?;
        let (id, _) = self.make("layer.newFillLayer.pattern", json!({"pattern": pattern, "scale": t.scale, "path": path}))?;
        let mut props = json!({"layer": id, "name": name, "opacity": t.opacity});
        if let Some(b) = &t.blend {
            props["blend"] = json!(b.replace('-', " ").replace("linear dodge", "linear dodge (add)"));
        }
        self.run("layer.setProps", props)?;
        Ok(id)
    }

    fn group(&mut self, e: &Element, g: &Group, rect: Rect) -> Result<Layers> {
        let mut layers = Layers::default();
        let r = radii(&g.radius, rect);
        if g.fill.is_some() || e.stroke.is_some() {
            let (id, _) = self.shape_layer(&format!("{} box", e.name), &rect_shape(), rect, r, g.fill.as_ref(), e.stroke.as_ref())?;
            self.effects(id, e.shadow.as_ref(), None)?;
            self.body(id, e, rect)?;
            layers.add(Layers::one(id));
            if let Some(t) = &e.texture {
                let over = self.texture_layer(&format!("{} texture", e.name), t, &rect_shape(), rect, r)?;
                layers.add(Layers::one(over));
            }
        }
        let mut inside = Layers::default();
        for c in &g.children {
            inside.add(self.element(c)?);
        }
        if g.clip && !inside.top.is_empty() {
            // Only the content is cut to the box: its shadow stays outside.
            let path = self.outline(&rect_shape(), rect, r)?;
            if let Some(id) = self.gathered(&mut inside, &format!("{} content", e.name), true)? {
                self.run("layer.vectorMask.add", json!({"layer": id, "path": path}))?;
            }
        }
        layers.add(inside);
        Ok(layers)
    }

    // ------------------------------------------------------------ pictures

    /// Embeds a picture over `b`; also how much it was enlarged.
    fn picture_layer(&mut self, name: &str, p: &Picture, b: Rect, canvas: bool) -> Result<(u64, f64)> {
        let [nw, nh] = p.natural;
        let exact = |v: f64| (v - v.round()).abs() < 1e-6;
        let fits = (b.w / nw).max(b.h / nh);
        let sharp = (fits - 1.0).abs() < 1e-9 || (exact(nw * fits) && exact(nh * fits) && fits > 1.0);
        // Scaling softens the outermost pixels and blurring pulls the outside in, so a cover reaches past its box.
        let spare = if p.contain { 0.0 } else { p.blur * 3.0 + if sharp { 0.0 } else { (b.w.min(b.h) * 0.02).clamp(1.0, 3.0) } };
        let (bw, bh) = (b.w + spare * 2.0, b.h + spare * 2.0);
        let k = if p.contain { (b.w / nw).min(b.h / nh) } else { (bw / nw).max(bh / nh) };
        let (w, h) = (nw * k, nh * k);
        let (cx, cy) = (b.x + b.w / 2.0 + (w - bw) * (0.5 - p.focus[0]), b.y + b.h / 2.0 + (h - bh) * (0.5 - p.focus[1]));
        let src = p.src.to_string_lossy().into_owned();
        let place = |scale: f64| json!({"path": src, "scale": scale, "center": [cx, cy], "smartObject": true, "fit": false, "frame": false});
        let (mut id, r) = self.make("file.placeEmbedded", place(k * 100.0))?;
        // The engine may scale by the file's own resolution: what counts here is pixels.
        let got = r["bounds"].as_array().and_then(|a| Some(a.get(2)?.as_f64()? - a.first()?.as_f64()?)).unwrap_or(w);
        if got > 0.0 && (got / w - 1.0).abs() > 0.002 && (got - w).abs() > 0.6 {
            self.run("layer.delete", json!({"layer": id}))?;
            id = self.make("file.placeEmbedded", place(k * 100.0 * w / got))?.0;
        }
        self.run("layer.setProps", json!({"layer": id, "name": name}))?;
        if p.blur > 0.0 {
            self.run("layer.select", json!({"layer": id}))?;
            self.run("filter.blur.gaussianBlur", json!({"radius": p.blur.clamp(0.1, 1000.0)}))?;
        }
        let r = radii(&p.radius, b);
        let spills = !p.contain && (w > b.w + 0.01 || h > b.h + 0.01) && !canvas;
        if let Some(m) = &p.mask {
            let path = self.outline(m, b, r)?;
            self.run("layer.vectorMask.add", json!({"layer": id, "path": path}))?;
        } else if spills || !is_square(&r) {
            let seen = if p.contain { Rect::new(cx - w / 2.0, cy - h / 2.0, w, h) } else { b };
            let path = self.outline(&rect_shape(), seen, r)?;
            self.run("layer.vectorMask.add", json!({"layer": id, "path": path}))?;
        }
        Ok((id, k))
    }

    fn picture(&mut self, e: &Element, p: &Picture, rect: Rect) -> Result<Layers> {
        let (id, k) = self.picture_layer(&e.name, p, rect, false)?;
        if !p.vector {
            self.drawn.enlarged.insert(e.id, k);
        }
        if let Some(c) = p.tint {
            self.run("layer.layerStyle.colorOverlay", json!({"layer": id, "color": hex(c), "opacity": c[3] * 100.0, "blend": "normal"}))?;
        }
        self.effects(id, e.shadow.as_ref(), e.stroke.as_ref())?;
        self.body(id, e, rect)?;
        let mut layers = Layers::one(id);
        if let Some(o) = &p.overlay {
            let shape = p.mask.clone().unwrap_or_else(rect_shape);
            let (over, _) = self.shape_layer(&format!("{} overlay", e.name), &shape, rect, radii(&p.radius, rect), Some(o), None)?;
            layers.add(Layers::one(over));
        }
        Ok(layers)
    }

    // ------------------------------------------------------------ type

    fn text(&mut self, e: &Element, t: &Text, placed: &Placed) -> Result<Layers> {
        let (Some(p), Some(s)) = (self.texts.get(&e.id), &placed.shaped) else { return Ok(Layers::default()) };
        let rect = placed.rect;
        let mut layers = Layers::default();
        let layout = {
            let mut engine = photal_text::shared().lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            Setter::new(&mut engine).layout(p, &s.text, s.size, placed.align, 72.0)
        };
        let anchor = rect.x + rect.w * (f64::from(placed.align) + 1.0) / 2.0;
        let x = anchor - bearing(&layout, placed.align, s.size);
        let top = rect.y + (rect.h - s.height) * (f64::from(t.valign) + 1.0) / 2.0;
        let y = (top + s.baseline).round();
        for (range, h) in &p.highlights {
            let below = s.height - s.baseline - s.leading * s.lines.saturating_sub(1) as f64;
            for (i, r) in marks(&layout, &s.text, range, s.size).into_iter().enumerate() {
                let line = r.2;
                let b = Rect::new(
                    x + r.0 - h.padding[1],
                    y + line - s.baseline - h.padding[0],
                    r.1 - r.0 + h.padding[1] * 2.0,
                    s.baseline + below + h.padding[0] * 2.0,
                )
                .whole();
                let round = [h.radius.min(b.w.min(b.h) / 2.0); 4];
                let (id, _) = self.shape_layer(&format!("{} highlight {}", e.name, i + 1), &rect_shape(), b, round, Some(&Paint::Solid(h.color)), None)?;
                layers.add(Layers::one(id));
            }
        }
        let pt = 72.0 / self.spec.dpi;
        let base = match &t.fill {
            Paint::Solid(c) => *c,
            Paint::Gradient(g) => g.stops.first().map_or([0.0, 0.0, 0.0, 1.0], |s| [s.1[0], s.1[1], s.1[2], 1.0]),
        };
        let style = |g: &super::text::Segment| {
            json!({"font": g.family, "weight": g.weight, "italic": g.italic, "size": s.size * g.scale * pt, "leading": s.leading * pt, "tracking": g.tracking,
                   "color": rgba(g.color.unwrap_or(base)), "underline": g.underline, "strikethrough": g.strike})
        };
        let align = ["left", "center", "right"][(placed.align + 1).clamp(0, 2) as usize];
        let mut params = json!({"x": x, "y": y, "text": s.text, "name": e.name, "align": align, "direction": if p.rtl { "rtl" } else { "ltr" }});
        if let (Some(into), Some(first)) = (params.as_object_mut(), p.segments.first().map(style).as_ref().and_then(Value::as_object)) {
            into.extend(first.clone());
        }
        let (id, _) = self.make("type.create", params)?;
        if p.segments.len() > 1 {
            let chars = |byte: usize| s.text.get(..byte).map_or(0, |t| t.chars().count());
            let runs: Vec<Value> = p
                .segments
                .iter()
                .map(|g| {
                    let mut r = style(g);
                    r["start"] = json!(chars(g.range.start));
                    r["end"] = json!(chars(g.range.end));
                    r
                })
                .collect();
            self.run("type.edit", json!({"layer": id, "runs": runs}))?;
        }
        self.effects(id, e.shadow.as_ref(), e.stroke.as_ref())?;
        if let Some(g) = &t.glow {
            self.run(
                "layer.layerStyle.outerGlow",
                json!({"layer": id, "color": hex(g.color), "opacity": g.opacity * g.color[3], "blend": "normal", "size": g.blur.min(250.0), "spread": g.spread}),
            )?;
        }
        if let Paint::Gradient(g) = &t.fill {
            let stops: Vec<Value> = g.stops.iter().map(|(t, c)| json!([t, hex(*c)])).collect();
            self.run(
                "layer.layerStyle.gradientOverlay",
                json!({"layer": id, "stops": stops, "angle": if g.radial { 0.0 } else { g.angle }, "scale": g.scale.clamp(10.0, 150.0), "style": if g.radial { "radial" } else { "linear" }, "blend": "normal", "opacity": 100}),
            )?;
        }
        self.body(id, e, rect)?;
        self.drawn.type_layers.insert(e.id, id);
        layers.add(Layers::one(id));
        Ok(layers)
    }
}

fn rect_shape() -> Shape {
    Shape { kind: "rect".into(), sides: 4, ratio: 0.5, outline: None }
}

/// Where a range of the text lies: (left, right, baseline) of each unbroken stretch, in text space.
fn marks(layout: &TextLayout, text: &str, range: &std::ops::Range<usize>, size: f64) -> Vec<(f64, f64, f64)> {
    let mut out = Vec::new();
    for (i, line) in layout.lines.iter().enumerate() {
        let mut parts: Vec<(f64, f64)> = layout
            .clusters
            .iter()
            .filter(|c| c.line == i && c.range.start >= range.start && c.range.start < range.end)
            .filter(|c| !text.get(c.range.clone()).unwrap_or("").trim().is_empty())
            .map(|c| (f64::from(c.x), f64::from(c.x + c.advance)))
            .collect();
        parts.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut joined: Vec<(f64, f64)> = Vec::new();
        for p in parts {
            match joined.last_mut() {
                Some(last) if p.0 - last.1 < size * 0.6 => last.1 = last.1.max(p.1),
                _ => joined.push(p),
            }
        }
        out.extend(joined.into_iter().map(|(a, b)| (a, b, f64::from(line.baseline))));
    }
    out
}
