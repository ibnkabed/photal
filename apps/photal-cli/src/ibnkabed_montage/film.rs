//! IbnKabed build: `montage`'s film: the spec read, checked and laid on a timeline of whole frames.
//! Nothing is rendered here; what is wrong is told in full, with its place in the spec.

use std::path::{Path, PathBuf};

use photal_text::TextEngine;

use super::audio::{Bus, Track, samples};
use super::frame::{Camera, Grade, Kind, Move, Side};
use super::media::{self, Clip, Fit, Framing};
use super::node::{Errs, Node};
use super::subs::{self, Cue};
use super::text::{self, Align, Highlight, Laid, Panel, Style};
use crate::ibnkabed_cinema::Lut;
use crate::ibnkabed_motion::Ease;

/// Letters and spaces a second a viewer reads with ease (subtitlers' ceiling for adults).
const READ: f64 = 20.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Anim {
    None,
    Fade,
    Rise,
    Slide(Option<Side>),
    Pop,
    Type,
    Words,
}

/// How an overlay comes or goes, and in how many frames.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Motion {
    pub(super) kind: Anim,
    pub(super) frames: u32,
}

pub(super) struct TextItem {
    pub(super) laid: Laid,
    /// The outer box's corner in the frame.
    pub(super) at: (f64, f64),
    /// Each word's frames, for the highlight.
    pub(super) words: Vec<(f64, f64)>,
}

pub(super) enum Shown {
    Still(PathBuf),
    Clip(Clip),
}

/// A picture or a small video on the film.
pub(super) struct Inset {
    pub(super) shown: Shown,
    pub(super) framing: Framing,
    /// Left, top, width, height in the frame.
    pub(super) rect: (f64, f64, u32, u32),
    pub(super) radius: f64,
    pub(super) shadow: f64,
    pub(super) border: Option<(f64, [u8; 4])>,
}

pub(super) struct Bar {
    pub(super) color: [u8; 4],
    pub(super) back: [u8; 4],
    pub(super) height: f64,
    pub(super) top: bool,
    pub(super) rtl: bool,
}

pub(super) enum What {
    Text(Box<TextItem>),
    Inset(Box<Inset>),
    Progress(Bar),
}

/// A text with the coming and going its style brings (seconds).
type Styled = (What, (Anim, f64), (Anim, f64));

pub(super) struct Overlay {
    pub(super) path: String,
    /// Frames of the film, or of the scene it stands in.
    pub(super) start: u32,
    pub(super) end: u32,
    pub(super) enter: Motion,
    pub(super) exit: Motion,
    pub(super) opacity: f64,
    pub(super) what: What,
}

pub(super) enum Source {
    Clip(Clip),
    Still(PathBuf),
    Card([u8; 3], [u8; 3], f64),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Join {
    pub(super) kind: Kind,
    pub(super) side: Side,
    pub(super) frames: u32,
}

pub(super) struct Scene {
    pub(super) path: String,
    pub(super) source: Source,
    pub(super) framing: Framing,
    pub(super) camera: Camera,
    pub(super) grade: Grade,
    /// First frame on the film, and how many.
    pub(super) start: u32,
    pub(super) frames: u32,
    /// The transition to the next scene (frames both share).
    pub(super) join: Join,
    pub(super) overlays: Vec<Overlay>,
    snap: bool,
    /// The most frames it can hold.
    longest: u32,
}

pub(super) struct Film {
    pub(super) size: (u32, u32),
    pub(super) fps: u32,
    pub(super) crf: u32,
    pub(super) scenes: Vec<Scene>,
    pub(super) overlays: Vec<Overlay>,
    pub(super) cues: Vec<Cue>,
    pub(super) write_srt: bool,
    pub(super) frames: u32,
    pub(super) fade_in: u32,
    pub(super) fade_out: u32,
    pub(super) tracks: Vec<Track>,
    /// Target loudness and peak.
    pub(super) loudness: Option<(f64, f64)>,
    /// What the spec itself will make look wrong.
    pub(super) issues: Vec<String>,
}

struct Theme {
    font: String,
    title_font: String,
    color: [u8; 4],
    accent: [u8; 4],
    back: [u8; 4],
}

/// What the parts of the spec are read against.
struct Ctx<'e> {
    dir: PathBuf,
    size: (u32, u32),
    /// Frame pixels to one pixel of the spec's size (below 1 in a preview).
    k: f64,
    fps: u32,
    theme: Theme,
    /// The safe area's edges: top, right, bottom, left, as shares.
    safe: [f64; 4],
    fit: Fit,
    join: Join,
    grade: Grade,
    engine: &'e mut TextEngine,
    families: Vec<String>,
    issues: Vec<String>,
}

const SIZES: &[(&str, (u32, u32))] = &[
    ("720p", (1280, 720)),
    ("1080p", (1920, 1080)),
    ("1440p", (2560, 1440)),
    ("4k", (3840, 2160)),
    ("short", (1080, 1920)),
    ("square", (1080, 1080)),
    ("portrait", (1080, 1350)),
];
const SIDES: &[(&str, Side)] = &[("left", Side::Left), ("right", Side::Right), ("up", Side::Up), ("down", Side::Down)];
const FITS: &[(&str, Fit)] = &[("cover", Fit::Cover), ("contain", Fit::Contain), ("blur", Fit::Blur)];
const KINDS: &[(&str, Kind)] = &[
    ("cut", Kind::Cut),
    ("crossfade", Kind::Crossfade),
    ("dip-black", Kind::DipBlack),
    ("dip-white", Kind::DipWhite),
    ("wipe", Kind::Wipe),
    ("slide", Kind::Slide),
    ("zoom", Kind::Zoom),
    ("blur", Kind::Blur),
];
const ANIMS: &[(&str, Anim)] = &[
    ("none", Anim::None),
    ("fade", Anim::Fade),
    ("rise", Anim::Rise),
    ("slide", Anim::Slide(None)),
    ("pop", Anim::Pop),
    ("type", Anim::Type),
    ("words", Anim::Words),
];
const ANCHORS: &[(&str, (f64, f64))] = &[
    ("center", (0.5, 0.5)),
    ("top", (0.5, 0.0)),
    ("bottom", (0.5, 1.0)),
    ("left", (0.0, 0.5)),
    ("right", (1.0, 0.5)),
    ("top-left", (0.0, 0.0)),
    ("top-right", (1.0, 0.0)),
    ("bottom-left", (0.0, 1.0)),
    ("bottom-right", (1.0, 1.0)),
];
const MOVES: &[(&str, Move)] = &[
    ("none", Move::None),
    ("push", Move::Push),
    ("pull", Move::Pull),
    ("left", Move::Pan(Side::Left)),
    ("right", Move::Pan(Side::Right)),
    ("up", Move::Pan(Side::Up)),
    ("down", Move::Pan(Side::Down)),
];
const EASES: &[(&str, Ease)] = &[("linear", Ease::Linear), ("in-out", Ease::InOut), ("in", Ease::In), ("out", Ease::Out)];
/// Arabic and Latin in one family, the first that is on the machine; Inter (Latin alone) is built in.
const DEFAULT_FONTS: &[&str] = &["IBM Plex Sans Arabic", "Cairo", "Tajawal", "Almarai", "Inter"];
const DAY: f64 = 86_400.0;
const CLOCK: &[&str] = &["start", "end", "seconds", "enter", "exit", "opacity"];
const LOOK: &[&str] = &[
    "style",
    "font",
    "weight",
    "size",
    "color",
    "accent",
    "align",
    "line_height",
    "box",
    "shadow",
    "stroke",
    "highlight",
    "emphasis",
    "at",
    "offset",
    "width",
];

