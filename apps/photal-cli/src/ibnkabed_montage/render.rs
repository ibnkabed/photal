//! IbnKabed build: `montage`'s rendering: the film's frames one after the other, never more than the
//! scenes on screen in memory.

use std::path::Path;

use image::RgbaImage;
use photal_text::TextEngine;

use super::film::{Anim, Film, Inset, Join, Motion, Overlay, Scene, Shown, Source, TextItem, What};
use super::frame::{Kind, Put, Side, Sprite, box_turn, card, round_rect, transition};
use super::media::{self, Frames};
use super::text::{Art, Moment, Reveal};
use crate::error::Result;
use crate::ibnkabed_cinema::Finish;
use crate::ibnkabed_motion::{self as motion, Encoder};

/// A scene's picture, open.
enum Pic {
    Clip(Box<Frames>),
    Still(RgbaImage),
    /// Nothing moves in it: the frame itself.
    Flat(Vec<u8>),
}

struct SceneRun<'a> {
    scene: &'a Scene,
    pic: Pic,
    finish: Option<Finish>,
    overlays: Vec<Live<'a>>,
}

/// The parts of a small picture that do not change from frame to frame.
struct Dress {
    pad: usize,
    mask: Vec<u8>,
    border: Option<(Vec<u8>, [u8; 4])>,
    shadow: Option<Vec<u8>>,
    size: (usize, usize),
}

enum Ready {
    Text { art: Box<Art>, last: Option<(Moment, Sprite)>, judged: bool },
    Still { sprite: Sprite, pad: usize },
    Clip { frames: Box<Frames>, dress: Option<Dress> },
    Bar,
}

struct Live<'a> {
    overlay: &'a Overlay,
    ready: Option<Ready>,
}

/// What the rendering itself saw going wrong.
type Notes = Vec<String>;

/// What every overlay is drawn against.
struct Stage<'e> {
    size: (u32, u32),
    fps: u32,
    engine: &'e mut TextEngine,
    notes: Notes,
}

fn ease_out(p: f64) -> f64 {
    1.0 - (1.0 - p.clamp(0.0, 1.0)).powi(3)
}

/// Lands a little past its size, then settles.
fn overshoot(p: f64) -> f64 {
    let q = p.clamp(0.0, 1.0) - 1.0;
    1.0 + 2.2 * q.powi(3) + 1.2 * q * q
}

/// How far along a coming (or, backwards, a going) is on a frame: 0 is out of sight, 1 is at rest.
fn along(done: u32, m: Motion) -> f64 {
    if m.frames == 0 { 1.0 } else { (f64::from(done) / f64::from(m.frames + 1)).min(1.0) }
}

/// Moves `put` to where `m` has it at `p`; `home` is the side a slide comes from when none is said.
fn act(put: &mut Put, m: Motion, p: f64, home: Side, size: (u32, u32)) {
    if p >= 1.0 {
        return;
    }
    let (w, h) = (f64::from(size.0), f64::from(size.1));
    let left = 1.0 - ease_out(p);
    match m.kind {
        Anim::None | Anim::Type | Anim::Words => return,
        Anim::Fade => {}
        Anim::Rise => put.y += left * w.min(h) * 0.045,
        Anim::Slide(from) => {
            let (dx, dy) = from.unwrap_or(home).step();
            put.x += dx * left * w * 0.12;
            put.y += dy * left * h * 0.12;
        }
        Anim::Pop => put.scale *= 0.7 + 0.3 * overshoot(p),
    }
    put.opacity *= (p * 1.4).min(1.0);
}

impl<'a> Live<'a> {
    fn new(overlay: &'a Overlay) -> Self {
        Self { overlay, ready: None }
    }

