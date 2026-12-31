//! IbnKabed build: `montage`'s sound: every track placed to the sample, the music ducked under the
//! voice, and the whole brought to its loudness. FFmpeg does the work; this file writes its graph.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::Value;

use super::err;
use super::media::Clip;
use crate::error::Result;
use crate::ibnkabed_cinema as cinema;

pub(super) const RATE: u32 = 48_000;
/// How long before the voice the music starts to give way.
const AHEAD: f64 = 0.15;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Bus {
    /// Speech: what the rest gives way to.
    Voice,
    /// Gives way to the voice by this many dB (0: never).
    Under(f64),
    /// Effects, and all else that stays as it is.
    Free,
}

/// One sound on the film's timeline; times in samples.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Track {
    /// Where in the spec it comes from.
    pub(super) name: String,
    pub(super) clip: Clip,
    pub(super) looped: bool,
    pub(super) start: u64,
    pub(super) len: u64,
    /// The loudness it is brought to first (LUFS), if any.
    pub(super) level: Option<f64>,
    pub(super) gain_db: f64,
    pub(super) fade_in: u64,
    pub(super) fade_out: u64,
    pub(super) bus: Bus,
}

pub(super) fn samples(seconds: f64) -> u64 {
    (seconds * f64::from(RATE)).round().max(0.0) as u64
}

/// Tempo without a change of pitch, in steps `atempo` does well.
fn tempo(speed: f64) -> String {
    let mut s = speed;
    let mut out = String::new();
    while s < 0.5 {
        out += "atempo=0.5,";
        s /= 0.5;
    }
    while s > 2.0 {
        out += "atempo=2.0,";
        s /= 2.0;
    }
    if (s - 1.0).abs() > 1e-9 {
        out += &format!("atempo={s:.8},");
    }
    out
}

impl Track {
    fn input(&self) -> Vec<OsString> {
        let mut v: Vec<OsString> = vec!["-ss".into(), format!("{:.6}", self.clip.from).into()];
        if !self.looped {
            v.extend(["-t".into(), format!("{:.6}", self.clip.to - self.clip.from).into()]);
        }
        v.extend(["-i".into(), self.clip.path.clone().into_os_string()]);
        v
    }

    /// The track alone, before its place on the timeline.
    fn chain(&self) -> String {
        let mut f = format!("aresample={RATE}:async=1:first_pts=0,aformat=sample_fmts=fltp:channel_layouts=stereo,{}", tempo(self.clip.speed));
        if self.looped {
            let size = samples((self.clip.media.seconds - self.clip.from).max(0.1) + 1.0);
            f += &format!("aloop=loop=-1:size={size},");
        }
        f + &format!("atrim=end_sample={},asetpts=N/SR/TB", self.len)
    }

    /// Everything done to the track, `lift` dB louder.
    fn placed(&self, lift: f64) -> String {
        let mut f = self.chain();
        let g = self.gain_db + lift;
        if g.abs() > 1e-6 {
            f += &format!(",volume={g:.3}dB");
        }
        if self.fade_in > 0 {
            f += &format!(",afade=t=in:ss=0:ns={}:curve=qsin", self.fade_in);
        }
        if self.fade_out > 0 {
            f += &format!(",afade=t=out:ss={}:ns={}:curve=qsin", self.len.saturating_sub(self.fade_out), self.fade_out);
        }
        if self.start > 0 {
            f += &format!(",adelay=delays={}S:all=1", self.start);
        }
        f
    }
}

/// The compressor that takes `duck` dB off under a voice at the level voices are brought to.
fn ducker(duck: f64) -> String {
    let ratio = 20.0;
    // The detector reads a voice at −16 LUFS near −14 dB while words are said (measured); what is over the threshold is pressed to 1/20.
    let threshold = 10f64.powf((-14.0 - duck / (1.0 - 1.0 / ratio)) / 20.0);
    format!("sidechaincompress=threshold={threshold:.5}:ratio={ratio}:attack=60:release=900:knee=2:detection=rms:link=maximum")
}