fn hint_font(family: &str, all: &[String]) -> String {
    let near = super::node::meant(family, all.iter().map(String::as_str));
    let head = family.to_lowercase();
    let head = head.split(' ').next().unwrap_or("").to_string();
    let same: Vec<&str> = all.iter().filter(|f| f.to_lowercase().starts_with(&head)).take(6).map(String::as_str).collect();
    match near {
        Some(n) => format!("; did you mean \"{n}\"?"),
        None if !same.is_empty() => format!("; there are {}", same.join(", ")),
        None => "; for Arabic and Latin use IBM Plex Sans Arabic, Cairo, Tajawal, Almarai or Alexandria".into(),
    }
}

impl Ctx<'_> {
    fn frames(&self, seconds: f64) -> u32 {
        (seconds * f64::from(self.fps)).round().max(0.0) as u32
    }

    fn seconds(&self, frames: u32) -> f64 {
        f64::from(frames) / f64::from(self.fps)
    }

    /// The frame's short side.
    fn short(&self) -> f64 {
        f64::from(self.size.0.min(self.size.1))
    }

    fn vertical(&self) -> bool {
        self.size.1 > self.size.0
    }

    /// The safe area: left, top, right, bottom in pixels.
    fn inside(&self) -> [f64; 4] {
        let (w, h) = (f64::from(self.size.0), f64::from(self.size.1));
        [w * self.safe[3], h * self.safe[0], w * (1.0 - self.safe[1]), h * (1.0 - self.safe[2])]
    }

    fn family(&mut self, n: &Node, key: &str) -> Option<String> {
        let name = n.text(key)?;
        if let Some(f) = self.families.iter().find(|f| f.eq_ignore_ascii_case(name)) {
            return Some(f.clone());
        }
        if let Some(k) = n.get(key) {
            k.bad(format!("no font family «{name}» here{}", hint_font(name, &self.families)));
        }
        None
    }

    // ---- clips

    /// The part of a file that plays: `in`, `out` or `seconds`, `speed`. `sound`: it must hold sound, not a picture.
    fn clip(&self, n: &Node, key: &str, sound: bool) -> Option<Clip> {
        let path = n.file(key, &self.dir)?;
        let place = n.get(key)?;
        let media = match media::probe(&path) {
            Ok(m) => m,
            Err(e) => {
                place.bad(e);
                return None;
            }
        };
        if sound && !media.audio {
            place.bad("this file holds no sound");
            return None;
        }
        if !sound && media.size.is_none() {
            place.bad("this file holds no video");
            return None;
        }
        let from = n.num("in", 0.0..=DAY).unwrap_or(0.0);
        let speed = n.num("speed", 0.1..=20.0).unwrap_or(1.0);
        let full = media.seconds;
        if from >= full {
            n.get("in").unwrap_or(place).bad(format!("starts at {from} s, but the file is {full:.2} s long"));
            return None;
        }
        let mut to = full;
        if let Some(o) = n.num("out", 0.0..=DAY) {
            // A container's length is rounded; one frame of grace.
            if o > full + 0.05 || o <= from {
                n.get("out").unwrap_or(place).bad(format!("must be after in ({from} s) and within the file's {full:.2} s, not {o}"));
                return None;
            }
            to = o.min(full);
        }
        if let Some(s) = n.num("seconds", 0.01..=DAY) {
            if n.has("out") {
                n.bad("\"out\" and \"seconds\" both say where the clip ends: keep one");
            }
            if from + s * speed > to + 0.05 {
                n.bad(format!("{s} s at speed {speed} from {from} s needs the file to last {:.2} s; it is {to:.2} s", from + s * speed));
                return None;
            }
            to = to.min(from + s * speed);
        }
        Some(Clip { path, media, from, to, speed, smooth: n.flag("smooth").unwrap_or(false) })
    }

    fn framing(&self, n: &Node) -> Framing {
        let crop = n.nums::<4>("crop", 0.0..=1.0, "[x, y, width, height] as shares of the source");
        if let Some(c) = crop
            && (c[2] < 0.01 || c[3] < 0.01 || c[0] + c[2] > 1.0001 || c[1] + c[3] > 1.0001)
        {
            n.bad("crop [x, y, width, height] must stay inside the source (x + width and y + height at most 1)");
        }
        let focus = n.nums::<2>("focus", 0.0..=1.0, "[x, y] as shares").map_or((0.5, 0.5), |f| (f[0], f[1]));
        let b = self.theme.back;
        Framing { crop, fit: n.choice("fit", FITS).unwrap_or(self.fit), focus, back: [b[0], b[1], b[2]] }
    }

    fn enlarged(&mut self, path: &str, framing: &Framing, src: (u32, u32), size: (u32, u32), extra: f64) {
        let g = framing.growth(src, size) / self.k * extra;
        if g > 1.15 {
            self.issues.push(format!("{path}: the source ({}x{}) is enlarged {g:.2} times beyond its pixels and will look soft", src.0, src.1));
        }
    }

    // ---- scenes

    fn grade(&self, n: &Node) -> Grade {
        let mut g = self.grade.clone();
        let Some(n) = n.get("grade") else { return g };
        if n.is(false) {
            return Grade { lut_strength: 1.0, ..Grade::default() };
        }
        n.keys(&["exposure", "contrast", "saturation", "temperature", "lut", "lut_strength", "vignette", "grain"]);
        let set = |key: &str, to: &mut f64, lo: f64, hi: f64| {
            if let Some(v) = n.num(key, lo..=hi) {
                *to = v;
            }
        };
        set("exposure", &mut g.exposure, -4.0, 4.0);
        set("contrast", &mut g.contrast, -1.0, 1.0);
        set("saturation", &mut g.saturation, -1.0, 1.0);
        set("temperature", &mut g.temperature, -1.0, 1.0);
        set("lut_strength", &mut g.lut_strength, 0.0, 1.0);
        set("vignette", &mut g.vignette, 0.0, 1.0);
        set("grain", &mut g.grain, 0.0, 10.0);
        if n.has("lut")
            && let Some(p) = n.file("lut", &self.dir)
        {
            match Lut::open(&p) {
                Ok(l) => g.lut = Some(l),
                Err(e) => n.bad(e),
            }
        }
        g
    }

    fn camera(&self, n: &Node, focus: (f64, f64)) -> Camera {
        let mut c = Camera { kind: Move::None, amount: 0.08, ease: Ease::InOut, focus };
        let Some(n) = n.get("camera") else { return c };
        if n.v.is_string() {
            c.kind = n.as_choice(MOVES).unwrap_or(Move::None);
            return c;
        }
        if n.keys(&["move", "amount", "ease", "focus"]) {
            c.kind = n.choice("move", MOVES).unwrap_or(Move::Push);
            c.amount = n.num("amount", 0.0..=0.5).unwrap_or(0.08);
            c.ease = n.choice("ease", EASES).unwrap_or(Ease::InOut);
            c.focus = n.nums::<2>("focus", 0.0..=1.0, "[x, y] as shares").map_or(focus, |f| (f[0], f[1]));
        }
        c
    }

    fn join(&self, n: &Node) -> Join {
        let Some(t) = n.get("transition") else { return self.join };
        let mut j = Join { kind: Kind::Cut, side: Side::Left, frames: self.frames(0.5) };
        if t.v.is_string() {
            j.kind = t.as_choice(KINDS).unwrap_or(Kind::Cut);
        } else if t.keys(&["type", "seconds", "direction"]) {
            if !t.has("type") {
                t.bad("\"type\" is missing");
            }
            j.kind = t.choice("type", KINDS).unwrap_or(Kind::Cut);
            j.side = t.choice("direction", SIDES).unwrap_or(Side::Left);
            j.frames = self.frames(t.num("seconds", 0.0..=10.0).unwrap_or(0.5));
        }
        if j.kind == Kind::Cut || j.frames == 0 {
            j.kind = Kind::Cut;
            j.frames = 0;
        }
        j
    }

    /// The one key of `kinds` the object names itself by.
    fn kind<'k>(n: &Node, kinds: &[&'k str]) -> Option<&'k str> {
        let mut has = kinds.iter().filter(|k| n.has(k));
        let first = has.next();
        if first.is_none() || has.next().is_some() {
            n.bad(format!("must have exactly one of the keys {}", kinds.join(", ")));
            return None;
        }
        first.copied()
    }

    fn scene(&mut self, n: &Node, snap: bool) -> Option<Scene> {
        const COMMON: &[&str] = &["seconds", "camera", "grade", "transition", "overlays", "snap"];
        if n.v.is_object() {
            // A wrong key is told before a missing one, as the first often explains the second.
            let all: Vec<&str> =
                ["video", "still", "color", "gradient", "angle", "in", "out", "speed", "smooth", "fit", "crop", "focus", "mute", "gain_db", "speech"]
                    .iter()
                    .chain(COMMON)
                    .copied()
                    .collect();
            n.keys(&all);
        }
        let kind = Self::kind(n, &["video", "still", "color", "gradient"])?;
        let extra: &[&str] = match kind {
            "video" => &["in", "out", "speed", "smooth", "fit", "crop", "focus", "mute", "gain_db", "speech"],
            "still" => &["fit", "crop", "focus"],
            "gradient" => &["angle"],
            _ => &[],
        };
        for k in
            ["in", "out", "speed", "smooth", "fit", "crop", "focus", "mute", "gain_db", "speech", "angle"].iter().filter(|k| !extra.contains(k) && n.has(k))
        {
            n.bad(format!("\"{k}\" does not go with \"{kind}\""));
        }
        let framing = self.framing(n);
        let camera = self.camera(n, framing.focus);
        let mut longest = u32::MAX;
        let (source, seconds) = match kind {
            "video" => {
                let c = self.clip(n, "video", false)?;
                longest = self.frames(c.seconds());
                let s = c.seconds();
                (Source::Clip(c), s)
            }
            "still" => {
                let p = n.file("still", &self.dir)?;
                (Source::Still(p), n.num("seconds", 0.1..=DAY).unwrap_or(4.0))
            }
            "gradient" => {
                let g = n.get("gradient")?;
                let c: Vec<[u8; 4]> = g.items().iter().filter_map(Node::as_color).collect();
                if c.len() != 2 {
                    g.bad("must be two colours [from, to]");
                    return None;
                }
                let angle = n.num("angle", -360.0..=360.0).unwrap_or(90.0);
                (Source::Card([c[0][0], c[0][1], c[0][2]], [c[1][0], c[1][1], c[1][2]], angle), n.num("seconds", 0.1..=DAY).unwrap_or(4.0))
            }
            _ => {
                let c = n.color("color")?;
                let c = [c[0], c[1], c[2]];
                (Source::Card(c, c, 0.0), n.num("seconds", 0.1..=DAY).unwrap_or(4.0))
            }
        };
        self.look_at(n, &source, &framing, &camera)?;
        Some(Scene {
            path: n.path.clone(),
            source,
            framing,
            camera,
            grade: self.grade(n),
            start: 0,
            frames: self.frames(seconds).max(1),
            join: self.join(n),
            overlays: Vec::new(),
            snap: n.flag("snap").unwrap_or(snap),
            longest: longest.max(1),
        })
    }

    /// Whether the picture opens and holds enough pixels.
    fn look_at(&mut self, n: &Node, source: &Source, framing: &Framing, camera: &Camera) -> Option<()> {
        let size = match source {
            Source::Clip(c) => c.media.size,
            Source::Still(p) => match image::image_dimensions(p) {
                Ok(s) => Some(s),
                Err(e) => {
                    n.get("still").as_ref().unwrap_or(n).bad(format!("could not read the picture: {e}"));
                    return None;
                }
            },
            Source::Card(..) => None,
        };
        if let Some(s) = size {
            let m = if camera.kind == Move::None { 1.0 } else { 1.0 + camera.amount };
            self.enlarged(&n.path, framing, s, self.size, m);
        }
        Some(())
    }

    // ---- overlays

    fn motion(&self, n: &Node, key: &str, default: (Anim, f64)) -> Motion {
        let made = |kind: Anim, s: f64| Motion { kind, frames: if kind == Anim::None { 0 } else { self.frames(s) } };
        let Some(a) = n.get(key) else { return made(default.0, default.1) };
        let kinds: Vec<(&str, Anim)> = ANIMS.iter().filter(|(_, k)| key == "enter" || !matches!(k, Anim::Type | Anim::Words)).copied().collect();
        if a.v.is_string() {
            return made(a.as_choice(&kinds).unwrap_or(Anim::None), default.1);
        }
        if !a.keys(&["type", "seconds", "from"]) {
            return made(Anim::None, 0.0);
        }
        if !a.has("type") {
            a.bad("\"type\" is missing");
        }
        let mut kind = a.choice("type", &kinds).unwrap_or(Anim::None);
        if let Some(side) = a.choice("from", SIDES) {
            if matches!(kind, Anim::Slide(_)) {
                kind = Anim::Slide(Some(side));
            } else {
                a.bad("\"from\" goes with the type \"slide\" only");
            }
        }
        made(kind, a.num("seconds", 0.0..=60.0).unwrap_or(default.1))
    }

    /// `start` and `end` or `seconds`, in frames, inside `whole`.
    fn span(&self, n: &Node, whole: u32) -> (u32, u32) {
        let start = self.frames(n.num("start", 0.0..=DAY).unwrap_or(0.0));
        if start >= whole {
            n.bad(format!("starts at {:.2} s, but what it stands on lasts {:.2} s", self.seconds(start), self.seconds(whole)));
            return (0, whole);
        }
        if n.has("end") && n.has("seconds") {
            n.bad("\"end\" and \"seconds\" both say when it goes: keep one");
        }
        let end = match (n.num("end", 0.0..=DAY), n.num("seconds", 0.0..=DAY)) {
            (Some(e), _) => self.frames(e),
            (_, Some(s)) => start + self.frames(s),
            _ => whole,
        };
        if end <= start {
            n.bad("must end after it starts");
        }
        if end > whole + 1 {
            n.bad(format!("ends at {:.2} s, but what it stands on lasts {:.2} s", self.seconds(end), self.seconds(whole)));
        }
        (start, end.clamp(start + 1, whole.max(start + 1)))
    }

    /// The corner of a thing of size `w`×`h` by `at` and `offset`.
    fn place(&self, n: &Node, default: (f64, f64), (w, h): (f64, f64)) -> (f64, f64) {
        let [l, t, r, b] = self.inside();
        let (fw, fh) = (f64::from(self.size.0), f64::from(self.size.1));
        let anchored = |(ax, ay): (f64, f64)| (l + (r - l - w) * ax, t + (b - t - h) * ay);
        let (x, y) = match n.get("at") {
            Some(a) if a.v.is_array() => {
                let p = n.nums::<2>("at", 0.0..=1.0, "a place name or [x, y], the middle's place as shares of the frame").unwrap_or([0.5, 0.5]);
                (p[0] * fw - w / 2.0, p[1] * fh - h / 2.0)
            }
            Some(a) => anchored(a.as_choice(ANCHORS).unwrap_or(default)),
            None => anchored(default),
        };
        let o = n.nums::<2>("offset", -1.0..=1.0, "[right, down] as shares of the frame").unwrap_or([0.0, 0.0]);
        (x + o[0] * fw, y + o[1] * fh)
    }

    fn overlay(&mut self, n: &Node, whole: u32) -> Option<Overlay> {
        if !n.v.is_object() {
            n.keys(&[]);
            return None;
        }
        let kind = Self::kind(n, &["text", "image", "video", "progress"])?;
        let (start, end) = self.span(n, whole);
        let own: &[&str] = match kind {
            "text" => &["text", "sub", "words"],
            "progress" => &["progress", "color", "box", "size", "at", "direction"],
            _ => &[
                "image", "video", "in", "out", "speed", "smooth", "width", "height", "at", "offset", "radius", "shadow", "border", "crop", "focus", "gain_db",
                "mute",
            ],
        };
        let mut keys: Vec<&str> = own.iter().chain(CLOCK).copied().collect();
        if kind == "text" {
            keys.extend(LOOK);
        }
        n.keys(&keys);
        let (what, enter, exit) = match kind {
            "text" => self.title(n, (start, end))?,
            "progress" => (self.progress(n), (Anim::None, 0.0), (Anim::None, 0.0)),
            _ => (self.inset(n, kind, end - start)?, (Anim::Fade, 0.3), (Anim::Fade, 0.3)),
        };
        let (mut enter, mut exit) = (self.motion(n, "enter", enter), self.motion(n, "exit", exit));
        let whole = end - start;
        if enter.frames + exit.frames > whole {
            let fits = |m: u32| (u64::from(m) * u64::from(whole) / u64::from(enter.frames + exit.frames)) as u32;
            (enter.frames, exit.frames) = (fits(enter.frames), fits(exit.frames));
        }
        let o = Overlay { path: n.path.clone(), start, end, enter, exit, opacity: n.num("opacity", 0.0..=1.0).unwrap_or(1.0), what };
        self.readable(&o);
        Some(o)
    }

    fn progress(&self, n: &Node) -> What {
        let back = n.color("box").unwrap_or([255, 255, 255, 60]);
        What::Progress(Bar {
            color: n.color("color").unwrap_or(self.theme.accent),
            back,
            height: n.num("size", 1.0..=200.0).map_or(self.short() * 0.008, |s| s * self.k).max(1.0),
            top: n.choice("at", &[("top", true), ("bottom", false)]).unwrap_or(false),
            rtl: n.choice("direction", &[("rtl", true), ("ltr", false)]).unwrap_or(false),
        })
    }

    fn inset(&mut self, n: &Node, kind: &str, frames: u32) -> Option<What> {
        let mut framing = Framing { fit: Fit::Cover, ..self.framing(n) };
        framing.back = [0; 3];
        let (shown, src) = if kind == "video" {
            let mut c = self.clip(n, "video", false)?;
            let need = self.seconds(frames) * c.speed;
            if c.to - c.from + 0.05 < need {
                n.bad(format!("shows for {:.2} s, but its clip plays {:.2} s; set \"seconds\" or \"end\"", self.seconds(frames), c.seconds()));
            }
            c.to = c.to.min(c.from + need);
            let s = c.media.size?;
            (Shown::Clip(c), s)
        } else {
            let p = n.file("image", &self.dir)?;
            match image::image_dimensions(&p) {
                Ok(s) => (Shown::Still(p), s),
                Err(e) => {
                    n.get("image")?.bad(format!("could not read the picture: {e}"));
                    return None;
                }
            }
        };
        let (_, _, pw, ph) = framing.part(src);
        let shape = f64::from(ph) / f64::from(pw.max(1));
        let (fw, fh) = (f64::from(self.size.0), f64::from(self.size.1));
        let (w, h) = match (n.num("width", 0.01..=2.0), n.num("height", 0.01..=2.0)) {
            (Some(w), Some(h)) => (w * fw, h * fh),
            (Some(w), None) => (w * fw, w * fw * shape),
            (None, Some(h)) => (h * fh / shape, h * fh),
            (None, None) => (0.25 * fw, 0.25 * fw * shape),
        };
        let (w, h) = (w.round().max(2.0), h.round().max(2.0));
        let at = self.place(n, (1.0, 0.0), (w, h));
        self.enlarged(&n.path, &framing, src, (w as u32, h as u32), 1.0);
        let border = n.get("border").map(|b| {
            b.keys(&["width", "color"]);
            (b.num("width", 0.0..=200.0).unwrap_or(4.0) * self.k, b.color("color").unwrap_or([255; 4]))
        });
        Some(What::Inset(Box::new(Inset {
            shown,
            framing,
            rect: (at.0.round(), at.1.round(), w as u32, h as u32),
            radius: n.num("radius", 0.0..=2000.0).unwrap_or(0.0) * self.k,
            shadow: self.shadow(n, 0.0),
            border,
        })))
    }

    fn shadow(&self, n: &Node, default: f64) -> f64 {
        match n.get("shadow") {
            Some(s) if s.is(true) => 0.5,
            Some(s) if s.is(false) => 0.0,
            Some(s) => s.as_num(0.0..=1.0).unwrap_or(default),
            None => default,
        }
    }

    // ---- text

    /// A text's look: the preset `style` names, then what the object itself says.
    fn style(&mut self, n: &Node, preset: &str, text: &str) -> Style {
        let s = self.short();
        let tall = if self.vertical() { 1.25 } else { 1.0 };
        let arabic = text.chars().any(|c| matches!(u32::from(c), 0x600..=0x6FF));
        let (size, weight, shadow, title) = match preset {
            "title" => (0.105, 700, 0.5, true),
            "lower-third" => (0.05, 700, 0.0, false),
            "label" => (0.036 * tall, 600, 0.0, false),
            "subtitle" => (0.05 * tall, 600, 0.0, false),
            "plain" => (0.045 * tall, 400, 0.0, false),
            _ => (0.055 * tall, 600, 0.45, false),
        };
        let size = n.num("size", 4.0..=2000.0).map_or(size * s, |v| v * self.k);
        let family = self.family(n, "font").unwrap_or_else(|| if title { self.theme.title_font.clone() } else { self.theme.font.clone() });
        let dark = [12, 14, 18, 200];
        let panel = match preset {
            "lower-third" => Some(Panel { color: dark, radius: size * 0.12, pad: (size * 0.5, size * 0.35), bar: true }),
            "label" => Some(Panel { color: dark, radius: size, pad: (size * 0.7, size * 0.3), bar: false }),
            "subtitle" => Some(Panel { color: [0, 0, 0, 165], radius: size * 0.2, pad: (size * 0.4, size * 0.18), bar: false }),
            _ => None,
        };
        let stroke = n.get("stroke").and_then(|k| self.stroke(&k, size));
        let mut st = Style {
            family,
            weight: n.num("weight", 100.0..=1000.0).map_or(weight, |w| w as u16),
            size,
            color: n.color("color").unwrap_or(self.theme.color),
            accent: n.color("accent").unwrap_or(self.theme.accent),
            align: n
                .choice("align", &[("start", Align::Start), ("center", Align::Center), ("end", Align::End), ("left", Align::Left), ("right", Align::Right)])
                .unwrap_or(if preset == "lower-third" { Align::Start } else { Align::Center }),
            line_height: n.num("line_height", 0.7..=3.0).unwrap_or(if arabic { 1.4 } else { 1.2 }),
            panel,
            shadow: self.shadow(n, if stroke.is_some() { 0.0 } else { shadow }),
            stroke,
            highlight: n.choice("highlight", &[("none", Highlight::None), ("color", Highlight::Color), ("box", Highlight::Box)]).unwrap_or(Highlight::None),
            emphasis: n.list("emphasis").iter().filter_map(Node::as_text).map(|w| w.trim_matches(|c: char| !c.is_alphanumeric()).to_lowercase()).collect(),
        };
        if let Some(b) = n.get("box") {
            st.panel = self.panel(&b, size, st.panel.take());
        }
        let missing = text::missing(self.engine, &st.family, st.weight, text);
        if !missing.is_empty() {
            n.bad(format!("the font «{}» has no letters {missing}{}", st.family, hint_font("", &[])));
        }
        st
    }

    fn stroke(&self, k: &Node, size: f64) -> Option<(f64, [u8; 4])> {
        if k.is(false) {
            return None;
        }
        if k.is(true) {
            return Some(((size * 0.07).max(1.0), [0, 0, 0, 255]));
        }
        if k.v.is_number() {
            return k.as_num(0.0..=100.0).map(|w| (w * self.k, [0, 0, 0, 255]));
        }
        k.keys(&["width", "color"]);
        Some((k.num("width", 0.0..=100.0).map_or(size * 0.07, |w| w * self.k), k.color("color").unwrap_or([0, 0, 0, 255])))
    }

    fn panel(&self, b: &Node, size: f64, had: Option<Panel>) -> Option<Panel> {
        if b.is(false) {
            return None;
        }
        let mut p = had.unwrap_or(Panel { color: [0, 0, 0, 165], radius: size * 0.2, pad: (size * 0.45, size * 0.22), bar: false });
        if b.v.is_string() {
            p.color = b.as_color().unwrap_or(p.color);
        } else if !b.is(true) && b.keys(&["color", "radius", "padding", "bar"]) {
            p.color = b.color("color").unwrap_or(p.color);
            p.radius = b.num("radius", 0.0..=2000.0).map_or(p.radius, |r| r * self.k);
            p.bar = b.flag("bar").unwrap_or(p.bar);
            if let Some(v) = b.num("padding", 0.0..=2000.0) {
                p.pad = (v * self.k, v * self.k * 0.6);
            }
        }
        Some(p)
    }

    /// The width a text may take.
    fn room(&self, n: &Node, preset: &str, st: &Style) -> f64 {
        let [l, _, r, _] = self.inside();
        let share = n.num("width", 0.05..=1.0).unwrap_or(if matches!(preset, "lower-third" | "label") { 0.6 } else { 0.92 });
        let pad = st.panel.as_ref().map_or(0.0, |p| p.pad.0 * 2.0);
        ((r - l) * share - pad).max(st.size)
    }

    fn title(&mut self, n: &Node, (start, end): (u32, u32)) -> Option<Styled> {
        const PRESETS: &[(&str, &str)] = &[("title", "title"), ("lower-third", "lower-third"), ("caption", "caption"), ("label", "label"), ("plain", "plain")];
        let preset = n.choice("style", PRESETS).unwrap_or("caption");
        let body = n.text("text")?.trim();
        let sub = n.text("sub").map(str::trim);
        let st = self.style(n, preset, &format!("{body} {}", sub.unwrap_or("")));
        let width = self.room(n, preset, &st);
        let laid = Laid::new(self.engine, body, sub, &st, width);
        let side = if laid.rtl { 1.0 } else { 0.0 };
        let default = match preset {
            "title" => (0.5, 0.5),
            "lower-third" => (side, 1.0),
            "label" => (side, 0.0),
            _ => (0.5, 1.0),
        };
        let at = self.place(n, default, laid.size());
        self.within(&n.path, &laid, at);
        let words = self.word_times(n, &laid, (start, end));
        let enter = match preset {
            "title" | "caption" => (Anim::Rise, 0.5),
            "lower-third" => (Anim::Slide(None), 0.5),
            _ => (Anim::Fade, 0.3),
        };
        Some((What::Text(Box::new(TextItem { laid, at, words })), enter, (Anim::Fade, 0.3)))
    }

    /// The words' frames: as given in `words` (seconds, on the same clock as `start`), or shared by their letters.
    fn word_times(&self, n: &Node, laid: &Laid, (start, end): (u32, u32)) -> Vec<(f64, f64)> {
        let given = n.list("words");
        if given.is_empty() {
            let (from, len) = (f64::from(start), f64::from(end - start));
            return laid.pace().iter().map(|(a, b)| (from + a * len, from + b * len)).collect();
        }
        let times = pairs(&given);
        if times.len() != laid.word_count() {
            n.bad(format!("\"words\" has {} times for {} words", times.len(), laid.word_count()));
        }
        times.iter().map(|(a, b)| (a * f64::from(self.fps), b * f64::from(self.fps))).collect()
    }

    /// Notes a text that leaves the safe area.
    fn within(&mut self, path: &str, laid: &Laid, (x, y): (f64, f64)) {
        let [l, t, r, b] = self.inside();
        let (w, h) = laid.size();
        let over = [("left", l - x), ("top", t - y), ("right", x + w - r), ("bottom", y + h - b)];
        let out: Vec<String> = over.iter().filter(|(_, d)| *d > 1.5).map(|(s, d)| format!("{:.0} px past the {s}", d / self.k)).collect();
        if !out.is_empty() {
            self.issues.push(format!("{path}: the text leaves the safe area ({}): a smaller \"size\", a shorter text or another \"at\"", out.join(", ")));
        }
    }

    /// Notes a text gone before it can be read.
    fn readable(&mut self, o: &Overlay) {
        let What::Text(t) = &o.what else { return };
        let letters = t.laid.clusters() as f64;
        let typed = if matches!(o.enter.kind, Anim::Type | Anim::Words) { 0.7 } else { 0.5 };
        let whole = self.seconds(o.end - o.start) - self.seconds(o.enter.frames) * typed - self.seconds(o.exit.frames) * 0.5;
        let need = (letters / READ).max(0.7);
        if whole + 0.05 < need {
            self.issues.push(format!(
                "{}: {letters} letters stand clear for {whole:.2} s ({:.0} a second); they need {need:.2} s",
                o.path,
                letters / whole.max(0.05)
            ));
        }
    }

    // ---- subtitles

    fn cues(&self, n: &Node) -> Vec<Cue> {
        if n.has("file") && n.has("cues") {
            n.bad("\"file\" and \"cues\" are two sources: keep one");
        }
        let mut cues = Vec::new();
        if n.has("file") {
            if let Some(p) = n.file("file", &self.dir) {
                match std::fs::read_to_string(&p).map_err(|e| e.to_string()).and_then(|s| subs::parse(&s)) {
                    Ok(c) => cues = c,
                    Err(e) => n.bad(format!("{}: {e}", p.display())),
                }
            }
        } else if n.has("cues") {
            for c in n.list("cues") {
                c.keys(&["start", "end", "text", "words"]);
                let (Some(start), Some(end), Some(text)) = (c.num("start", 0.0..=DAY), c.num("end", 0.0..=DAY), c.text("text")) else {
                    c.bad("needs \"start\", \"end\" (seconds) and \"text\"");
                    continue;
                };
                let words = pairs(&c.list("words"));
                if end <= start {
                    c.bad("must end after it starts");
                } else if !words.is_empty() && words.len() != text::words(text).len() {
                    c.bad(format!("\"words\" has {} times for {} words", words.len(), text::words(text).len()));
                } else {
                    cues.push(Cue { start, end, text: text.trim().to_string(), words });
                }
            }
        } else {
            n.bad("needs \"file\" (SRT or VTT) or \"cues\"");
        }
        let shift = n.num("shift", -DAY..=DAY).unwrap_or(0.0);
        for c in &mut cues {
            (c.start, c.end) = (c.start + shift, c.end + shift);
            for w in &mut c.words {
                *w = (w.0 + shift, w.1 + shift);
            }
        }
        cues.retain(|c| c.end > 0.0);
        cues.sort_by(|a, b| a.start.total_cmp(&b.start));
        cues
    }

    /// The subtitles as texts on the film, each cut into as many as keep to its lines.
    fn subtitles(&mut self, n: &Node, whole: u32) -> (Vec<Overlay>, Vec<Cue>) {
        let mut keys = vec!["file", "cues", "shift", "lines", "burn", "write_srt", "enter", "exit"];
        keys.extend(LOOK.iter().filter(|k| **k != "style"));
        if !n.keys(&keys) {
            return (Vec::new(), Vec::new());
        }
        let lines = n.num("lines", 1.0..=4.0).unwrap_or(2.0) as usize;
        let mut left = self.cues(n);
        left.reverse();
        let all: String = left.iter().map(|c| c.text.as_str()).collect();
        let st = self.style(n, "subtitle", &all);
        let width = self.room(n, "subtitle", &st);
        let (enter, exit) = (self.motion(n, "enter", (Anim::Fade, 0.08)), self.motion(n, "exit", (Anim::Fade, 0.08)));
        let (mut out, mut kept) = (Vec::new(), Vec::new());
        while let Some(c) = left.pop() {
            // Lines are broken anew for this frame's width.
            let c = Cue { text: c.text.split_whitespace().collect::<Vec<_>>().join(" "), ..c };
            let laid = Laid::new(self.engine, &c.text, None, &st, width);
            if laid.lines() > lines
                && let Some((a, b)) = subs::halve(&c)
            {
                left.extend([b, a]);
                continue;
            }
            let name = format!("{} «{}»", n.path, c.text.chars().take(24).collect::<String>());
            let (start, end) = (self.frames(c.start), self.frames(c.end).min(whole));
            if start >= whole || end <= start {
                self.issues.push(format!("{name}: at {:.2} s it is outside the film ({:.2} s)", c.start, self.seconds(whole)));
                continue;
            }
            let at = self.place(n, (0.5, 1.0), laid.size());
            self.within(&name, &laid, at);
            let words = if c.words.is_empty() {
                laid.pace().iter().map(|(a, b)| (f64::from(start) + a * f64::from(end - start), f64::from(start) + b * f64::from(end - start))).collect()
            } else {
                c.words.iter().map(|(a, b)| (a * f64::from(self.fps), b * f64::from(self.fps))).collect()
            };
            let o = Overlay { path: name, start, end, enter, exit, opacity: 1.0, what: What::Text(Box::new(TextItem { laid, at, words })) };
            self.readable(&o);
            out.push(o);
            kept.push(c);
        }
        if n.flag("burn") == Some(false) {
            out.clear();
        }
        (out, kept)
    }

    // ---- sound

    fn track(&mut self, n: &Node, whole: u32, more: &[&str]) -> Option<Track> {
        let mut keys = vec!["file", "start", "in", "out", "seconds", "speed", "gain_db", "fade_in", "fade_out"];
        keys.extend(more);
        if !n.keys(&keys) {
            return None;
        }
        let clip = self.clip(n, "file", true)?;
        let start = n.num("start", 0.0..=DAY).unwrap_or(0.0);
        let film = self.seconds(whole);
        if start >= film {
            n.bad(format!("starts at {start} s, but the film is {film:.2} s long"));
            return None;
        }
        let len = clip.seconds();
        let (end, fade) = (samples(film), |k: &str| n.num(k, 0.0..=60.0).map(samples));
        let from = samples(start);
        let t = Track {
            name: n.path.clone(),
            len: samples(len).min(end - from),
            looped: false,
            start: from,
            level: None,
            gain_db: n.num("gain_db", -60.0..=30.0).unwrap_or(0.0),
            fade_in: fade("fade_in").unwrap_or(0),
            // A sound the film ends before is not cut dead.
            fade_out: fade("fade_out").unwrap_or(if start + len > film + 0.02 { samples(0.15) } else { 0 }),
            bus: Bus::Free,
            clip,
        };
        Some(t)
    }

    fn level(&self, n: &Node, default: f64) -> Option<f64> {
        match n.get("level") {
            Some(l) if l.is(false) => None,
            Some(l) => l.as_num(-60.0..=-5.0),
            None => Some(default),
        }
    }

    fn sound(&mut self, n: &Node, whole: u32) -> Vec<Track> {
        let mut out = Vec::new();
        for v in n.list("voice") {
            if let Some(mut t) = self.track(&v, whole, &["level"]) {
                let (len, room) = (t.clip.seconds(), self.seconds(whole) - t.start as f64 / 48_000.0);
                if len > room + 0.05 {
                    self.issues.push(format!("{}: the voice is cut {:.2} s before its end by the end of the film", v.path, len - room));
                }
                t.level = self.level(&v, -16.0);
                t.bus = Bus::Voice;
                out.push(t);
            }
        }
        for s in n.list("sfx") {
            out.extend(self.track(&s, whole, &[]));
        }
        for m in n.list("music") {
            out.extend(self.music(&m, whole));
        }
        out
    }

    fn music(&mut self, m: &Node, whole: u32) -> Option<Track> {
        let mut t = self.track(m, whole, &["level", "loop", "duck", "end"])?;
        let end = m.num("end", 0.0..=DAY).map_or(self.seconds(whole), |e| e.min(self.seconds(whole)));
        let room = samples(end).saturating_sub(t.start);
        if room == 0 {
            m.bad("must end after it starts");
            return None;
        }
        t.looped = m.flag("loop").unwrap_or(!(m.has("out") || m.has("seconds"))) && samples(t.clip.seconds()) < room;
        t.len = if t.looped { room } else { t.len.min(room) };
        t.level = self.level(m, -20.0);
        let fade = |key: &str, s: f64| samples(m.num(key, 0.0..=60.0).unwrap_or(s)).min(t.len / 2);
        (t.fade_in, t.fade_out) = (fade("fade_in", 0.5), fade("fade_out", 1.5));
        t.bus = Bus::Under(self.duck(m, 10.0));
        Some(t)
    }

    fn duck(&self, n: &Node, default: f64) -> f64 {
        match n.get("duck") {
            Some(d) if d.is(false) => 0.0,
            Some(d) if d.is(true) => default,
            Some(d) => d.as_num(0.0..=40.0).unwrap_or(default),
            None => default,
        }
    }

    /// A clip's own sound under its picture, crossed with its neighbours' as the pictures are.
    fn own_sound(&self, n: &Node, clip: &Clip, (start, frames): (u32, u32), cross: (Join, Join), all: (f64, f64)) -> Option<Track> {
        if n.flag("mute") == Some(true) || !clip.media.audio {
            return None;
        }
        let speech = n.flag("speech").unwrap_or(false);
        let at = |f: u32| samples(self.seconds(f));
        // A cut is eased over a few milliseconds, or it clicks.
        let fade = |j: Join| match j.kind {
            Kind::Cut => samples(0.004),
            Kind::DipBlack | Kind::DipWhite => at(j.frames) / 2,
            _ => at(j.frames),
        };
        let mut clip = clip.clone();
        clip.to = (clip.from + self.seconds(frames) * clip.speed).min(clip.media.seconds.max(clip.to));
        Some(Track {
            name: n.path.clone(),
            clip,
            looped: false,
            start: at(start),
            len: at(start + frames) - at(start),
            level: speech.then_some(-16.0),
            gain_db: n.num("gain_db", -60.0..=30.0).unwrap_or(0.0) + if speech { 0.0 } else { all.0 },
            fade_in: fade(cross.0),
            fade_out: fade(cross.1),
            bus: if speech { Bus::Voice } else { Bus::Under(all.1) },
        })
    }

    /// Notes texts that stand on each other at the same time.
    fn crossing(&mut self, all: &[(u32, &Overlay)]) {
        let boxes: Vec<(u32, u32, [f64; 4], &str)> = all
            .iter()
            .filter_map(|(at, o)| {
                let What::Text(t) = &o.what else { return None };
                let (w, h) = t.laid.size();
                Some((at + o.start, at + o.end, [t.at.0, t.at.1, t.at.0 + w, t.at.1 + h], o.path.as_str()))
            })
            .collect();
        for (i, a) in boxes.iter().enumerate() {
            for b in &boxes[i + 1..] {
                let frames = a.1.min(b.1).saturating_sub(a.0.max(b.0));
                let (w, h) = (a.2[2].min(b.2[2]) - a.2[0].max(b.2[0]), a.2[3].min(b.2[3]) - a.2[1].max(b.2[1]));
                if frames > self.fps / 5 && w > 2.0 && h > 2.0 {
                    self.issues.push(format!("{} and {} stand on each other for {:.2} s", a.3, b.3, self.seconds(frames)));
                }
            }
        }
    }
}

