//! IbnKabed build: a video layer keeps its video in a PSD. Photoshop's own video layer is undocumented, so
//! every frame is a layer of a group that carries the video layer's name, and the file holds a frame animation (`mani` / `AnDs`,
//! and each layer's `mlst`) that shows them in turn; the structure is that of the animated files in `corpus/`. Frames that are the
//! same are stored once. A resource of our own keeps the exact rate and order, because an animation counts in hundredths of a
//! second. [`expand`] writes it, [`collapse`] turns it back into a video layer, ours exactly and others' where their layers allow.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use photal_doc::video::{Timeline, VideoData, VideoSource};
use photal_doc::{Document, Layer, LayerContent, LayerId};
use photal_psd::animation::{AnimationRecord, AnimationResource, frame_info, frame_sets, layer_frame_states};
use photal_psd::descriptor::{Descriptor, Id, Value, VersionedDescriptor};
use photal_psd::metadata::{MetadataItem, parse_shmd, write_shmd};
use photal_raster::Surface;
use serde::{Deserialize, Serialize};

/// Said with a file that kept its frames.
pub const KEPT: &str = "video layers were saved as groups of their frames with a frame animation, not as Photoshop's own video layers";

/// What a video layer becomes in a PSD.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PsdVideo {
    /// Every frame, as layers with a frame animation.
    #[default]
    Frames,
    /// The frame shown now, alone: a small file.
    Shown,
}

/// The frame animation, and the resource Photoshop writes beside it.
const ANIMATION: u16 = 4000;
const ANIMATION_INFO: u16 = 4001;
/// Ours, in the range Photoshop leaves to plug-ins.
const OURS: u16 = 4998;
const OURS_MARK: &[u8] = b"phtlVideo1";
/// The file lists, for every layer, every frame: past this the lists alone would weigh hundreds of megabytes.
const MAX_FRAMES: usize = 2000;
/// Frames an animation from elsewhere may come to when its times are not equal.
const MAX_OPENED: usize = 10_000;

#[derive(Serialize, Deserialize)]
struct Ours {
    timeline: Timeline,
    videos: Vec<OurVideo>,
}

#[derive(Serialize, Deserialize)]
struct OurVideo {
    /// The group's layer id in the file.
    id: u32,
    fps: f32,
    source: VideoSource,
    show_altered: bool,
    /// Which layer of the group, counted from the bottom, each frame is.
    frames: Vec<usize>,
}

/// Whether anything here is a video layer.
pub fn has_video(doc: &Document) -> bool {
    doc.walk().iter().any(|(_, _, l)| l.video.as_ref().is_some_and(|v| !v.is_empty()))
}

/// The frames a video layer shows: painted, or the footage as it was.
fn shown(v: &VideoData) -> &[Surface] {
    if v.show_altered { &v.frames } else { v.original_frames.as_deref().unwrap_or(&v.frames) }
}

fn content_key(s: &Surface) -> [u8; 32] {
    let b = s.content_bounds();
    let mut h = blake3::Hasher::new();
    for v in [b.x0, b.y0, b.x1, b.y1] {
        h.update(&v.to_le_bytes());
    }
    let mut y = b.y0;
    while y < b.y1 {
        let band = photal_geom::Rect::new(b.x0, y, b.x1, y.saturating_add(64).min(b.y1));
        for v in s.read_region(band) {
            h.update(&v.to_le_bytes());
        }
        y = band.y1;
    }
    *h.finalize().as_bytes()
}

/// The frames that differ, and which of them each frame is.
fn once<'a>(frames: &'a [Surface], len: usize) -> (Vec<&'a Surface>, Vec<usize>) {
    let mut kept: Vec<&'a Surface> = Vec::new();
    let mut known: HashMap<[u8; 32], usize> = HashMap::new();
    let order = frames
        .iter()
        .take(len)
        .map(|f| {
            *known.entry(content_key(f)).or_insert_with(|| {
                kept.push(f);
                kept.len() - 1
            })
        })
        .collect();
    (kept, order)
}

fn descriptor(fields: Vec<(&str, Value)>) -> Descriptor {
    fields.into_iter().fold(Descriptor::new("null"), |d, (k, v)| d.with(k, v))
}

