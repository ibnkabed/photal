//! IbnKabed build: `montage` as a whole: what its spec refuses, its timeline, and one tiny film.

use photal_text::TextEngine;
use serde_json::{Value, json};

use super::film::{self, Film, What};
use super::frame::Kind;
use super::part;
use crate::test_support::invoke;

fn read(spec: &Value) -> Result<Film, Vec<String>> {
    film::read(spec, std::path::Path::new("."), false, &mut TextEngine::new())
}

fn wrong(spec: &Value) -> Vec<String> {
    read(spec).err().unwrap_or_default()
}

fn card(seconds: f64) -> Value {
    json!({"color": "#204060", "seconds": seconds})
}

#[test]
fn scenes_overlap_by_their_transitions() {
    let f = read(&json!({"transition": {"type": "crossfade", "seconds": 0.5}, "scenes": [card(2.0), card(3.0), card(1.0)]})).map_err(|e| e.join("\n")).unwrap();
    let at: Vec<(u32, u32)> = f.scenes.iter().map(|s| (s.start, s.start + s.frames)).collect();
    assert_eq!(at, [(0, 60), (45, 135), (120, 150)]);
    assert_eq!(f.frames, 150);
    assert_eq!(f.scenes[2].join.kind, Kind::Cut);
}

#[test]
fn cuts_move_to_the_nearest_beat() {
    let f = read(&json!({"beats": {"bpm": 120}, "transition": {"type": "crossfade", "seconds": 0.2}, "scenes": [card(1.9), card(2.3), card(1.0)]}))
        .unwrap_or_else(|e| panic!("{e:?}"));
    let cuts: Vec<f64> = f.scenes[1..].iter().map(|s| f64::from(s.start) + 3.0).collect();
    assert_eq!(cuts, [60.0, 120.0], "2 s and 4 s, the middle of each transition");
}

#[test]
fn every_problem_is_told_at_once_with_its_place() {
    let e = wrong(&json!({
        "fps": 29.97, "colour": 1,
        "scenes": [
            {"video": "nowhere.mp4"},
            {"color": "#000", "seconds": 1, "transition": "disolve"},
            {"still": "x.png", "color": "#fff"},
        ]
    }));
    let all = e.join("\n");
    assert!(all.contains("fps must be a whole number") && all.contains("colour: unknown key"), "{all}");
    assert!(all.contains("scenes[0].video: no such file"), "{all}");
    assert!(all.contains("scenes[1].transition: must be one of cut, crossfade, dip-black"), "{all}");
    assert!(all.contains("scenes[2]: must have exactly one of the keys video, still, color, gradient"), "{all}");
}

#[test]
fn a_transition_longer_than_its_scenes_and_times_outside_the_film_are_refused() {
    let e = wrong(&json!({"transition": {"type": "wipe", "seconds": 0.8}, "scenes": [card(2.0), card(1.0), card(2.0)]}));
    assert_eq!(e, ["scenes[1]: lasts 1.00 s, less than the transitions it shares (0.80 s before it and 0.80 s after it)"]);
    let e = wrong(&json!({"scenes": [card(2.0)], "overlays": [{"text": "Hi", "start": 3}, {"text": "Hi", "end": 1, "seconds": 1}]}));
    assert!(e[0].starts_with("overlays[0]: starts at 3.00 s") && e[1].contains("keep one"), "{e:?}");
    let e = wrong(&json!({"scenes": [{"color": "#fff", "transition": "wipe"}]}));
    assert!(e[0].contains("fade_out"), "{e:?}");
}

#[test]
fn a_text_too_short_or_too_large_is_an_issue_not_an_error() {
    let f = read(&json!({"scenes": [card(3.0)], "overlays": [
        {"text": "A sentence of many words that nobody reads in no time", "start": 0, "end": 0.6, "at": "top"},
        {"text": "Unbreakable", "size": 600, "start": 1}
    ]}))
    .unwrap_or_else(|e| panic!("{e:?}"));
    assert!(f.issues[0].contains("stand clear for") || f.issues[1].contains("stand clear for"), "{:?}", f.issues);
    assert!(f.issues.iter().any(|i| i.starts_with("overlays[1]: the text leaves the safe area")), "{:?}", f.issues);
}