/// `[[start, end], ...]` or `[{"start", "end"}, ...]` in seconds.
fn pairs(list: &[Node]) -> Vec<(f64, f64)> {
    list.iter()
        .filter_map(|w| {
            let two = |a: Option<f64>, b: Option<f64>| a.zip(b).filter(|(a, b)| b >= a && *a >= 0.0);
            let t = match w.v.as_array() {
                Some(a) if a.len() == 2 => two(a[0].as_f64(), a[1].as_f64()),
                _ => two(w.v.get("start").and_then(serde_json::Value::as_f64), w.v.get("end").and_then(serde_json::Value::as_f64)),
            };
            if t.is_none() {
                w.bad("must be [start, end] in seconds");
            }
            t
        })
        .collect()
}

/// The beats in seconds: a list, or `{"bpm", "offset"}` up to `until`.
fn beats(root: &Node, until: f64) -> Vec<f64> {
    let Some(b) = root.get("beats") else { return Vec::new() };
    if b.v.is_array() {
        let mut v: Vec<f64> = b.items().iter().filter_map(|n| n.as_num(0.0..=DAY)).collect();
        v.sort_by(f64::total_cmp);
        return v;
    }
    if !b.keys(&["bpm", "offset", "every"]) {
        return Vec::new();
    }
    let Some(bpm) = b.num("bpm", 20.0..=400.0) else {
        b.bad("needs \"bpm\", or a list of seconds");
        return Vec::new();
    };
    let step = 60.0 / bpm * b.num("every", 1.0..=64.0).unwrap_or(1.0).round();
    let first = b.num("offset", 0.0..=DAY).unwrap_or(0.0);
    (0..).map(|k| first + step * f64::from(k)).take_while(|t| *t <= until).collect()
}