/// The document with each video layer as a group of its frames and the animation that plays them, or why that cannot be.
pub(crate) fn expand(doc: &Document) -> Result<Document, String> {
    let videos: HashMap<LayerId, (Vec<&Surface>, Vec<usize>)> =
        doc.walk().iter().filter_map(|(_, _, l)| l.video.as_ref().filter(|v| !v.is_empty()).map(|v| (l.id, once(shown(v), usize::MAX)))).collect();
    let longest = videos.values().map(|v| v.1.len()).max().unwrap_or(1);
    let timeline = doc.timeline.clone().unwrap_or_else(|| Timeline::new(longest, 30.0));
    let length = timeline.duration.max(longest);
    let mut out = doc.clone();
    out.timeline = None;
    split(&mut out.layers, &videos, timeline.current);

    // Every layer is named by its id in the file.
    let mut used: HashSet<u32> = out.walk().iter().filter_map(|(_, _, l)| l.psd_id).collect();
    let (mut next, mut seen) = (1, HashSet::new());
    number(&mut out.layers, &mut used, &mut seen, &mut next);

    // One animation frame for each run of frames in which nothing changes.
    let order: Vec<&Vec<usize>> = videos.values().map(|v| &v.1).collect();
    let look = |t: usize| -> Vec<usize> { order.iter().map(|o| o[t.min(o.len() - 1)]).collect() };
    let mut runs: Vec<(usize, usize)> = Vec::new();
    let mut last = Vec::new();
    for t in 0..length {
        let now = look(t);
        match runs.last_mut() {
            Some(r) if now == last => r.1 += 1,
            _ => runs.push((t, 1)),
        }
        last = now;
    }
    let layers = videos.values().map(|v| v.0.len()).sum::<usize>();
    if runs.len() > MAX_FRAMES || layers > MAX_FRAMES {
        return Err(format!("its video has {} different frames, and a PSD holds at most {MAX_FRAMES} here", runs.len().max(layers)));
    }
    let at = |t: usize| (t as f64 * 100.0 / f64::from(timeline.fps.max(1e-3))).round() as i64;
    let ids: Vec<i32> = (0..runs.len() as i32).map(|i| 1_800_000_001 + i).collect();
    let active = runs.iter().rposition(|r| r.0 <= timeline.current).unwrap_or(0);
    let list = |ids: &[i32]| Value::List(ids.iter().map(|i| Value::Integer(*i)).collect());
    let frames = runs
        .iter()
        .zip(&ids)
        .map(|((t, n), id)| {
            let delay = i32::try_from((at(t + n) - at(*t)).max(1)).unwrap_or(i32::MAX);
            Value::Descriptor(descriptor(vec![("FrID", Value::Integer(*id)), ("FrDl", Value::Integer(delay))]))
        })
        .collect();
    let set = descriptor(vec![("FsID", Value::Integer(0)), ("AFrm", Value::Integer(active as i32)), ("FsFr", list(&ids)), ("LCnt", Value::Integer(0))]);
    let animation = descriptor(vec![("AFSt", Value::Integer(0)), ("FrIn", Value::List(frames)), ("FSts", Value::List(vec![Value::Descriptor(set)]))]);
    let mut data = VersionedDescriptor::new(animation).to_bytes();
    data.resize(data.len().next_multiple_of(4), 0);
    let records = vec![AnimationRecord { key: *b"AnDs", data: &data }, AnimationRecord { key: *b"Roll", data: &[0; 8] }];
    let resource = AnimationResource { records }.to_bytes().map_err(|e| e.to_string())?;

    // What each layer is in each of them.
    let mut states = States { videos: &videos, runs: &runs, ids: &ids, ours: Vec::new() };
    states.set(&mut out.layers, doc);
    let ours = Ours { timeline, videos: states.ours };
    let mut kept = OURS_MARK.to_vec();
    kept.extend(serde_json::to_vec(&ours).map_err(|e| e.to_string())?);
    let resources = &mut out.metadata.psd_resources;
    resources.retain(|r| ![ANIMATION, ANIMATION_INFO, OURS].contains(&r.0));
    let mut info = b"mfri".to_vec();
    for v in [2u32, 16, 1, 1, 1, 0] {
        info.extend(v.to_be_bytes());
    }
    for (id, data) in [(ANIMATION, resource), (ANIMATION_INFO, info), (OURS, kept)] {
        resources.push((id, String::new(), Arc::new(data)));
    }
    Ok(out)
}