#[test]
fn long_subtitles_become_several_of_two_lines() {
    let words = ["word"; 60].join(" ");
    let f = read(&json!({"size": "short", "scenes": [card(20.0)], "subtitles": {"cues": [{"start": 0, "end": 20, "text": words}]}}))
        .unwrap_or_else(|e| panic!("{e:?}"));
    assert!(f.cues.len() > 2);
    assert!(f.cues.windows(2).all(|c| (c[0].end - c[1].start).abs() < 1e-9));
    assert!(f.overlays.iter().all(|o| matches!(&o.what, What::Text(t) if t.laid.lines() <= 2)));
}

#[test]
fn a_range_is_frames_inside_the_film() {
    assert_eq!(part(Some("1-2.5"), 30, 300).unwrap(), (30, 75));
    assert_eq!(part(Some("9-20"), 30, 300).unwrap(), (270, 300));
    assert!(part(Some("12-18"), 30, 300).is_err() && part(Some("3"), 30, 300).is_err() && part(Some("5-2"), 30, 300).is_err());
}

/// A tiny film end to end: a clip with sound, a still, a card, an Arabic title, a voice. Skipped where there is no FFmpeg.
#[test]
fn a_tiny_film_comes_out_as_planned() {
    let exe = crate::ibnkabed_cinema::ffmpeg();
    let dir = tempfile::tempdir().unwrap();
    let make = |args: &[&str], name: &str| {
        std::process::Command::new(&exe)
            .args(["-hide_banner", "-loglevel", "error", "-y"])
            .args(args)
            .arg(dir.path().join(name))
            .status()
            .is_ok_and(|s| s.success())
    };
    if !make(&["-f", "lavfi", "-i", "testsrc2=s=320x180:r=25:d=2", "-f", "lavfi", "-i", "sine=440:d=2", "-pix_fmt", "yuv420p"], "a.mp4") {
        eprintln!("no FFmpeg here: skipped");
        return;
    }
    assert!(make(&["-f", "lavfi", "-i", "sine=300:d=1"], "v.wav"));
    image::RgbaImage::from_fn(400, 300, |x, y| image::Rgba([(x / 2) as u8, (y / 2) as u8, 90, 255])).save(dir.path().join("b.png")).unwrap();
    let spec = json!({
        "size": [320, 180], "fps": 25, "transition": {"type": "crossfade", "seconds": 0.4},
        "scenes": [
            {"video": "a.mp4", "in": 0.2, "out": 1.6},
            {"still": "b.png", "seconds": 1.2, "camera": "push"},
            {"color": "#203040", "seconds": 1.4, "overlays": [{"text": "مرحبا", "style": "title", "enter": "type"}]}
        ],
        "audio": {"voice": {"file": "v.wav", "start": 1}, "music": {"file": "a.mp4", "gain_db": -6}}
    });
    let (path, out) = (dir.path().join("s.json"), dir.path().join("film.mp4"));
    std::fs::write(&path, spec.to_string()).unwrap();
    let r = invoke(&["montage", "--spec", path.to_str().unwrap(), "--out", out.to_str().unwrap()]);
    assert_eq!(r.code, 0, "{}", r.stderr);
    let v: Value = serde_json::from_str(&r.stdout).unwrap();
    assert_eq!((v["frames"].as_u64(), v["width"].as_u64()), (Some(80), Some(320)), "{v}");
    assert!((v["seconds"].as_f64().unwrap() - 3.2).abs() < 0.03, "{v}");
    assert!((v["loudness"]["lufs"].as_f64().unwrap() + 14.0).abs() < 1.0, "{v}");
    assert_eq!(v["scenes"][1]["start"].as_f64(), Some(1.0));
    let said = v["issues"].to_string();
    assert!(!["black", "frozen", "flash", "lasts", "silence", "clips"].iter().any(|w| said.contains(w)), "{said}");
}
