//! IbnKabed build: `montage`'s sources: what a file holds, and its frames as a stream.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdout, Command, Stdio};

use image::imageops::{self, FilterType};
use image::{DynamicImage, ImageDecoder, ImageReader, RgbaImage};
use serde_json::{Value, json};

use super::err;
use crate::error::Result;
use crate::ibnkabed_cinema as cinema;
use crate::ibnkabed_motion as motion;

/// What FFprobe says of a file.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Media {
    pub(super) size: Option<(u32, u32)>,
    pub(super) fps: f64,
    pub(super) seconds: f64,
    pub(super) audio: bool,
    /// FFmpeg's `in_color_matrix`: the file's own, or by its height when it says nothing.
    pub(super) matrix: &'static str,
    pub(super) hdr: bool,
}

pub(super) fn probe(path: &Path) -> Result<Media> {
    let out = cinema::run(Command::new(cinema::ffprobe()).args(["-v", "error", "-show_format", "-show_streams", "-of", "json"]).arg(path), "ffprobe")?;
    Ok(media_of(&serde_json::from_slice(&out)?))
}

fn media_of(v: &Value) -> Media {
    let empty = Vec::new();
    let streams = v.get("streams").and_then(Value::as_array).unwrap_or(&empty);
    let kind = |s: &&Value, k: &str| s.get("codec_type").and_then(Value::as_str) == Some(k);
    let cover = |s: &&Value| s.pointer("/disposition/attached_pic").and_then(Value::as_i64) == Some(1);
    let seconds_of = |s: &Value| s.get("duration").and_then(Value::as_str).and_then(|d| d.parse::<f64>().ok());
    let mut m = Media {
        audio: streams.iter().any(|s| kind(&s, "audio")),
        seconds: v.get("format").and_then(seconds_of).unwrap_or(0.0),
        matrix: "bt709",
        ..Media::default()
    };
    if let Some(s) = streams.iter().find(|s| kind(s, "video") && !cover(s))
        && let Some(c) = cinema::clip_of(&json!({"streams": [s], "format": v.get("format")}))
    {
        m.size = Some((c.width, c.height));
        m.fps = c.fps;
        // The container lasts as long as its longest stream; the picture may end before its sound.
        m.seconds = seconds_of(s).unwrap_or(c.seconds);
        m.matrix = match s.get("color_space").and_then(Value::as_str) {
            Some("bt470bg" | "smpte170m") => "smpte170m",
            Some("bt2020nc" | "bt2020c") => "bt2020",
            Some("bt709") => "bt709",
            _ if c.width.min(c.height) < 720 => "smpte170m",
            _ => "bt709",
        };
        m.hdr = matches!(s.get("color_transfer").and_then(Value::as_str), Some("smpte2084" | "arib-std-b67"));
    }
    m
}

/// The part of a video or a sound that plays: from `from` to `to` (seconds of the file), `speed` times as fast.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Clip {
    pub(super) path: PathBuf,
    pub(super) media: Media,
    pub(super) from: f64,
    pub(super) to: f64,
    pub(super) speed: f64,
    /// Make the frames between when slowed (motion-compensated).
    pub(super) smooth: bool,
}

impl Clip {
    pub(super) fn seconds(&self) -> f64 {
        (self.to - self.from) / self.speed
    }
}

/// How a picture of another shape sits in the frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Fit {
    Cover,
    Contain,
    Blur,
}

/// How a source becomes a frame of `size`: the part kept (shares of the source), the fit, where a cover crops.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Framing {
    pub(super) crop: Option<[f64; 4]>,
    pub(super) fit: Fit,
    pub(super) focus: (f64, f64),
    pub(super) back: [u8; 3],
}