/// Lays the scenes after each other and moves the cuts that `snap` to the nearest beat their scenes can reach. The cut
/// is the middle of the transition. Gives the film's frames.
fn timeline(scenes: &mut [Scene], beats: &[f64], fps: u32, errs: &Errs, issues: &mut Vec<String>) -> u32 {
    let mut at = 0u32;
    let mut before = 0u32;
    let count = scenes.len();
    for (i, s) in scenes.iter_mut().enumerate() {
        s.start = at;
        if i + 1 == count {
            s.join = Join { kind: Kind::Cut, side: Side::Left, frames: 0 };
        }
        let half = s.join.frames / 2;
        if s.snap && i + 1 < count && !beats.is_empty() {
            let least = before + s.join.frames + fps / 4;
            let lens = beats.iter().map(|b| (b * f64::from(fps)).round() as i64 - i64::from(at) + i64::from(half));
            let fit = lens.filter(|n| *n >= i64::from(least.max(1)) && *n <= i64::from(s.longest)).min_by_key(|n| (n - i64::from(s.frames)).abs());
            match fit {
                Some(n) => s.frames = n as u32,
                None => issues.push(format!("{}: no beat is within its reach, so its cut keeps its own time", s.path)),
            }
        }
        if before + s.join.frames > s.frames {
            errs.push(format!(
                "{}: lasts {:.2} s, less than the transitions it shares ({:.2} s before it and {:.2} s after it)",
                s.path,
                f64::from(s.frames) / f64::from(fps),
                f64::from(before) / f64::from(fps),
                f64::from(s.join.frames) / f64::from(fps)
            ));
        }
        at = (at + s.frames).saturating_sub(s.join.frames);
        before = s.join.frames;
    }
    at
}