/// Video layers become groups of their frames, the first at the bottom, the shown one visible.
fn split(layers: &mut [Layer], videos: &HashMap<LayerId, (Vec<&Surface>, Vec<usize>)>, current: usize) {
    for l in layers {
        if let Some((kept, order)) = videos.get(&l.id) {
            let now = order[current.min(order.len() - 1)];
            let children = kept
                .iter()
                .enumerate()
                .map(|(i, s)| {
                    let mut f = Layer::new(format!("Frame {}", i + 1), LayerContent::Raster((*s).clone()));
                    f.visible = i == now;
                    f.fill_opacity = l.fill_opacity;
                    f
                })
                .collect();
            l.fill_opacity = 1.0;
            l.content = LayerContent::Group(photal_doc::Group { children, expanded: false, artboard: None, frame_stroke: None });
            l.video = None;
        } else if let Some(children) = l.children_mut() {
            split(children, videos, current);
        }
    }
}

fn number(layers: &mut [Layer], used: &mut HashSet<u32>, seen: &mut HashSet<u32>, next: &mut u32) {
    for l in layers {
        if l.psd_id.is_none_or(|id| !seen.insert(id)) {
            while used.contains(next) {
                *next += 1;
            }
            used.insert(*next);
            seen.insert(*next);
            l.psd_id = Some(*next);
        }
        if let Some(children) = l.children_mut() {
            number(children, used, seen, next);
        }
    }
}

struct States<'a> {
    videos: &'a HashMap<LayerId, (Vec<&'a Surface>, Vec<usize>)>,
    runs: &'a [(usize, usize)],
    ids: &'a [i32],
    ours: Vec<OurVideo>,
}

impl States<'_> {
    fn set(&mut self, layers: &mut [Layer], doc: &Document) {
        for l in layers {
            let file_id = l.psd_id.unwrap_or(0);
            let video = self.videos.get(&l.id).map(|v| v.1.clone());
            let visible = l.visible;
            put_states(l, vec![(self.ids.to_vec(), (!visible).then_some(false))]);
            if let Some(order) = video {
                if let Some(v) = doc.layer(l.id).and_then(|l| l.video.as_ref()) {
                    self.ours.push(OurVideo { id: file_id, fps: v.fps, source: v.source.clone(), show_altered: v.show_altered, frames: order.clone() });
                }
                for (i, f) in l.children_mut().into_iter().flatten().enumerate() {
                    let (on, off): (Vec<_>, Vec<_>) = self.runs.iter().zip(self.ids).partition(|((t, _), _)| order[(*t).min(order.len() - 1)] == i);
                    let ids = |v: Vec<(&(usize, usize), &i32)>| v.into_iter().map(|(_, id)| *id).collect::<Vec<_>>();
                    put_states(f, [(ids(on), Some(true)), (ids(off), Some(false))].into_iter().filter(|s| !s.0.is_empty()).collect());
                }
            } else if let Some(children) = l.children_mut() {
                self.set(children, doc);
            }
        }
    }
}

/// The layer's `mlst`: what it is in each frame.
fn put_states(l: &mut Layer, states: Vec<(Vec<i32>, Option<bool>)>) {
    let states = states
        .into_iter()
        .map(|(ids, on)| {
            let mut d = Descriptor::new("null");
            if let Some(on) = on {
                d = d.with("enab", Value::Boolean(on));
            }
            Value::Descriptor(d.with("FrLs", Value::List(ids.into_iter().map(Value::Integer).collect())))
        })
        .collect();
    let d = descriptor(vec![("LaID", Value::Integer(l.psd_id.unwrap_or(0) as i32)), ("LaSt", Value::List(states))]);
    let mut data = VersionedDescriptor::new(d).to_bytes();
    data.resize(data.len().next_multiple_of(4), 0);
    let mut items = forget_states(l);
    items.insert(0, MetadataItem::new(*b"mlst", data));
    l.psd_blocks.push((*b"shmd", Arc::new(write_shmd(&items))));
}