/// The whole mix, `total` samples long, as an FFmpeg graph that ends in `[mix]`. `lifts` are the tracks' own dB.
pub(super) fn graph(tracks: &[Track], lifts: &[f64], total: u64) -> String {
    let mut g = String::new();
    let bus = |of: &dyn Fn(&Track) -> bool| tracks.iter().enumerate().filter(|(_, t)| of(t)).map(|(i, _)| i).collect::<Vec<_>>();
    for (i, t) in tracks.iter().enumerate() {
        g += &format!("[{i}:a:0]{}[t{i}];", t.placed(lifts.get(i).copied().unwrap_or(0.0)));
    }
    let voices = bus(&|t| t.bus == Bus::Voice);
    // One duck for all tracks that give way by the same amount.
    let mut ducks: Vec<f64> = tracks.iter().filter_map(|t| if let Bus::Under(d) = t.bus { Some(d) } else { None }).collect();
    ducks.sort_by(f64::total_cmp);
    ducks.dedup();
    let sum = |ids: &[usize]| {
        format!(
            "{}amix=inputs={}:normalize=0:duration=longest,apad=whole_len={total},atrim=end_sample={total}",
            ids.iter().map(|i| format!("[t{i}]")).collect::<String>(),
            ids.len()
        )
    };
    let mut ends: Vec<String> = Vec::new();
    let keyed = ducks.iter().filter(|d| **d > 0.0).count();
    if !voices.is_empty() {
        g += &sum(&voices);
        if keyed > 0 {
            let keys: String = (0..keyed).map(|k| format!("[k{k}]")).collect();
            g += &format!(",asplit={}[voice]{keys};", keyed + 1);
        } else {
            g += "[voice];";
        }
        ends.push("[voice]".into());
    }
    let mut key = 0;
    for (n, d) in ducks.iter().enumerate() {
        g += &sum(&bus(&|t| t.bus == Bus::Under(*d)));
        if *d > 0.0 && !voices.is_empty() {
            let ahead = samples(AHEAD);
            g += &format!("[u{n}];[k{key}]atrim=start_sample={ahead},asetpts=N/SR/TB,apad=whole_len={total}[key{key}];[u{n}][key{key}]{}[b{n}];", ducker(*d));
            key += 1;
        } else {
            g += &format!("[b{n}];");
        }
        ends.push(format!("[b{n}]"));
    }
    let free = bus(&|t| t.bus == Bus::Free);
    if !free.is_empty() {
        g += &format!("{}[free];", sum(&free));
        ends.push("[free]".into());
    }
    g + &format!("{}amix=inputs={}:normalize=0:duration=longest,apad=whole_len={total},atrim=end_sample={total}[mix]", ends.concat(), ends.len())
}

/// The film's own fades on the whole mix: `fades` are the frames in and out, and the frame rate.
fn closing((fade_in, fade_out, fps): (u32, u32, u32), total: u64) -> String {
    let len = |f: u32| samples(f64::from(f) / f64::from(fps.max(1))).min(total);
    let mut g = String::from(";[mix]anull");
    if fade_in > 0 {
        g += &format!(",afade=t=in:ss=0:ns={}", len(fade_in));
    }
    if fade_out > 0 {
        g += &format!(",afade=t=out:ss={}:ns={}", total - len(fade_out), len(fade_out));
    }
    g + "[film]"
}

/// What a sound measures (EBU R 128).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Loudness {
    pub(super) lufs: f64,
    pub(super) peak: f64,
}

fn loudness_of(log: &str) -> Option<Loudness> {
    let v: Value = serde_json::from_str(log.get(log.rfind('{')?..=log.rfind('}')?)?).ok()?;
    let n = |k: &str| v.get(k).and_then(Value::as_str).and_then(|s| s.parse::<f64>().ok());
    Some(Loudness { lufs: n("input_i")?, peak: n("input_tp")? })
}

/// Runs FFmpeg and gives back what it logged.
pub(super) fn logged(cmd: &mut Command) -> Result<String> {
    let out = cmd.stdin(std::process::Stdio::null()).output().map_err(|e| crate::ibnkabed_cinema::not_started("FFmpeg", &e))?;
    let log = String::from_utf8_lossy(&out.stderr).into_owned();
    if out.status.success() {
        Ok(log)
    } else {
        Err(err(format!("FFmpeg failed: {}", log.trim().lines().rev().take(6).collect::<Vec<_>>().into_iter().rev().collect::<Vec<_>>().join(" | "))))
    }
}

/// The loudness of what `input` holds after `chain`.
pub(super) fn measure(input: &[OsString], chain: &str) -> Result<Loudness> {
    let comma = if chain.is_empty() { "" } else { "," };
    let log = logged(Command::new(cinema::ffmpeg()).args(["-hide_banner", "-nostats", "-nostdin"]).args(input).args([
        "-map",
        "0:a:0",
        "-af",
        &format!("{chain}{comma}loudnorm=I=-14:TP=-1:LRA=11:print_format=json"),
        "-f",
        "null",
        "-",
    ]))?;
    loudness_of(&log).ok_or_else(|| err("FFmpeg's loudnorm gave no measure"))
}