impl Framing {
    /// The source's kept part in whole pixels: (x, y, w, h).
    pub(super) fn part(&self, src: (u32, u32)) -> (u32, u32, u32, u32) {
        let Some(c) = self.crop else { return (0, 0, src.0, src.1) };
        let at = |s: f64, full: u32| ((s * f64::from(full)).round() as u32).min(full.saturating_sub(2));
        let (x, y) = (at(c[0], src.0), at(c[1], src.1));
        let len = |s: f64, full: u32, o: u32| ((s * f64::from(full)).round() as u32).clamp(2, full.saturating_sub(o).max(2));
        (x, y, len(c[2], src.0, x), len(c[3], src.1, y))
    }

    /// How many output pixels one source pixel becomes in a frame of `size`.
    pub(super) fn growth(&self, src: (u32, u32), size: (u32, u32)) -> f64 {
        let (_, _, w, h) = self.part(src);
        let (x, y) = (f64::from(size.0) / f64::from(w.max(1)), f64::from(size.1) / f64::from(h.max(1)));
        if self.fit == Fit::Cover { x.max(y) } else { x.min(y) }
    }

    fn scaled(&self, src: (u32, u32), size: (u32, u32)) -> (u32, u32) {
        let (_, _, w, h) = self.part(src);
        let g = self.growth(src, size);
        let side = |v: u32, full: u32| {
            let s = (f64::from(v) * g).round() as u32;
            if self.fit == Fit::Cover { s.max(full) } else { s.clamp(1, full) }
        };
        (side(w, size.0), side(h, size.1))
    }

    /// The FFmpeg filters that do it to a clip, ending in RGBA of `size`.
    pub(super) fn filter(&self, media: &Media, size: (u32, u32)) -> String {
        let src = media.size.unwrap_or(size);
        let (w, h) = size;
        let (sw, sh) = self.scaled(src, size);
        let mut f = String::new();
        if self.crop.is_some() {
            let (x, y, pw, ph) = self.part(src);
            f += &format!("crop={pw}:{ph}:{x}:{y}:exact=1,");
        }
        if media.hdr {
            f += "zscale=t=linear:npl=203,format=gbrpf32le,zscale=p=bt709,tonemap=mobius:param=0.5:peak=5:desat=0,zscale=t=bt709:m=bt709:r=tv,format=yuv444p,";
        }
        let matrix = if media.hdr { "bt709" } else { media.matrix };
        f += &format!("scale={sw}:{sh}:flags=lanczos+accurate_rnd+full_chroma_int+full_chroma_inp:in_color_matrix={matrix},format=rgba");
        match self.fit {
            Fit::Cover => {
                let (x, y) = (f64::from(sw - w) * self.focus.0, f64::from(sh - h) * self.focus.1);
                f += &format!(",crop={w}:{h}:{}:{}", x.round(), y.round());
            }
            Fit::Contain => {
                let [r, g, b] = self.back;
                f += &format!(",pad={w}:{h}:{}:{}:color=0x{r:02x}{g:02x}{b:02x}", (w - sw) / 2, (h - sh) / 2);
            }
            Fit::Blur => {
                let (bw, bh) = ((w / 8).max(2), (h / 8).max(2));
                f += &format!(
                    ",split[f][s];[s]scale={bw}:{bh}:force_original_aspect_ratio=increase:flags=area,crop={bw}:{bh},gblur=sigma={:.2},scale={w}:{h}:flags=bicubic,colorchannelmixer=rr=0.6:gg=0.6:bb=0.6[b];[b][f]overlay={}:{}:format=gbrp,format=rgba",
                    f64::from(bw.min(bh)) * 0.05,
                    (w - sw) / 2,
                    (h - sh) / 2
                );
            }
        }
        f
    }