const ROOT: &[&str] = &[
    "size",
    "fps",
    "quality",
    "theme",
    "fit",
    "safe",
    "transition",
    "grade",
    "scenes",
    "overlays",
    "subtitles",
    "audio",
    "beats",
    "snap",
    "fade_in",
    "fade_out",
];

fn size_of(root: &Node) -> (u32, u32) {
    let Some(s) = root.get("size") else { return (1920, 1080) };
    if s.v.is_string() {
        return s.as_choice(SIZES).unwrap_or((1920, 1080));
    }
    let v =
        root.nums::<2>("size", 64.0..=7680.0, "a size name (720p, 1080p, 1440p, 4k, short, square, portrait) or [width, height]").unwrap_or([1920.0, 1080.0]);
    if v.iter().any(|x| x % 2.0 != 0.0) {
        s.bad("width and height must be even whole numbers (H.264)");
    }
    (v[0] as u32 & !1, v[1] as u32 & !1)
}

/// The film's size on the disk, and pixels to one of the spec's.
fn scaled(full: (u32, u32), preview: bool) -> ((u32, u32), f64) {
    let long = f64::from(full.0.max(full.1));
    if !preview || long <= 640.0 {
        return (full, 1.0);
    }
    let k = 640.0 / long;
    let even = |v: u32| ((f64::from(v) * k / 2.0).round() as u32 * 2).max(16);
    ((even(full.0), even(full.1)), k)
}