/// The loudness of a finished film's sound, and its silent stretches (seconds).
pub(super) fn listen(film: &Path) -> Result<(Loudness, Vec<(f64, f64)>)> {
    let log = logged(Command::new(cinema::ffmpeg()).args(["-hide_banner", "-nostats", "-nostdin", "-i"]).arg(film).args([
        "-map",
        "0:a:0",
        "-af",
        "silencedetect=n=-50dB:d=1.5,loudnorm=I=-14:TP=-1:LRA=11:print_format=json",
        "-f",
        "null",
        "-",
    ]))?;
    Ok((loudness_of(&log).ok_or_else(|| err("FFmpeg's loudnorm gave no measure"))?, silences(&log)))
}

fn silences(log: &str) -> Vec<(f64, f64)> {
    let after = |l: &str, key: &str| l.split_once(key).and_then(|(_, r)| r.split_whitespace().next()?.parse::<f64>().ok());
    let mut out: Vec<(f64, f64)> = Vec::new();
    for l in log.lines() {
        if let Some(s) = after(l, "silence_start: ") {
            out.push((s.max(0.0), f64::INFINITY));
        } else if let (Some(e), Some(last)) = (after(l, "silence_end: "), out.last_mut()) {
            last.1 = e;
        }
    }
    out
}

/// Mixes the tracks into `work`/mix.wav, and brings the whole to `target` LUFS with peaks under `peak` dBTP. Gives the
/// file.
pub(super) fn mix(tracks: &[Track], total: u64, loudness: Option<(f64, f64)>, fades: (u32, u32, u32), work: &Path) -> Result<PathBuf> {
    let wav = work.join("mix.wav");
    let mut cmd = Command::new(cinema::ffmpeg());
    cmd.args(["-hide_banner", "-loglevel", "error", "-nostdin", "-y"]);
    if tracks.is_empty() {
        let len = f64::from(u32::try_from(total).unwrap_or(u32::MAX)) / f64::from(RATE);
        cmd.args(["-f", "lavfi", "-i", &format!("anullsrc=r={RATE}:cl=stereo:d={len:.6}"), "-c:a", "pcm_f32le"]).arg(&wav);
        cinema::run(&mut cmd, "FFmpeg (silence)")?;
        return Ok(wav);
    }
    let mut lifts = Vec::new();
    for t in tracks {
        let lift = match t.level {
            Some(level) => {
                let m = measure(&t.input(), &t.chain())?;
                if m.lufs.is_finite() && m.lufs > -65.0 { (level - m.lufs).clamp(-30.0, 24.0) } else { 0.0 }
            }
            None => 0.0,
        };
        lifts.push(lift);
        cmd.args(t.input());
    }
    let script = work.join("mix.txt");
    std::fs::write(&script, graph(tracks, &lifts, total) + &closing(fades, total))?;
    cmd.arg("-/filter_complex").arg(&script).args(["-map", "[film]", "-c:a", "pcm_f32le", "-rf64", "auto"]).arg(&wav);
    cinema::run(&mut cmd, "FFmpeg (mixing the sound)")?;
    match loudness {
        Some((target, peak)) => level(&wav, target, peak, work),
        None => Ok(wav),
    }
}