    /// The same for a still.
    pub(super) fn still(&self, img: &RgbaImage, size: (u32, u32)) -> RgbaImage {
        let (x, y, pw, ph) = self.part(img.dimensions());
        let part = if self.crop.is_some() { imageops::crop_imm(img, x, y, pw, ph).to_image() } else { img.clone() };
        let (w, h) = size;
        if self.fit == Fit::Cover {
            return over(motion::cover(&part, w, h, self.focus, FilterType::Lanczos3).0, self.back);
        }
        let (sw, sh) = self.scaled(img.dimensions(), size);
        let front = imageops::resize(&part, sw, sh, FilterType::Lanczos3);
        let mut out = if self.fit == Fit::Blur {
            let (bw, bh) = ((w / 8).max(2), (h / 8).max(2));
            let small = motion::cover(&part, bw, bh, (0.5, 0.5), FilterType::Triangle).0;
            let mut big = imageops::resize(&imageops::blur(&small, bw.min(bh) as f32 * 0.05), w, h, FilterType::CatmullRom);
            for p in big.pixels_mut() {
                p.0 = p.0.map(|v| (f32::from(v) * 0.6) as u8);
                p.0[3] = 255;
            }
            big
        } else {
            RgbaImage::from_pixel(w, h, image::Rgba([self.back[0], self.back[1], self.back[2], 255]))
        };
        imageops::overlay(&mut out, &front, i64::from((w - sw) / 2), i64::from((h - sh) / 2));
        out
    }
}

impl Framing {
    /// A still cut and scaled to cover `size`, its holes kept, its colours premultiplied (so its edges take no fringe).
    pub(super) fn cutout(&self, img: &RgbaImage, size: (u32, u32)) -> RgbaImage {
        let (x, y, pw, ph) = self.part(img.dimensions());
        let mut part = imageops::crop_imm(img, x, y, pw, ph).to_image();
        for p in part.pixels_mut() {
            let a = u32::from(p.0[3]);
            for v in &mut p.0[..3] {
                *v = ((u32::from(*v) * a + 127) / 255) as u8;
            }
        }
        motion::cover(&part, size.0, size.1, self.focus, FilterType::Lanczos3).0
    }
}

/// A picture with holes laid on a colour, so nothing below the frame shows through.
fn over(mut img: RgbaImage, back: [u8; 3]) -> RgbaImage {
    for p in img.pixels_mut().filter(|p| p.0[3] < 255) {
        let a = f32::from(p.0[3]) / 255.0;
        for (v, b) in p.0.iter_mut().zip(back) {
            *v = (f32::from(*v) * a + f32::from(b) * (1.0 - a)).round() as u8;
        }
        p.0[3] = 255;
    }
    img
}

/// A picture file, turned as its camera says.
pub(super) fn open(path: &Path) -> Result<RgbaImage> {
    let bad = |e: &dyn std::fmt::Display| err(format!("could not read {}: {e}", path.display()));
    let mut dec = ImageReader::open(path)?.with_guessed_format()?.into_decoder().map_err(|e| bad(&e))?;
    let turn = dec.orientation().map_err(|e| bad(&e))?;
    let mut img = DynamicImage::from_decoder(dec).map_err(|e| bad(&e))?;
    img.apply_orientation(turn);
    Ok(img.to_rgba8())
}

/// A clip's frames at the film's rate, one by one from FFmpeg; the last one stays when the clip ends early.
pub(super) struct Frames {
    child: Child,
    pipe: ChildStdout,
    pub(super) img: RgbaImage,
    name: String,
    got: u32,
    /// Frames asked for after the clip's end.
    pub(super) short: u32,
}

/// The filters that time a clip to `fps`.
fn timing(clip: &Clip, fps: u32) -> String {
    if clip.smooth && clip.speed < 1.0 {
        format!("setpts=PTS/{},minterpolate=fps={fps}:mi_mode=mci:mc_mode=aobmc:me_mode=bidir:vsbmc=1", clip.speed)
    } else {
        format!("setpts=PTS/{},fps=fps={fps}:start_time=0", clip.speed)
    }
}