fn theme(root: &Node, ctx: &mut Ctx) {
    let Some(t) = root.get("theme") else { return };
    if !t.keys(&["font", "title_font", "color", "accent", "background"]) {
        return;
    }
    if let Some(f) = ctx.family(&t, "font") {
        ctx.theme.title_font.clone_from(&f);
        ctx.theme.font = f;
    }
    if let Some(f) = ctx.family(&t, "title_font") {
        ctx.theme.title_font = f;
    }
    ctx.theme.color = t.color("color").unwrap_or(ctx.theme.color);
    ctx.theme.accent = t.color("accent").unwrap_or(ctx.theme.accent);
    ctx.theme.back = t.color("background").unwrap_or(ctx.theme.back);
}

fn context<'e>(root: &Node, dir: &Path, preview: bool, engine: &'e mut TextEngine) -> Ctx<'e> {
    let (size, k) = scaled(size_of(root), preview);
    let fps = root.num("fps", 1.0..=120.0).unwrap_or(30.0);
    if fps.fract() != 0.0 {
        root.bad("fps must be a whole number (24, 25, 30, 50, 60)");
    }
    let families = engine.fonts.families();
    let font = DEFAULT_FONTS.iter().find(|f| families.iter().any(|h| h == *f)).map(|f| (*f).to_string()).unwrap_or_default();
    // A short's top and bottom lie under the app's own buttons.
    let safe = if size.1 > size.0 { [0.1, 0.06, 0.2, 0.06] } else { [0.06, 0.05, 0.07, 0.05] };
    let mut ctx = Ctx {
        dir: dir.to_path_buf(),
        size,
        k,
        fps: fps as u32,
        theme: Theme { title_font: font.clone(), font, color: [255; 4], accent: [255, 193, 7, 255], back: [0, 0, 0, 255] },
        safe: root.nums::<4>("safe", 0.0..=0.4, "[top, right, bottom, left] as shares of the frame").unwrap_or(safe),
        fit: root.choice("fit", FITS).unwrap_or(Fit::Cover),
        join: Join { kind: Kind::Cut, side: Side::Left, frames: 0 },
        grade: Grade { lut_strength: 1.0, ..Grade::default() },
        engine,
        families,
        issues: Vec::new(),
    };
    theme(root, &mut ctx);
    ctx.join = ctx.join(root);
    ctx.grade = ctx.grade(root);
    ctx
}

