//! IbnKabed build: `montage`'s subtitle files: SRT and WebVTT in, SRT out.

/// One subtitle: when it stands (seconds) and what it says.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Cue {
    pub(super) start: f64,
    pub(super) end: f64,
    pub(super) text: String,
    /// Each word's own start and end, when they are known.
    pub(super) words: Vec<(f64, f64)>,
}

/// `00:01:02,500`, `01:02.500` or `62.5` as seconds.
fn stamp(s: &str) -> Option<f64> {
    let parts: Vec<&str> = s.trim().split(':').collect();
    if parts.is_empty() || parts.len() > 3 {
        return None;
    }
    let mut t = 0.0;
    for p in &parts {
        let v: f64 = p.trim().replace(',', ".").parse().ok()?;
        if !v.is_finite() || v < 0.0 {
            return None;
        }
        t = t * 60.0 + v;
    }
    Some(t)
}

/// The text without tags (`<i>`, `<c.red>`), SSA overrides (`{\an8}`) and the marks that only steer direction.
fn plain(s: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    while let Some(c) = rest.chars().next() {
        let cut = match c {
            '<' => rest.find('>').filter(|_| rest[1..].starts_with(|n: char| n.is_ascii_alphanumeric() || n == '/')),
            '{' if rest.starts_with("{\\") => rest.find('}'),
            _ => None,
        };
        if let Some(end) = cut {
            rest = &rest[end + 1..];
        } else {
            if !matches!(c, '\u{200E}' | '\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}' | '\u{FEFF}') {
                out.push(c);
            }
            rest = &rest[c.len_utf8()..];
        }
    }
    let out = out.replace("&amp;", "&").replace("&lt;", "<").replace("&gt;", ">").replace("&nbsp;", " ");
    out.lines().map(str::trim).filter(|l| !l.is_empty()).collect::<Vec<_>>().join("\n")
}

/// Reads an SRT or WebVTT file. A block with a broken time is an error that names its line.
pub(super) fn parse(text: &str) -> Result<Vec<Cue>, String> {
    let text = text.trim_start_matches('\u{FEFF}').replace("\r\n", "\n").replace('\r', "\n");
    let lines: Vec<&str> = text.lines().collect();
    let mut cues = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        let Some((from, to)) = lines[i].split_once("-->") else {
            i += 1;
            continue;
        };
        let to = to.split_whitespace().next().unwrap_or("");
        let (Some(start), Some(end)) = (stamp(from), stamp(to)) else {
            return Err(format!("line {}: `{}` is not a time like 00:00:01,000 --> 00:00:03,000", i + 1, lines[i].trim()));
        };
        if end <= start {
            return Err(format!("line {}: the subtitle ends at {end} s, not after its start at {start} s", i + 1));
        }
        let body: Vec<&str> = lines[i + 1..].iter().copied().take_while(|l| !l.trim().is_empty()).collect();
        i += body.len() + 1;
        let text = plain(&body.join("\n"));
        if !text.is_empty() {
            cues.push(Cue { start, end, text, words: Vec::new() });
        }
    }
    if cues.is_empty() { Err("holds no subtitle (SRT or WebVTT)".into()) } else { Ok(cues) }
}

/// The subtitles as an SRT file.
pub(super) fn write(cues: &[Cue]) -> String {
    let t = |s: f64| {
        let ms = (s * 1000.0).round().max(0.0) as u64;
        format!("{:02}:{:02}:{:02},{:03}", ms / 3_600_000, ms / 60_000 % 60, ms / 1000 % 60, ms % 1000)
    };
    cues.iter().enumerate().map(|(i, c)| format!("{}\n{} --> {}\n{}\n\n", i + 1, t(c.start), t(c.end), c.text)).collect()
}

/// Two subtitles from one too long for its lines, cut near its middle, after a mark if one is near; the time is shared
/// by the letters.
pub(super) fn halve(c: &Cue) -> Option<(Cue, Cue)> {
    let words = super::text::words(&c.text);
    if words.len() < 2 {
        return None;
    }
    let all = c.text.chars().count() as f64;
    let cost = |k: usize| {
        let head = &c.text[..words[k].end];
        let off = (head.chars().count() as f64 / all - 0.5).abs();
        let mark = head.ends_with(['.', '!', '?', '؟', '…', ':', ';', '؛', '،', ',']);
        off - if mark { 0.2 } else { 0.0 }
    };
    let k = (0..words.len() - 1).min_by(|a, b| cost(*a).total_cmp(&cost(*b)))?;
    let (head, tail) = (c.text[..words[k].end].to_string(), c.text[words[k + 1].start..].to_string());
    let timed = c.words.len() == words.len();
    let cut = if timed { c.words[k + 1].0 } else { c.start + (c.end - c.start) * head.chars().count() as f64 / all };
    let (a, b) = if timed { (c.words[..=k].to_vec(), c.words[k + 1..].to_vec()) } else { (Vec::new(), Vec::new()) };
    Some((Cue { start: c.start, end: cut, text: head, words: a }, Cue { start: cut, end: c.end, text: tail, words: b }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn srt_and_vtt_are_read_with_their_tags_and_line_ends() {
        let srt = "\u{FEFF}1\r\n00:00:01,000 --> 00:00:02,500\r\n<i>مرحبا</i> بكم\r\nفي العرض\r\n\r\n2\r\n00:01:00,000 --> 00:01:01,000\r\n{\\an8}2 < 3\r\n";
        let c = parse(srt).unwrap();
        assert_eq!((c[0].start, c[0].end, c[0].text.as_str()), (1.0, 2.5, "مرحبا بكم\nفي العرض"));
        assert_eq!((c[1].start, c[1].text.as_str()), (60.0, "2 < 3"));
        let vtt = "WEBVTT\n\nNOTE x\n\nintro\n00:01.000 --> 00:02.000 align:start line:0\n<c.red>Hi</c> &amp; bye\n";
        assert_eq!(parse(vtt).unwrap()[0].text, "Hi & bye");
        assert_eq!(parse(&write(&c)).unwrap(), c);
    }

    #[test]
    fn a_broken_time_names_its_line() {
        assert!(parse("1\n00:00:xx --> 00:00:02,000\nHi\n").unwrap_err().starts_with("line 2:"));
        assert!(parse("1\n00:00:03,000 --> 00:00:02,000\nHi\n").unwrap_err().contains("not after its start"));
        assert!(parse("nothing").is_err());
    }

    #[test]
    fn a_long_subtitle_is_cut_after_a_mark_and_keeps_its_time() {
        let c = Cue { start: 0.0, end: 10.0, text: "one two three, four five six seven".into(), words: Vec::new() };
        let (a, b) = halve(&c).unwrap();
        assert_eq!((a.text.as_str(), b.text.as_str()), ("one two three,", "four five six seven"));
        assert!((a.start, b.end) == (0.0, 10.0) && a.end == b.start && a.end > 3.0 && a.end < 5.0);
    }
}