impl Frames {
    /// Opens `clip` at its frame `skip` (of the film's rate), framed to `size`.
    pub(super) fn open(clip: &Clip, framing: &Framing, size: (u32, u32), fps: u32, skip: u32) -> Result<Frames> {
        let at = clip.from + f64::from(skip) * clip.speed / f64::from(fps);
        let mut child = Command::new(cinema::ffmpeg())
            .args(["-hide_banner", "-loglevel", "quiet", "-nostdin", "-ss", &format!("{at:.6}"), "-i"])
            .arg(&clip.path)
            .args(["-filter_complex", &format!("[0:V:0]{},{}[v]", timing(clip, fps), framing.filter(&clip.media, size))])
            .args(["-map", "[v]", "-f", "rawvideo", "-pix_fmt", "rgba", "-"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| crate::ibnkabed_cinema::not_started("FFmpeg", &e))?;
        let pipe = child.stdout.take().ok_or_else(|| err("FFmpeg gave no output"))?;
        let name = format!("{} at {at:.2} s", clip.path.display());
        Ok(Frames { child, pipe, img: RgbaImage::new(size.0, size.1), name, got: 0, short: 0 })
    }

    pub(super) fn next(&mut self) -> Result {
        if self.short > 0 {
            self.short += 1;
            return Ok(());
        }
        let mut buf = vec![0u8; self.img.len()];
        match self.pipe.read_exact(&mut buf) {
            Ok(()) => {
                self.img = RgbaImage::from_raw(self.img.width(), self.img.height(), buf).ok_or_else(|| err("frame size mismatch"))?;
                self.got += 1;
                Ok(())
            }
            Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof && self.got > 0 => {
                self.short = 1;
                Ok(())
            }
            Err(_) => Err(err(format!("FFmpeg gave no frame from {}", self.name))),
        }
    }
}

impl Drop for Frames {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn framing(fit: Fit) -> Framing {
        Framing { crop: None, fit, focus: (0.5, 0.5), back: [0, 0, 0] }
    }

    #[test]
    fn a_file_is_read_with_its_rotation_and_its_colour_matrix() {
        let v = json!({"format": {"duration": "9.0"}, "streams": [
            {"codec_type": "audio"},
            {"codec_type": "video", "width": 1920, "height": 1080, "r_frame_rate": "30/1", "duration": "8.5", "color_transfer": "arib-std-b67",
             "color_space": "bt2020nc", "side_data_list": [{"rotation": -90}]}]});
        let m = media_of(&v);
        assert_eq!((m.size, m.seconds, m.audio, m.matrix, m.hdr), (Some((1080, 1920)), 8.5, true, "bt2020", true));
        let v = json!({"format": {"duration": "3"}, "streams": [{"codec_type": "video", "width": 640, "height": 360, "r_frame_rate": "25/1"}]});
        assert_eq!(media_of(&v).matrix, "smpte170m", "an untagged small clip is SD");
    }

    #[test]
    fn a_cover_fills_and_a_contain_stays_inside() {
        let (src, out) = ((400, 400), (160, 90));
        assert!((framing(Fit::Cover).growth(src, out) - 0.4).abs() < 1e-9);
        assert!((framing(Fit::Contain).growth(src, out) - 0.225).abs() < 1e-9);
        let m = Media { size: Some(src), matrix: "bt709", ..Media::default() };
        assert!(framing(Fit::Cover).filter(&m, out).contains("scale=160:160:") && framing(Fit::Cover).filter(&m, out).ends_with("crop=160:90:0:35"));
        assert!(framing(Fit::Contain).filter(&m, out).contains("pad=160:90:35:0"));
        let half = Framing { crop: Some([0.5, 0.0, 0.5, 1.0]), ..framing(Fit::Cover) };
        assert_eq!(half.part(src), (200, 0, 200, 400));
    }

    #[test]
    fn every_fit_of_a_still_fills_the_frame() {
        let img = RgbaImage::from_pixel(40, 80, image::Rgba([200, 100, 50, 255]));
        for fit in [Fit::Cover, Fit::Contain, Fit::Blur] {
            let out = framing(fit).still(&img, (64, 36));
            assert_eq!(out.dimensions(), (64, 36));
            assert!(out.pixels().all(|p| p.0[3] == 255));
            assert_eq!(out.get_pixel(32, 18).0, [200, 100, 50, 255]);
        }
    }
}