/// Takes the layer's metadata block away and gives its items but the animation states.
fn forget_states(l: &mut Layer) -> Vec<MetadataItem> {
    let Some(i) = l.psd_blocks.iter().position(|(k, _)| k == b"shmd") else { return Vec::new() };
    let Ok(items) = parse_shmd(&l.psd_blocks[i].1) else { return Vec::new() };
    l.psd_blocks.remove(i);
    items.into_iter().filter(|it| &it.key != b"mlst").collect()
}

// ------------------------------------------------------------ opening

/// Turns the animation a PSD holds back into video layers, where that says the same thing.
pub(crate) fn collapse(doc: &mut Document, warnings: &mut Vec<String>) {
    let find = |id: u16| doc.metadata.psd_resources.iter().find(|r| r.0 == id).map(|r| r.2.clone());
    let ours = find(OURS).and_then(|d| serde_json::from_slice::<Ours>(d.strip_prefix(OURS_MARK)?).ok());
    let done = match (&ours, find(ANIMATION)) {
        (Some(o), _) if fits(doc, o) => {
            join_ours(doc, o);
            true
        }
        (_, Some(data)) => join_others(doc, &data, warnings).is_some(),
        _ => false,
    };
    if done {
        doc.metadata.psd_resources.retain(|r| ![ANIMATION, ANIMATION_INFO, OURS].contains(&r.0));
        clear(&mut doc.layers);
    }
}

fn clear(layers: &mut [Layer]) {
    for l in layers {
        let items = forget_states(l);
        if !items.is_empty() {
            l.psd_blocks.push((*b"shmd", Arc::new(write_shmd(&items))));
        }
        if let Some(children) = l.children_mut() {
            clear(children);
        }
    }
}

fn raster(l: &Layer) -> Option<&Surface> {
    if let LayerContent::Raster(s) = &l.content { Some(s) } else { None }
}

/// Whether the groups are still as they were saved: another app may have changed them.
fn fits(doc: &Document, o: &Ours) -> bool {
    let walk = doc.walk();
    !o.videos.is_empty()
        && o.videos.iter().all(|v| {
            let group = walk.iter().find(|(_, _, l)| l.psd_id == Some(v.id)).and_then(|(_, _, l)| l.children());
            let most = v.frames.iter().max().copied();
            group.is_some_and(|c| most == c.len().checked_sub(1) && c.iter().all(|f| raster(f).is_some()))
        })
}

fn join_ours(doc: &mut Document, o: &Ours) {
    let mut timeline = o.timeline.clone();
    timeline.clamp();
    let current = timeline.current;
    each(&mut doc.layers, &mut |l| {
        let Some(v) = o.videos.iter().find(|v| l.psd_id == Some(v.id)) else { return };
        let Some(children) = l.children() else { return };
        let kept: Vec<Surface> = children.iter().filter_map(raster).cloned().collect();
        let fill = children.first().map_or(1.0, |c| c.fill_opacity);
        let frames: Vec<Surface> = v.frames.iter().filter_map(|i| kept.get(*i).cloned()).collect();
        become_video(l, frames, v.fps, current);
        l.fill_opacity = fill;
        if let Some(video) = &mut l.video {
            video.source = v.source.clone();
            video.show_altered = true;
            if matches!(v.source, VideoSource::File { .. }) {
                video.original_frames = Some(video.frames.clone());
            }
        }
    });
    doc.timeline = Some(timeline);
}

fn each(layers: &mut [Layer], f: &mut impl FnMut(&mut Layer)) {
    for l in layers {
        f(l);
        if let Some(children) = l.children_mut() {
            each(children, f);
        }
    }
}

fn become_video(l: &mut Layer, frames: Vec<Surface>, fps: f32, current: usize) {
    if let Some(now) = frames.get(current.min(frames.len().saturating_sub(1))) {
        l.content = LayerContent::Raster(now.clone());
        l.video = Some(VideoData::new(frames, fps));
    }
}