fn loudness(audio: Option<&Node>) -> Option<(f64, f64)> {
    let Some(l) = audio.and_then(|a| a.get("loudness")) else { return Some((-14.0, -1.0)) };
    if l.is(false) {
        return None;
    }
    if l.v.is_number() {
        return l.as_num(-40.0..=-5.0).map(|t| (t, -1.0));
    }
    l.keys(&["target", "peak"]);
    Some((l.num("target", -40.0..=-5.0).unwrap_or(-14.0), l.num("peak", -10.0..=0.0).unwrap_or(-1.0)))
}

/// Every sound of the film: the clips' own, then the `audio` section's.
fn sounds(ctx: &mut Ctx, root: &Node, nodes: &[Node], scenes: &[Scene], frames: u32) -> Vec<Track> {
    let audio = root.get("audio");
    let mut all = (0.0, 8.0);
    if let Some(a) = &audio {
        a.keys(&["music", "voice", "sfx", "scenes", "loudness"]);
        if let Some(s) = a.get("scenes") {
            s.keys(&["gain_db", "duck"]);
            all = (s.num("gain_db", -60.0..=30.0).unwrap_or(0.0), ctx.duck(&s, 8.0));
        }
    }
    let mut out = Vec::new();
    let mut before = Join { kind: Kind::Cut, side: Side::Left, frames: 0 };
    for (s, n) in scenes.iter().zip(nodes) {
        if let Source::Clip(c) = &s.source {
            out.extend(ctx.own_sound(n, c, (s.start, s.frames), (before, s.join), all));
        }
        for o in n.list("overlays") {
            out.extend(inset_sound(ctx, &o, s, all));
        }
        before = s.join;
    }
    if let Some(a) = &audio {
        out.extend(ctx.sound(a, frames));
    }
    out
}