    /// Lays the overlay on `frame` at the frame `f` of what it stands on.
    fn draw(&mut self, frame: &mut [u8], f: u32, stage: &mut Stage) -> Result {
        let o = self.overlay;
        if f < o.start || f >= o.end {
            if f >= o.end {
                self.ready = None;
            }
            return Ok(());
        }
        let (done, left) = (f - o.start + 1, o.end - f);
        let (come, go) = (along(done, o.enter), along(left, o.exit));
        let mut put = Put { x: 0.0, y: 0.0, scale: 1.0, opacity: o.opacity };
        let home = match &o.what {
            What::Text(t) if t.laid.rtl => Side::Right,
            _ => Side::Left,
        };
        act(&mut put, o.enter, come, home, stage.size);
        act(&mut put, o.exit, go, home, stage.size);
        if self.ready.is_none() {
            self.ready = Some(open(o, f, stage)?);
        }
        let w = stage.size.0 as usize;
        match (&o.what, &mut self.ready) {
            (What::Text(t), Some(Ready::Text { art, last, judged })) => {
                let m = moment(t, o, f, come);
                let at = art.place(t.at.0, t.at.1);
                if !*judged && f >= u32::midpoint(o.start, o.end) {
                    *judged = true;
                    if let Some(c) = art.contrast(frame, stage.size, at).filter(|c| *c < 2.5) {
                        stage.notes.push(format!("{}: the letters barely stand out from the picture (contrast {c:.1}, wants 3 or more): add \"box\" or \"stroke\", or another \"color\"", o.path));
                    }
                }
                if last.as_ref().is_none_or(|(was, _)| *was != m) {
                    *last = Some((m, art.paint(&m)));
                }
                if let Some((_, s)) = last {
                    s.draw(frame, w, Put { x: put.x + at.0, y: put.y + at.1, ..put });
                }
            }
            (What::Inset(i), Some(Ready::Still { sprite, pad })) => sprite.draw(frame, w, inset_put(i, *pad, put)),
            (What::Inset(i), Some(Ready::Clip { frames, dress })) => {
                frames.next()?;
                let mut img = frames.img.clone();
                let d = dress.get_or_insert_with(|| Dress::new(i, &img));
                d.wear(&mut img).draw(frame, w, inset_put(i, d.pad, put));
                if f + 1 == o.end && frames.short > stage.fps / 4 {
                    stage.notes.push(format!(
                        "{}: the clip ran out; its last frame stands for {:.2} s",
                        o.path,
                        f64::from(frames.short) / f64::from(stage.fps)
                    ));
                }
            }
            (What::Progress(b), _) => {
                let p = f64::from(done) / f64::from(o.end - o.start);
                progress(frame, stage.size, b, p, put.opacity);
            }
            _ => {}
        }
        Ok(())
    }
}

fn inset_put(i: &Inset, pad: usize, put: Put) -> Put {
    Put { x: put.x + i.rect.0 - pad as f64, y: put.y + i.rect.1 - pad as f64, ..put }
}

/// How much of a text shows, and which word is being said.
fn moment(t: &TextItem, o: &Overlay, f: u32, come: f64) -> Moment {
    let reveal = match o.enter.kind {
        Anim::Type if come < 1.0 => Reveal::Letters(come * t.laid.clusters() as f64),
        Anim::Words if come < 1.0 => Reveal::Words(come * t.laid.word_count() as f64),
        _ => Reveal::All,
    };
    let now = f64::from(f) + 0.5;
    let word = if t.laid.style.highlight == super::text::Highlight::None {
        None
    } else {
        t.words.iter().rposition(|w| w.0 <= now).filter(|k| now < t.words[*k].1.max(t.words.get(k + 1).map_or(0.0, |n| n.0)))
    };
    Moment { reveal, word }
}