/// Where a layer shows, one flag for each frame; nothing when its states say more than that.
fn showing(l: &Layer, ids: &[i32]) -> Option<Vec<bool>> {
    let all = vec![l.visible; ids.len()];
    let Some((_, data)) = l.psd_blocks.iter().find(|(k, _)| k == b"shmd") else { return Some(all) };
    let items = parse_shmd(data).ok()?;
    let Some(item) = items.iter().find(|it| &it.key == b"mlst") else { return Some(all) };
    let d = item.animation_descriptor()?.ok()?;
    let states = layer_frame_states(&d.descriptor).ok()?;
    let mut on = true;
    let mut out = Vec::with_capacity(ids.len());
    for id in ids {
        if let Some(state) = states.states.iter().find(|s| s.frame_ids.contains(id)) {
            for (key, value) in &state.descriptor.items {
                match (key, value) {
                    (k, Value::Boolean(b)) if *k == Id::new("enab") => on = *b,
                    (k, _) if *k == Id::new("FrLs") => {}
                    (k, Value::Descriptor(d)) if *k == Id::new("Ofst") || *k == Id::new("FXRf") => {
                        let still = |v: &Value| matches!(v, Value::Integer(0)) || matches!(v, Value::Double(z) if *z == 0.0);
                        if !d.items.iter().all(|(_, v)| still(v)) {
                            return None;
                        }
                    }
                    _ => return None,
                }
            }
        }
        out.push(on);
    }
    Some(out)
}

/// An animation made elsewhere: neighbouring picture layers of which each frame shows exactly one are a video layer.
fn join_others(doc: &mut Document, data: &[u8], warnings: &mut Vec<String>) -> Option<()> {
    let resource = AnimationResource::from_bytes(data).ok()?;
    let d = resource.records.iter().find_map(photal_psd::animation::AnimationRecord::descriptor)?.ok()?;
    let info = frame_info(&d.descriptor).ok()?;
    let sets = frame_sets(&d.descriptor).ok()?;
    let set = sets.first()?;
    let ids = &set.frame_ids;
    if ids.len() < 2 {
        return None;
    }
    // A frame with no time of its own plays as every player plays it, a tenth of a second.
    let delays: Vec<u32> = ids.iter().map(|id| info.iter().find(|i| i.id == *id).and_then(|i| i.delay_centiseconds).filter(|d| *d > 0).unwrap_or(10)).collect();
    let gcd = delays.iter().copied().fold(0, |a, b| if a == 0 { b } else { greatest(a, b) });
    let mut repeats: Vec<usize> = delays.iter().map(|d| (d / gcd) as usize).collect();
    let mut fps = 100.0 / gcd as f32;
    if repeats.iter().sum::<usize>() > MAX_OPENED {
        let total: u64 = delays.iter().map(|d| u64::from(*d)).sum();
        (repeats, fps) = (vec![1; ids.len()], (ids.len() as f64 * 100.0 / total as f64) as f32);
        warnings.push("the times of this animation's frames were evened out".into());
    }
    let active = set.active_frame.and_then(|i| usize::try_from(i).ok()).filter(|i| *i < ids.len()).unwrap_or(0);
    let current = repeats.iter().take(active).sum();
    let joined = join_siblings(&mut doc.layers, None, ids, &repeats, fps, current)?;
    let mut timeline = Timeline::new(repeats.iter().sum(), fps);
    timeline.current = current;
    timeline.clamp();
    doc.timeline = Some(timeline);
    warnings.push(format!("the frame animation of {joined} layers opened as a video layer"));
    Some(())
}

fn greatest(a: u32, b: u32) -> u32 {
    if b == 0 { a } else { greatest(b, a % b) }
}

/// Nothing but its pixels decides how the layer looks.
fn plain(l: &Layer) -> bool {
    raster(l).is_some()
        && l.opacity == 1.0
        && l.fill_opacity == 1.0
        && l.blend == photal_color::BlendMode::Normal
        && !l.clipped
        && l.mask.is_none()
        && l.vector_mask.is_none()
        && l.effects.items.is_empty()
        && l.excluded_channels == 0
        && l.blend_if == Default::default()
        && l.advanced == Default::default()
        && l.video.is_none()
}