/// The sound of a small video inside a scene.
fn inset_sound(ctx: &Ctx, n: &Node, scene: &Scene, all: (f64, f64)) -> Option<Track> {
    let o = scene.overlays.iter().find(|o| o.path == n.path)?;
    small_sound(ctx, n, o, scene.start, all)
}

/// The sound of a small video: only when `gain_db` asks for it, as it lies over another picture's.
fn small_sound(ctx: &Ctx, n: &Node, o: &Overlay, at: u32, all: (f64, f64)) -> Option<Track> {
    let What::Inset(i) = &o.what else { return None };
    let Shown::Clip(c) = &i.shown else { return None };
    let cut = Join { kind: Kind::Cut, side: Side::Left, frames: 0 };
    if n.has("gain_db") { ctx.own_sound(n, c, (at + o.start, o.end - o.start), (cut, cut), (0.0, all.1)) } else { None }
}

/// The film a spec describes, or everything wrong with it.
pub(super) fn read(spec: &serde_json::Value, dir: &Path, preview: bool, engine: &mut TextEngine) -> Result<Film, Vec<String>> {
    let errs = Errs::default();
    let root = Node { v: spec, path: String::new(), errs: &errs };
    if !root.keys(ROOT) {
        return Err(errs.take());
    }
    let mut ctx = context(&root, dir, preview, engine);
    let nodes = root.list("scenes");
    if nodes.is_empty() {
        root.bad("needs \"scenes\": a list of at least one {\"video\"}, {\"still\"}, {\"color\"} or {\"gradient\"}");
    }
    let snap = root.flag("snap").unwrap_or(root.has("beats"));
    let mut scenes: Vec<Scene> = nodes.iter().filter_map(|n| ctx.scene(n, snap)).collect();
    if scenes.len() != nodes.len() || scenes.is_empty() {
        let mut wrong = errs.take();
        if ["overlays", "subtitles", "audio"].iter().any(|k| root.has(k))
            && let Some(last) = wrong.last_mut()
        {
            last.push_str("\n  (overlays, subtitles and audio are checked once the scenes are right)");
        }
        return Err(wrong);
    }
    if let Some(t) = nodes.last().and_then(|n| n.get("transition")) {
        t.bad("the last scene has no next one; the film's own end is \"fade_out\" (seconds) at the top level");
    }
    let whole: f64 = scenes.iter().map(|s| ctx.seconds(s.frames)).sum();
    let mut issues = Vec::new();
    let frames = timeline(&mut scenes, &beats(&root, whole + 60.0), ctx.fps, &errs, &mut issues);
    ctx.issues.extend(issues);
    for (s, n) in scenes.iter_mut().zip(&nodes) {
        s.overlays = n.list("overlays").iter().filter_map(|o| ctx.overlay(o, s.frames)).collect();
    }
    let top = root.list("overlays");
    let mut overlays: Vec<Overlay> = top.iter().filter_map(|o| ctx.overlay(o, frames)).collect();
    let mut cues = Vec::new();
    let mut write_srt = false;
    if let Some(s) = root.get("subtitles") {
        let (o, c) = ctx.subtitles(&s, frames);
        overlays.extend(o);
        cues = c;
        write_srt = s.flag("write_srt").unwrap_or(false);
    }
    let mut tracks = sounds(&mut ctx, &root, &nodes, &scenes, frames);
    for n in &top {
        if let Some(o) = overlays.iter().find(|o| o.path == n.path) {
            tracks.extend(small_sound(&ctx, n, o, 0, (0.0, 8.0)));
        }
    }
    let all: Vec<(u32, &Overlay)> = overlays.iter().map(|o| (0, o)).chain(scenes.iter().flat_map(|s| s.overlays.iter().map(|o| (s.start, o)))).collect();
    ctx.crossing(&all);
    let fade = |k: &str| (root.num(k, 0.0..=60.0).unwrap_or(0.0) * f64::from(ctx.fps)).round() as u32;
    let film = Film {
        size: ctx.size,
        fps: ctx.fps,
        crf: if preview { 26 } else { root.num("quality", 1.0..=40.0).unwrap_or(18.0) as u32 },
        write_srt,
        frames,
        fade_in: fade("fade_in").min(frames),
        fade_out: fade("fade_out").min(frames),
        loudness: loudness(root.get("audio").as_ref()),
        issues: std::mem::take(&mut ctx.issues),
        scenes,
        overlays,
        cues,
        tracks,
    };
    let wrong = errs.take();
    if wrong.is_empty() { Ok(film) } else { Err(wrong) }
}