fn open(o: &Overlay, f: u32, stage: &mut Stage) -> Result<Ready> {
    Ok(match &o.what {
        What::Text(t) => Ready::Text { art: Box::new(Art::new(stage.engine, &t.laid)), last: None, judged: false },
        What::Progress(_) => Ready::Bar,
        What::Inset(i) => match &i.shown {
            Shown::Still(p) => {
                let mut img = i.framing.cutout(&media::open(p)?, (i.rect.2, i.rect.3));
                let d = Dress::new(i, &img);
                Ready::Still { sprite: d.wear(&mut img), pad: d.pad }
            }
            Shown::Clip(c) => Ready::Clip { frames: Box::new(Frames::open(c, &i.framing, (i.rect.2, i.rect.3), stage.fps, f - o.start)?), dress: None },
        },
    })
}

impl Dress {
    fn new(i: &Inset, img: &RgbaImage) -> Dress {
        let (iw, ih) = (img.width() as usize, img.height() as usize);
        let ring = i.border.map_or(0.0, |b| b.0);
        let soft = if i.shadow > 0.0 { (iw.min(ih) as f64 * 0.05).clamp(2.0, 60.0) } else { 0.0 };
        let pad = (ring + soft * 2.6).ceil() as usize + 1;
        let (w, h) = (iw + pad * 2, ih + pad * 2);
        let rect = |grow: f64| {
            let (a, b) = (pad as f64 - grow, pad as f64 + grow);
            round_rect(w, h, [a, a, iw as f64 + b, ih as f64 + b], if i.radius > 0.0 { i.radius + grow } else { 0.0 })
        };
        let mask = rect(0.0);
        let border = i.border.filter(|b| b.0 > 0.0).map(|(r, c)| (rect(r), c));
        let shadow = (i.shadow > 0.0).then(|| {
            // A cut-out throws its own shape's shadow, not its box's.
            let mut m = border.as_ref().map_or_else(
                || {
                    let mut m = mask.clone();
                    for (y, row) in img.rows().enumerate() {
                        for (x, p) in row.enumerate() {
                            let k = (y + pad) * w + x + pad;
                            m[k] = (u32::from(m[k]) * u32::from(p.0[3]) / 255) as u8;
                        }
                    }
                    m
                },
                |(ring, _)| ring.clone(),
            );
            for _ in 0..2 {
                m = box_turn::<1>(&box_turn::<1>(&m, w, h, soft * 0.6), h, w, soft * 0.6);
            }
            let drop = (soft * 0.5).round() as usize * w;
            (0..m.len()).map(|k| if k >= drop { (f64::from(m[k - drop]) * i.shadow) as u8 } else { 0 }).collect()
        });
        Dress { pad, mask, border, shadow, size: (w, h) }
    }

    /// `img` (colours premultiplied) with its round corners, border and shadow.
    fn wear(&self, img: &mut RgbaImage) -> Sprite {
        let (w, h) = self.size;
        let mut px = vec![0u8; w * h * 4];
        let (iw, ih) = (img.width() as usize, img.height() as usize);
        let raw = img.as_raw();
        for (k, o) in px.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let (x, y) = (k % w, k / w);
            let mut c = [0f32, 0.0, 0.0, self.shadow.as_ref().map_or(0.0, |s| f32::from(s[k]))];
            let mut over = |s: [f32; 4]| {
                let a = s[3] / 255.0;
                for (d, s) in c.iter_mut().zip(s) {
                    *d = s + *d * (1.0 - a);
                }
            };
            if let Some((ring, color)) = &self.border {
                let a = f32::from(ring[k]) / 255.0 * f32::from(color[3]) / 255.0;
                over([f32::from(color[0]) * a, f32::from(color[1]) * a, f32::from(color[2]) * a, 255.0 * a]);
            }
            if self.mask[k] > 0 && x >= self.pad && y >= self.pad && x - self.pad < iw && y - self.pad < ih {
                let i = ((y - self.pad) * iw + x - self.pad) * 4;
                let a = f32::from(self.mask[k]) / 255.0;
                over([raw[i], raw[i + 1], raw[i + 2], raw[i + 3]].map(|v| f32::from(v) * a));
            }
            *o = c.map(|v| v.round().clamp(0.0, 255.0) as u8);
        }
        Sprite { w, h, px }
    }
}