fn join_siblings(layers: &mut Vec<Layer>, parent: Option<&str>, ids: &[i32], repeats: &[usize], fps: f32, current: usize) -> Option<usize> {
    let on: Vec<Option<Vec<bool>>> = layers.iter().map(|l| showing(l, ids)).collect();
    let changes = |i: usize| on[i].as_ref().is_none_or(|v| v.iter().any(|b| *b != v[0]));
    let changing: Vec<usize> = (0..layers.len()).filter(|i| changes(*i)).collect();
    if let (Some(first), Some(last)) = (changing.first().copied(), changing.last().copied()) {
        // One run of neighbours, and nothing clipped to it.
        let run = first..=last;
        let whole = changing.len() == last - first + 1 && layers.get(last + 1).is_none_or(|l| !l.clipped);
        let flags: Option<Vec<&Vec<bool>>> = run.clone().map(|i| on[i].as_ref().filter(|_| plain(&layers[i]))).collect();
        let flags = flags.filter(|f| whole && f.len() > 1 && (0..ids.len()).all(|t| f.iter().filter(|v| v[t]).count() == 1))?;
        // Every other layer must stand still too, in the groups beside it as well.
        if layers.iter().enumerate().any(|(i, l)| !run.contains(&i) && moves(l, ids)) {
            return None;
        }
        let mut frames = Vec::new();
        for (t, n) in repeats.iter().enumerate() {
            let shown = first + flags.iter().position(|v| v[t])?;
            let s = raster(&layers[shown])?;
            frames.extend(std::iter::repeat_n(s.clone(), *n));
        }
        let joined = flags.len();
        let mut video = layers[first].clone();
        video.name = parent.unwrap_or("Animation").to_string();
        video.visible = true;
        become_video(&mut video, frames, fps, current);
        layers.splice(run, [video]);
        return Some(joined);
    }
    let holders: Vec<usize> = (0..layers.len()).filter(|i| moves(&layers[*i], ids)).collect();
    let [one] = holders.as_slice() else { return None };
    let name = layers[*one].name.clone();
    join_siblings(layers[*one].children_mut()?, Some(&name), ids, repeats, fps, current)
}

/// Whether the layer, or one inside it, changes with the frames.
fn moves(l: &Layer, ids: &[i32]) -> bool {
    showing(l, ids).is_none_or(|v| v.iter().any(|b| *b != v[0])) || l.children().is_some_and(|c| c.iter().any(|l| moves(l, ids)))
}

// ------------------------------------------------------------ size

/// About how big a PSD of `doc` with every frame is, in bytes: a few frames are weighed and stand for the rest.
pub fn estimate(doc: &Document) -> u64 {
    let small = crate::ExportOptions { psd_video: PsdVideo::Shown, image_previews: false, psd_maximize_compatibility: true, ..Default::default() };
    let weigh = |d: &Document| crate::export(d, "size.psb", &small).map_or(0, |r| r.bytes.len() as u64);
    let mut total = weigh(doc);
    let light = crate::ExportOptions { psd_maximize_compatibility: false, ..small.clone() };
    for (_, _, l) in doc.walk() {
        let Some(v) = l.video.as_ref().filter(|v| !v.is_empty()) else { continue };
        let (kept, _) = once(shown(v), usize::MAX);
        let picks: Vec<&Surface> = kept.iter().step_by(kept.len().div_ceil(4)).copied().collect();
        let mut probe = Document::new("size", doc.size, doc.mode, doc.pixel_format().sample);
        probe.layers = picks.iter().map(|s| Layer::new("", LayerContent::Raster((*s).clone()))).collect();
        let empty = Document { layers: vec![Layer::raster("", doc.pixel_format()), Layer::raster("", doc.pixel_format())], ..probe.clone() };
        let size = |d: &Document| crate::export(d, "size.psb", &light).map_or(0, |r| r.bytes.len() as u64);
        total += size(&probe).saturating_sub(size(&empty)) * kept.len() as u64 / picks.len().max(1) as u64;
    }
    total
}

#[cfg(test)]
mod tests {
    use super::*;
    use photal_color::{ColorMode, SampleType};
    use photal_geom::{Rect, Size};

    fn film(colours: &[f32], fps: f32) -> Document {
        let mut doc = Document::new("film", Size { width: 16, height: 8 }, ColorMode::Rgb, SampleType::U8);
        let frame = |v: f32| {
            let mut s = Surface::new(doc.pixel_format());
            s.fill_rect(Rect::new(2, 1, 9, 6), &[v, 0.2, 1.0 - v, 1.0]);
            s
        };
        let frames: Vec<Surface> = colours.iter().map(|v| frame(*v)).collect();
        let mut ground = Layer::raster("ground", doc.pixel_format());
        if let LayerContent::Raster(s) = &mut ground.content {
            s.fill_rect(doc.bounds(), &[1.0; 4]);
        }
        let mut l = Layer::new("The clip", LayerContent::Raster(frames[1].clone()));
        // A PSD keeps opacity in one byte.
        l.opacity = 128.0 / 255.0;
        l.video = Some(VideoData::new(frames, fps));
        doc.layers = vec![ground, l];
        let mut t = Timeline::new(colours.len(), fps);
        t.current = 1;
        doc.timeline = Some(t);
        doc
    }