/// The two-pass loudness: measure, then one steady gain; a limiter holds the peaks only when that gain would lift them
/// over the ceiling (loudnorm's own answer there is to ride the volume, which pumps).
fn level(wav: &Path, target: f64, peak: f64, work: &Path) -> Result<PathBuf> {
    let input = |p: &Path| vec![OsString::from("-i"), p.as_os_str().to_os_string()];
    let first = measure(&input(wav), "")?;
    if !first.lufs.is_finite() || first.lufs < -65.0 {
        return Ok(wav.to_path_buf());
    }
    // AAC lifts peaks a little.
    let ceiling = peak - 0.5;
    let mut gain = target - first.lufs;
    let out = work.join("level.wav");
    for _ in 0..3 {
        let limit = if first.peak + gain > ceiling {
            format!(",aresample=192000,alimiter=limit={:.5}:attack=4:release=60:level=0:latency=1,aresample={RATE}", 10f64.powf(ceiling / 20.0))
        } else {
            String::new()
        };
        cinema::run(
            Command::new(cinema::ffmpeg())
                .args(["-hide_banner", "-loglevel", "error", "-nostdin", "-y", "-i"])
                .arg(wav)
                .args(["-af", &format!("volume={gain:.3}dB{limit}"), "-c:a", "pcm_f32le", "-rf64", "auto"])
                .arg(&out),
            "FFmpeg (loudness)",
        )?;
        if limit.is_empty() {
            break;
        }
        // What the limiter took is given back.
        let short = target - measure(&input(&out), "")?.lufs;
        if short.abs() < 0.2 {
            break;
        }
        gain += short;
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ibnkabed_montage::media::Media;

    fn track(bus: Bus, start: u64) -> Track {
        let clip = Clip { path: "a.wav".into(), media: Media { seconds: 2.0, ..Media::default() }, from: 0.0, to: 2.0, speed: 1.0, smooth: false };
        Track { name: "t".into(), clip, looped: false, start, len: 96_000, level: None, gain_db: 0.0, fade_in: 0, fade_out: 0, bus }
    }

    #[test]
    fn the_music_is_keyed_by_the_voice_a_little_ahead_of_it() {
        let g = graph(&[track(Bus::Under(10.0), 0), track(Bus::Voice, 48_000), track(Bus::Free, 10)], &[-3.0, 0.0, 0.0], 480_000);
        assert!(g.contains("[0:a:0]") && g.contains("volume=-3.000dB[t0];"), "{g}");
        assert!(g.contains("adelay=delays=48000S:all=1[t1];"), "{g}");
        assert!(g.contains("[t1]amix=inputs=1:normalize=0:duration=longest,apad=whole_len=480000,atrim=end_sample=480000,asplit=2[voice][k0];"), "{g}");
        assert!(g.contains("[k0]atrim=start_sample=7200,") && g.contains("[u0][key0]sidechaincompress=threshold="), "{g}");
        assert!(g.ends_with("[voice][b0][free]amix=inputs=3:normalize=0:duration=longest,apad=whole_len=480000,atrim=end_sample=480000[mix]"), "{g}");
    }

    #[test]
    fn with_no_voice_nothing_ducks() {
        let g = graph(&[track(Bus::Under(10.0), 0)], &[0.0], 9600);
        assert!(!g.contains("sidechain") && !g.contains("[voice]"), "{g}");
        assert!(g.contains("[b0]amix=inputs=1"), "{g}");
        let g = graph(&[track(Bus::Under(0.0), 0), track(Bus::Voice, 0)], &[0.0, 0.0], 9600);
        assert!(!g.contains("sidechain") && !g.contains("asplit"), "{g}");
    }

    #[test]
    fn tempo_is_split_into_steps_that_multiply_to_the_speed() {
        for s in [0.25, 0.4, 0.75, 1.0, 1.5, 3.0, 8.0] {
            let made: f64 = tempo(s).split(',').filter(|p| !p.is_empty()).map(|p| p["atempo=".len()..].parse::<f64>().unwrap()).product();
            assert!((made - s).abs() < 1e-6, "{s}: {}", tempo(s));
        }
    }

    #[test]
    fn fades_and_a_loop_are_written_in_samples() {
        let t = Track { looped: true, fade_in: 480, fade_out: 960, ..track(Bus::Under(0.0), 0) };
        let f = t.placed(0.0);
        assert!(
            f.contains("aloop=loop=-1:size=144000,atrim=end_sample=96000") && f.contains("afade=t=in:ss=0:ns=480") && f.contains("afade=t=out:ss=95040:ns=960"),
            "{f}"
        );
        assert!(!t.input().contains(&OsString::from("-t")));
    }

    #[test]
    fn the_measure_is_read_from_the_log() {
        let l = loudness_of("x\n[Parsed_loudnorm_0]\n{\n\"input_i\" : \"-23.10\",\n\"input_tp\" : \"-5.00\"\n}\n").unwrap();
        assert_eq!((l.lufs, l.peak), (-23.1, -5.0));
        assert_eq!(
            silences("[s] silence_start: 1.5\n[s] silence_end: 3.25 | silence_duration: 1.75\n[s] silence_start: 9\n"),
            [(1.5, 3.25), (9.0, f64::INFINITY)]
        );
        assert!(!loudness_of("{\"input_i\":\"-inf\",\"input_tp\":\"-inf\"}").unwrap().lufs.is_finite());
    }
}