/// The bar that fills as the film plays, its edge at a part of a pixel.
fn progress(frame: &mut [u8], (w, h): (u32, u32), b: &super::film::Bar, p: f64, opacity: f64) {
    let (w, h) = (w as usize, h as usize);
    let rows = (b.height.round() as usize).clamp(1, h);
    let top = if b.top { 0 } else { h - rows };
    let edge = p.clamp(0.0, 1.0) * w as f64;
    for y in top..top + rows {
        for x in 0..w {
            let along = if b.rtl { w - 1 - x } else { x };
            let full = (edge - along as f64).clamp(0.0, 1.0) as f32;
            let i = (y * w + x) * 3;
            for c in 0..3 {
                let (fa, ba) = (f32::from(b.color[3]) / 255.0 * full, f32::from(b.back[3]) / 255.0);
                let was = f32::from(frame[i + c]);
                let back = was + (f32::from(b.back[c]) - was) * ba;
                let made = back + (f32::from(b.color[c]) - back) * fa;
                frame[i + c] = (was + (made - was) * opacity as f32).round() as u8;
            }
        }
    }
}

impl<'a> SceneRun<'a> {
    fn open(scene: &'a Scene, at: u32, film: &Film) -> Result<SceneRun<'a>> {
        let work = scene.camera.work(film.size);
        let still = scene.camera.kind == super::frame::Move::None;
        let settled = |img: RgbaImage| if still { Pic::Flat(motion::rgb(&img)) } else { Pic::Still(img) };
        let pic = match &scene.source {
            Source::Clip(c) => Pic::Clip(Box::new(Frames::open(c, &scene.framing, work, film.fps, at)?)),
            Source::Still(p) => settled(scene.framing.still(&media::open(p)?, work)),
            Source::Card(a, b, angle) => settled(card(*a, *b, *angle, work)),
        };
        Ok(SceneRun { scene, pic, finish: scene.grade.finish(film.size), overlays: scene.overlays.iter().map(Live::new).collect() })
    }

    /// The scene's frame `k`, its overlays on it.
    fn frame(&mut self, k: u32, stage: &mut Stage) -> Result<Vec<u8>> {
        let (w, h) = stage.size;
        let s = self.scene;
        let t = f64::from(k) / f64::from(s.frames.max(2) - 1);
        let shoot = |img: &RgbaImage| motion::sample(img, s.camera.view(img.dimensions(), (w, h), t), w, h);
        let mut frame = match &mut self.pic {
            Pic::Flat(f) => f.clone(),
            Pic::Still(img) => shoot(img),
            Pic::Clip(f) => {
                f.next()?;
                if k + 1 == s.frames && f.short > stage.fps / 5 {
                    stage.notes.push(format!("{}: the clip ran out; its last frame stands for {:.2} s", s.path, f64::from(f.short) / f64::from(stage.fps)));
                }
                if s.camera.kind == super::frame::Move::None { motion::rgb(&f.img) } else { shoot(&f.img) }
            }
        };
        if let Some(f) = &self.finish {
            f.apply(&mut frame, w, k, 1.0);
        }
        for o in &mut self.overlays {
            o.draw(&mut frame, k, stage)?;
        }
        Ok(frame)
    }
}

/// The brightness the film's own fades leave frame `f`.
pub(super) fn master(film: &Film, f: u32) -> f64 {
    let part = |done: u32, all: u32| if all == 0 { 1.0 } else { (f64::from(done) / f64::from(all)).min(1.0) };
    // The first and last frames are black themselves.
    part(f, film.fade_in) * part(film.frames - 1 - f, film.fade_out)
}

/// Renders the frames `from..to` into an H.264 file; gives what went wrong on the way.
pub(super) fn film(film: &Film, (from, to): (u32, u32), out: &Path, engine: &mut TextEngine) -> Result<Notes> {
    let mut enc = Encoder::start(out, film.size, film.fps, film.crf)?;
    let mut stage = Stage { size: film.size, fps: film.fps, engine, notes: Vec::new() };
    let mut runs: Vec<Option<SceneRun>> = film.scenes.iter().map(|_| None).collect();
    let mut overlays: Vec<Live> = film.overlays.iter().map(Live::new).collect();
    let dims = (film.size.0 as usize, film.size.1 as usize);
    for f in from..to {
        let mut frame: Option<(Vec<u8>, Join)> = None;
        for (i, s) in film.scenes.iter().enumerate() {
            if f >= s.start + s.frames {
                runs[i] = None;
                continue;
            }
            if f < s.start {
                break;
            }
            let k = f - s.start;
            if runs[i].is_none() {
                runs[i] = Some(SceneRun::open(s, k, film)?);
            }
            let Some(run) = &mut runs[i] else { continue };
            let made = run.frame(k, &mut stage)?;
            let shown = match frame.take() {
                Some((was, j)) if j.kind != Kind::Cut => transition(j.kind, j.side, &was, &made, dims, f64::from(k + 1) / f64::from(j.frames + 1)),
                _ => made,
            };
            frame = Some((shown, s.join));
        }
        let (mut frame, _) = frame.ok_or_else(|| super::err(format!("no scene stands at frame {f}")))?;
        for o in &mut overlays {
            o.draw(&mut frame, f, &mut stage)?;
        }
        let bright = master(film, f);
        if bright < 1.0 {
            for v in &mut frame {
                *v = (f64::from(*v) * bright).round() as u8;
            }
        }
        enc.frame(&frame)?;
    }
    enc.finish()?;
    Ok(stage.notes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_coming_never_starts_hidden_nor_ends_moved() {
        let m = Motion { kind: Anim::Rise, frames: 9 };
        let at = |done: u32| {
            let mut p = Put { x: 0.0, y: 0.0, scale: 1.0, opacity: 1.0 };
            act(&mut p, m, along(done, m), Side::Left, (1920, 1080));
            p
        };
        assert!(at(1).opacity > 0.0 && at(1).y > 0.0);
        let ys: Vec<f64> = (1..=10).map(|d| at(d).y).collect();
        assert!(ys.windows(2).all(|p| p[1] < p[0]) && ys[9] == 0.0);
        assert_eq!(at(10), Put { x: 0.0, y: 0.0, scale: 1.0, opacity: 1.0 });
        assert!((overshoot(1.0) - 1.0).abs() < 1e-9 && overshoot(0.0).abs() < 1e-9 && overshoot(0.7) > 1.0);
    }

    #[test]
    fn a_small_picture_wears_round_corners_a_border_and_a_shadow() {
        let framing = media::Framing { crop: None, fit: media::Fit::Cover, focus: (0.5, 0.5), back: [0; 3] };
        let i =
            Inset { shown: Shown::Still("x.png".into()), framing, rect: (0.0, 0.0, 40, 40), radius: 10.0, shadow: 0.5, border: Some((3.0, [255, 0, 0, 255])) };
        let mut img = RgbaImage::from_pixel(40, 40, image::Rgba([0, 255, 0, 255]));
        let d = Dress::new(&i, &img);
        let s = d.wear(&mut img);
        let at = |x: usize, y: usize| <[u8; 4]>::try_from(&s.px[(y * s.w + x) * 4..][..4]).unwrap();
        assert_eq!(at(d.pad + 20, d.pad + 20), [0, 255, 0, 255]);
        assert_eq!(at(d.pad + 20, d.pad - 2), [255, 0, 0, 255], "the border stands outside the picture");
        assert_ne!(at(d.pad, d.pad), [0, 255, 0, 255], "the corner is round");
        let below = at(d.pad + 20, d.pad + 40 + 4);
        assert!(below[..3] == [0, 0, 0] && below[3] > 20, "{below:?}");
    }
}