    #[test]
    fn a_video_layer_goes_to_a_psd_and_back() {
        for ext in ["psd", "psb"] {
            let doc = film(&[0.0, 0.5, 0.5, 1.0, 0.0], 23.976);
            let bytes = crate::export(&doc, &format!("a.{ext}"), &Default::default()).unwrap().bytes;
            let back = crate::import(&format!("a.{ext}"), &bytes).unwrap().document;
            assert_eq!(back.timeline, doc.timeline);
            assert_eq!(back.layers.len(), 2);
            let (a, b) = (doc.layers[1].video.as_ref().unwrap(), back.layers[1].video.as_ref().unwrap());
            assert_eq!((b.fps, b.frames.len(), back.layers[1].opacity, back.layers[1].name.as_str()), (a.fps, 5, 128.0 / 255.0, "The clip"));
            for (x, y) in a.frames.iter().zip(&b.frames) {
                assert_eq!(x.read_region(doc.bounds()), y.read_region(doc.bounds()));
            }
            assert_eq!(
                back.layers[1].surface().unwrap().read_region(Rect::new(4, 3, 5, 4)),
                doc.layers[1].surface().unwrap().read_region(Rect::new(4, 3, 5, 4))
            );
            assert!(back.metadata.psd_resources.iter().all(|r| ![ANIMATION, ANIMATION_INFO, OURS].contains(&r.0)));
        }
    }

    #[test]
    fn frames_that_repeat_are_stored_once_with_a_longer_time() {
        let doc = film(&[0.0, 0.5, 0.5, 1.0, 0.0], 10.0);
        let out = expand(&doc).unwrap();
        let children = out.layers[1].children().unwrap();
        assert_eq!(children.iter().map(|l| l.visible).collect::<Vec<_>>(), [false, true, false]);
        let r = out.metadata.psd_resources.iter().find(|r| r.0 == ANIMATION).unwrap();
        let parsed = AnimationResource::from_bytes(&r.2).unwrap();
        let d = parsed.records[0].descriptor().unwrap().unwrap();
        let delays: Vec<_> = frame_info(&d.descriptor).unwrap().iter().map(|f| f.delay_centiseconds.unwrap()).collect();
        assert_eq!(delays, [10, 20, 10, 10]);
        assert_eq!(frame_sets(&d.descriptor).unwrap()[0].active_frame, Some(1));
    }

    #[test]
    fn without_our_mark_the_animation_still_opens_as_a_video() {
        let mut out = expand(&film(&[0.0, 0.5, 0.5, 1.0], 10.0)).unwrap();
        out.metadata.psd_resources.retain(|r| r.0 != OURS);
        let mut warnings = Vec::new();
        collapse(&mut out, &mut warnings);
        assert_eq!(out.timeline.as_ref().map(|t| (t.fps, t.duration, t.current)), Some((10.0, 4, 1)));
        let group = out.layers[1].children().unwrap();
        assert_eq!((group.len(), group[0].name.as_str(), group[0].video.as_ref().unwrap().frames.len()), (1, "The clip", 4));
    }

    #[test]
    fn the_shown_frame_alone_is_a_choice_and_other_files_do_not_change() {
        let doc = film(&[0.0, 0.5], 10.0);
        let shown = crate::ExportOptions { psd_video: PsdVideo::Shown, ..Default::default() };
        let r = crate::export(&doc, "a.psd", &shown).unwrap();
        let back = crate::import("a.psd", &r.bytes).unwrap().document;
        assert!(back.timeline.is_none() && back.layers[1].video.is_none() && r.warnings.iter().any(|w| w.contains("video")));
        let mut still = doc.clone();
        still.layers[1].video = None;
        still.timeline = None;
        let one = crate::export(&still, "a.psd", &Default::default()).unwrap().bytes;
        assert_eq!(one, crate::export(&still, "a.psd", &shown).unwrap().bytes);
        assert!(estimate(&doc) > one.len() as u64 / 2);
    }
}
