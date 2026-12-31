//! IbnKabed build: `design`'s type setting. Text is measured once at a reference size by the app's
//! own text engine, then wrapped, balanced and fitted by arithmetic, so choosing the largest size that fits is cheap.

use std::collections::{HashMap, HashSet};
use std::ops::Range;

use photal_doc::TextLayer;
use photal_doc::text::{CharStyle, ParagraphRun, ParagraphStyle, TextAlign, TextDirection, TextRun};
use photal_text::{TextEngine, TextLayout};

use super::spec::{Dir, Highlight, Rgba, Size, Text, Wrap, nearest};

/// The size everything is measured at.
const REF: f64 = 200.0;

/// Arabic letters and marks, in all their blocks.
pub(super) fn is_arabic(c: char) -> bool {
    matches!(c as u32, 0x0600..=0x06FF | 0x0750..=0x077F | 0x0870..=0x08FF | 0xFB50..=0xFDFF | 0xFE70..=0xFEFF)
}

/// A letter that decides the direction; Arabic digits and punctuation do not.
fn is_arabic_letter(c: char) -> bool {
    is_arabic(c) && c.is_alphabetic()
}

/// A character that has no script of its own and goes with the letters beside it.
fn is_neutral(c: char) -> bool {
    !c.is_alphabetic()
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Segment {
    pub(super) range: Range<usize>,
    pub(super) family: String,
    pub(super) weight: u16,
    pub(super) italic: bool,
    pub(super) scale: f64,
    pub(super) tracking: f64,
    pub(super) color: Option<Rgba>,
    pub(super) underline: bool,
    pub(super) strike: bool,
    pub(super) arabic: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Word {
    start: usize,
    end: usize,
    /// At the reference size.
    width: f64,
    /// The space after it.
    space: f64,
}

/// A text ready to be wrapped at any size.
#[derive(Clone, Debug)]
pub(super) struct Prepared {
    pub(super) text: String,
    pub(super) segments: Vec<Segment>,
    pub(super) highlights: Vec<(Range<usize>, Highlight)>,
    /// The words of each hard line.
    lines: Vec<Vec<Word>>,
    pub(super) rtl: bool,
    pub(super) line_height: f64,
    /// (kind, message) of what the fonts could not give.
    pub(super) issues: Vec<(&'static str, String)>,
}

/// A text at its final size: every number in pixels, from the top left of its own box.
#[derive(Clone, Debug)]
pub(super) struct Shaped {
    pub(super) size: f64,
    /// The text with a line break where each line ends; same bytes as [`Prepared::text`].
    pub(super) text: String,
    pub(super) lines: usize,
    pub(super) width: f64,
    pub(super) height: f64,
    /// From the top of the box to the first baseline.
    pub(super) baseline: f64,
    pub(super) leading: f64,
    /// The text could not be made to fit what it was given.
    pub(super) overflow: bool,
}

pub(super) struct Setter<'e> {
    pub(super) engine: &'e mut TextEngine,
    covers: HashMap<(String, u16, bool), HashSet<char>>,
    /// Letter tops and tail depths at the reference size.
    metrics: HashMap<(String, u16, bool, bool), (f64, f64)>,
}

impl<'e> Setter<'e> {
    pub(super) fn new(engine: &'e mut TextEngine) -> Self {
        Self { engine, covers: HashMap::new(), metrics: HashMap::new() }
    }

    fn covers(&mut self, family: &str, weight: u16, italic: bool, c: char) -> bool {
        let key = (family.to_string(), weight, italic);
        if !self.covers.contains_key(&key) {
            let set = self.engine.fonts.charmap(family, weight, italic).into_iter().collect();
            self.covers.insert(key.clone(), set);
        }
        self.covers.get(&key).is_some_and(|s| s.contains(&c))
    }

    /// The families as installed; a missing one is reported and dropped.
    fn installed(&mut self, wanted: &[String], issues: &mut Vec<(&'static str, String)>, arabic: bool) -> Vec<String> {
        let mut out = Vec::new();
        for name in wanted {
            if self.engine.fonts.has_family(name) {
                out.push(name.clone());
                continue;
            }
            let all = self.engine.fonts.families();
            let hint = nearest(name, all.iter().map(String::as_str)).map(|k| format!("; did you mean \"{k}\"?")).unwrap_or_default();
            let instead = if wanted.len() > 1 { "the next family in the list".to_string() } else { format!("\"{}\"", stand_in(arabic)) };
            issues.push(("font", format!("the font \"{name}\" is not on this machine, {instead} was used{hint} (`design --list fonts`)")));
        }
        if out.is_empty() {
            out.push(stand_in(arabic).into());
        }
        out
    }

    /// Joins the runs, gives every letter a family that has it, and measures the words.
    pub(super) fn prepare(&mut self, t: &Text, dir: Option<Dir>, design: Dir) -> Prepared {
        let mut issues = Vec::new();
        let mut text = String::new();
        let mut segments: Vec<Segment> = Vec::new();
        let mut highlights = Vec::new();
        let whole: String = t.runs.iter().map(|r| r.text.as_str()).collect();
        let arabic = whole.chars().any(is_arabic_letter);
        let first_strong = whole.chars().find(|c| c.is_alphabetic());
        let latin = whole.chars().any(|c| c.is_alphabetic() && !is_arabic(c));
        let rtl = match dir {
            Some(d) => d == Dir::Rtl,
            None if arabic && latin => design == Dir::Rtl || first_strong.is_some_and(is_arabic),
            // Digits and signs alone go the way of their script, so that ٥٠٪ has its sign on the left.
            None => arabic || (first_strong.is_none() && whole.chars().any(is_arabic)),
        };
        let base = self.installed(&t.fonts, &mut issues, arabic);
        for (n, run) in t.runs.iter().enumerate() {
            let start = text.len();
            let weight = run.weight.unwrap_or(t.weight);
            let italic = run.italic.unwrap_or(t.italic);
            let families = match &run.fonts {
                Some(f) => self.installed(f, &mut issues, run.text.chars().any(is_arabic_letter)),
                None => base.clone(),
            };
            let mut chars: Vec<char> = tidy(&run.text, text.is_empty() || text.ends_with([' ', '\n'])).chars().collect();
            if rtl {
                let next = t.runs.get(n + 1).and_then(|r| r.text.trim_start().chars().next());
                anchor_spaces(&mut chars, text.chars().last(), next);
            }
            let picked = self.families(&chars, &families, weight, italic, &mut issues);
            for (i, c) in chars.iter().enumerate() {
                let at = text.len();
                text.push(*c);
                let near = |c: &char| is_arabic(*c);
                let made = Segment {
                    range: at..text.len(),
                    family: picked[i].clone(),
                    weight,
                    italic,
                    scale: run.scale,
                    // Letter spacing would cut Arabic's joined letters apart.
                    tracking: if near(c) { 0.0 } else { run.tracking.unwrap_or(t.tracking) },
                    color: run.color,
                    underline: run.underline,
                    strike: run.strike,
                    arabic: is_arabic(*c),
                };
                match segments.last_mut() {
                    // The script alone does not break a run: shaping sees whole words.
                    Some(s) if same_style(s, &made) => {
                        s.range.end = text.len();
                        s.arabic |= made.arabic;
                    }
                    _ => segments.push(made),
                }
            }
            if let Some(h) = &run.highlight {
                highlights.push((start..text.len(), h.clone()));
            }
        }
        while text.ends_with([' ', '\n']) {
            text.pop();
        }
        for s in &mut segments {
            s.range.end = s.range.end.min(text.len());
        }
        segments.retain(|s| s.range.start < s.range.end);
        for (r, _) in &mut highlights {
            r.end = r.end.min(text.len());
        }
        if let Some(h) = &t.highlight {
            highlights.insert(0, (0..text.len(), h.clone()));
        }
        let mut p =
            Prepared { text, segments, highlights, lines: Vec::new(), rtl, line_height: t.line_height.unwrap_or(if arabic { 1.4 } else { 1.2 }), issues };
        let layout = self.layout(&p, &p.text.clone(), REF, 0, 72.0);
        self.weights(&layout, &mut p);
        p.lines = words(&p.text, &layout, t.wrap == Wrap::None);
        p
    }

    /// A family for each character: the first in the list that has it, and neutral characters go with their neighbours.
    fn families(&mut self, chars: &[char], list: &[String], weight: u16, italic: bool, issues: &mut Vec<(&'static str, String)>) -> Vec<String> {
        let mut out: Vec<Option<String>> = vec![None; chars.len()];
        let mut lacking: Vec<(char, String)> = Vec::new();
        let pick = |me: &mut Self, c: char| list.iter().find(|f| me.covers(f, weight, italic, c)).cloned();
        for (i, &c) in chars.iter().enumerate() {
            if is_neutral(c) {
                continue;
            }
            out[i] = pick(self, c).or_else(|| {
                let other = stand_in(is_arabic(c)).to_string();
                lacking.push((c, other.clone()));
                Some(other)
            });
        }
        for i in 0..chars.len() {
            if out[i].is_some() {
                continue;
            }
            let c = chars[i];
            let before = if i > 0 { out[i - 1].clone() } else { None };
            let after = out[i..].iter().flatten().next().cloned();
            // Marks and joiners stay with their letter whatever the font says.
            let bound = c.is_whitespace() || (0x064B..=0x065F).contains(&(c as u32)) || matches!(c, '\u{200C}'..='\u{200F}' | '\u{0670}');
            let near = [before, after].into_iter().flatten().find(|f| bound || self.covers(f, weight, italic, c));
            out[i] = near.or_else(|| pick(self, c)).or_else(|| {
                if !bound {
                    lacking.push((c, "a system font".into()));
                }
                list.first().cloned()
            });
        }
        lacking.sort();
        lacking.dedup();
        let mut by: HashMap<String, String> = HashMap::new();
        for (c, f) in lacking {
            by.entry(f).or_default().push(c);
        }
        for (f, letters) in by {
            let some: String = letters.chars().take(12).collect();
            issues.push(("glyph", format!("{} has no \"{some}\"; drawn with {f}. Give \"font\" a list whose second family has them", list.join(", "))));
        }
        out.into_iter().map(|f| f.unwrap_or_else(|| stand_in(false).into())).collect()
    }

    /// Reports a weight the family does not have, drawn by thickening the nearest one.
    fn weights(&mut self, layout: &TextLayout, p: &mut Prepared) {
        let mut seen = HashSet::new();
        for g in &layout.glyphs {
            let (Some(face), Some(style)) = (layout.faces.get(g.face as usize), layout.styles.get(g.style as usize)) else { continue };
            if !face.embolden || !seen.insert((style.font_family.clone(), style.weight)) {
                continue;
            }
            let mut has: Vec<u16> = self.engine.fonts.faces(&style.font_family).iter().map(|f| f.weight as u16).collect();
            has.sort_unstable();
            has.dedup();
            p.issues.push((
                "font",
                format!(
                    "\"{}\" has no weight {}: a lighter one was thickened. It has {}",
                    style.font_family,
                    style.weight,
                    has.iter().map(u16::to_string).collect::<Vec<_>>().join(", ")
                ),
            ));
        }
    }

    /// The text layer the engine would hold, as point text whose lines all end at their own break.
    pub(super) fn layer(p: &Prepared, text: &str, size: f64, align: i8) -> TextLayer {
        let style = |s: &Segment| CharStyle {
            font_family: s.family.clone(),
            weight: s.weight,
            italic: s.italic,
            size_pt: (size * s.scale) as f32,
            tracking: s.tracking as f32,
            leading_pt: Some((size * p.line_height) as f32),
            underline: s.underline,
            strikethrough: s.strike,
            ..Default::default()
        };
        let paragraph = ParagraphStyle {
            align: match align {
                0 => TextAlign::Center,
                1 => TextAlign::Right,
                _ => TextAlign::Left,
            },
            direction: if p.rtl { TextDirection::Rtl } else { TextDirection::Ltr },
            ..Default::default()
        };
        let mut t = TextLayer {
            runs: p.segments.iter().map(|s| TextRun { len: s.range.len(), style: style(s) }).collect(),
            paragraphs: vec![ParagraphRun { len: text.len(), style: paragraph }],
            text: text.to_string(),
            ..Default::default()
        };
        t.sync_summary();
        t
    }

    pub(super) fn layout(&mut self, p: &Prepared, text: &str, size: f64, align: i8, dpi: f32) -> TextLayout {
        self.engine.layout(&Self::layer(p, text, size, align), dpi)
    }

    /// How far the letters rise above the baseline and hang below it, at the reference size: a capital for Latin; for
    /// Arabic an alef, and half of a tail, which is where the eye puts the bottom of an Arabic line.
    fn letter_box(&mut self, s: &Segment) -> (f64, f64) {
        let key = (s.family.clone(), s.weight, s.italic, s.arabic);
        if let Some(m) = self.metrics.get(&key) {
            return *m;
        }
        let mut ink = |probe: &str| {
            let one = Segment { range: 0..probe.len(), scale: 1.0, tracking: 0.0, ..s.clone() };
            let p = Prepared {
                text: probe.into(),
                segments: vec![one],
                highlights: Vec::new(),
                lines: Vec::new(),
                rtl: s.arabic,
                line_height: 1.2,
                issues: Vec::new(),
            };
            let l = self.layout(&p, probe, REF, -1, 72.0);
            photal_text::render::ink_bounds(&l)
        };
        let made = if s.arabic {
            let top = ink("ا").map_or(REF * 0.7, |b| -b[1]);
            let tail = ink("ع").map_or(REF * 0.3, |b| b[3]);
            (top, (tail * 0.5).max(0.0))
        } else {
            (ink("H").map_or(REF * 0.7, |b| -b[1]), 0.0)
        };
        self.metrics.insert(key, made);
        made
    }

    /// The text wrapped at `size` within `width`.
    fn wrapped(p: &Prepared, wrap: Wrap, size: f64, width: f64) -> Vec<Range<usize>> {
        let k = size / REF;
        let room = width / k;
        p.lines.iter().flat_map(|words| if wrap == Wrap::None { whole_line(words) } else { break_line(words, room, wrap == Wrap::Balance) }).collect()
    }

    fn widest(p: &Prepared, lines: &[Range<usize>], size: f64) -> f64 {
        let mut most: f64 = 0.0;
        for words in &p.lines {
            for l in lines {
                let inside: Vec<&Word> = words.iter().filter(|w| w.start >= l.start && w.end <= l.end).collect();
                if let Some((last, before)) = inside.split_last() {
                    most = most.max(before.iter().map(|w| w.width + w.space).sum::<f64>() + last.width);
                }
            }
        }
        most * size / REF
    }

    /// Top of the first line's letters and bottom of the last line's, at `size`.
    fn trim(&mut self, p: &Prepared, lines: &[Range<usize>], size: f64) -> (f64, f64) {
        let k = size / REF;
        let mut edge = |line: Option<&Range<usize>>| {
            let mut m = (0f64, 0f64);
            for s in &p.segments {
                if line.is_some_and(|l| s.range.start < l.end && s.range.end > l.start) {
                    let (up, down) = self.letter_box(s);
                    m = (m.0.max(up * s.scale), m.1.max(down * s.scale));
                }
            }
            m
        };
        let (top, _) = edge(lines.first());
        let (_, bottom) = edge(lines.last());
        (top * k, bottom * k)
    }

    /// Sets the text within `width` and, for a fitted one, `height`.
    pub(super) fn shape(&mut self, t: &Text, p: &Prepared, width: f64, height: Option<f64>) -> Shaped {
        const SLACK: f64 = 0.05;
        let most_lines = match (t.max_lines, t.size) {
            (Some(n), _) => n,
            (None, Size::Fit(..)) if height.is_none() => 2.max(p.lines.len()),
            _ => usize::MAX,
        };
        let mut at = |size: f64| {
            let lines = Self::wrapped(p, t.wrap, size, width + SLACK);
            let (top, bottom) = self.trim(p, &lines, size);
            let tall = top + bottom + lines.len().saturating_sub(1) as f64 * size * p.line_height;
            let wide = Self::widest(p, &lines, size);
            let fits = wide <= width + SLACK * 2.0 && lines.len() <= most_lines && height.is_none_or(|h| tall <= h + SLACK);
            (lines, top, tall, wide, fits)
        };
        let size = match t.size {
            Size::Fixed(s) => s,
            Size::Fit(lo, hi) => {
                // The largest whole size that fits. A larger size never wraps better, so halving is safe.
                let (mut good, mut bad) = (lo, hi.floor() + 1.0);
                if at(hi).4 {
                    good = hi;
                } else {
                    while bad - good > 1.0 {
                        let mid = ((good + bad) / 2.0).floor().max(good + 1.0).min(bad - 0.5);
                        if at(mid).4 { good = mid } else { bad = mid }
                    }
                }
                good
            }
        };
        let (lines, top, tall, wide, fits) = at(size);
        // The spaces the lines break at become the breaks: the same bytes, so every run keeps its place.
        let mut bytes = p.text.clone().into_bytes();
        for pair in lines.windows(2) {
            if let Some(b) = bytes.get_mut(pair[0].end) {
                *b = b'\n';
            }
        }
        let text = String::from_utf8(bytes).unwrap_or_else(|_| p.text.clone());
        Shaped { size, text, lines: lines.len(), width: wide, height: tall, baseline: top, leading: size * p.line_height, overflow: !fits }
    }
}

pub(super) fn stand_in(arabic: bool) -> &'static str {
    if arabic { "Cairo" } else { "Inter" }
}

fn same_style(a: &Segment, b: &Segment) -> bool {
    a.family == b.family
        && a.weight == b.weight
        && a.italic == b.italic
        && a.scale == b.scale
        && a.tracking == b.tracking
        && a.color == b.color
        && a.underline == b.underline
        && a.strike == b.strike
}

/// In a right-to-left line that opens with figures or Latin, the space before the Arabic that follows is taken by the
/// line breaker for a trailing one, and the line is set one space too far right. An invisible right-to-left mark before
/// that space keeps it inside the line.
fn anchor_spaces(chars: &mut Vec<char>, before: Option<char>, next: Option<char>) {
    let mut i = 0;
    while i < chars.len() {
        let prev = if i > 0 { Some(chars[i - 1]) } else { before };
        let after = chars.get(i + 1).copied().or(next);
        let strange = |c: char| !c.is_whitespace() && (c.is_numeric() || !is_arabic(c)) && c != '\u{200F}';
        if chars[i] == ' ' && prev.is_some_and(strange) && after.is_some_and(is_arabic_letter) {
            chars.insert(i, '\u{200F}');
            i += 1;
        }
        i += 1;
    }
}

/// One space where several were written, and none beside a line break.
fn tidy(s: &str, after_space: bool) -> String {
    let mut out = String::new();
    let mut space = after_space;
    for c in s.replace("\r\n", "\n").replace(['\r', '\u{2028}'], "\n").replace('\t', " ").chars() {
        if c == ' ' && (space || out.ends_with(' ')) {
            continue;
        }
        if c == '\n' && out.ends_with(' ') {
            out.pop();
        }
        space = c == '\n';
        out.push(c);
    }
    out
}

/// The words of each hard line with their widths, from a layout where nothing is wrapped.
fn words(text: &str, layout: &TextLayout, whole: bool) -> Vec<Vec<Word>> {
    let mut lines = Vec::new();
    let mut start = 0;
    for part in text.split('\n') {
        let end = start + part.len();
        let mut found: Vec<Word> = Vec::new();
        let mut at = start;
        for piece in part.split(' ') {
            found.push(Word { start: at, end: at + piece.len(), width: 0.0, space: 0.0 });
            at += piece.len() + 1;
            if whole {
                found = vec![Word { start, end, width: 0.0, space: 0.0 }];
                break;
            }
        }
        lines.push(found);
        start = end + 1;
    }
    for c in &layout.clusters {
        let Some(word) = lines.iter_mut().flatten().rev().find(|w| w.start <= c.range.start) else { continue };
        if c.range.start < word.end {
            word.width += f64::from(c.advance);
        } else if text.as_bytes().get(c.range.start) == Some(&b' ') {
            word.space += f64::from(c.advance);
        }
    }
    lines
}

fn whole_line(words: &[Word]) -> Vec<Range<usize>> {
    match (words.first(), words.last()) {
        (Some(a), Some(b)) => std::iter::once(a.start..b.end).collect(),
        _ => Vec::new(),
    }
}

/// Fills each line as far as it goes.
fn greedy(words: &[Word], room: f64) -> Vec<Range<usize>> {
    let mut out: Vec<Range<usize>> = Vec::new();
    let mut used = 0.0;
    let mut gap = 0.0;
    for w in words {
        match out.last_mut() {
            Some(line) if used + gap + w.width <= room => {
                line.end = w.end;
                used += gap + w.width;
            }
            _ => {
                out.push(w.start..w.end);
                used = w.width;
            }
        }
        gap = w.space;
    }
    out
}

/// Breaks one hard line into as few lines as fit; balanced, they are also as even as they can be, so a title never
/// ends with one lonely word. Long paragraphs (over five lines) are only kept from ending so.
fn break_line(words: &[Word], room: f64, balance: bool) -> Vec<Range<usize>> {
    let lines = greedy(words, room);
    if !balance || lines.len() < 2 {
        return lines;
    }
    let widest_word = words.iter().map(|w| w.width).fold(0.0, f64::max);
    let mut low = widest_word;
    let mut high = room.max(widest_word);
    let lonely = lines.len() > 5;
    for _ in 0..24 {
        let mid = (low + high) / 2.0;
        let tried = greedy(words, mid);
        let good = tried.len() <= lines.len() && !(lonely && mid < room * 0.88);
        if good { high = mid } else { low = mid }
    }
    greedy(words, high)
}

/// The layout with only one of its lines, to look at that line's ink alone.
pub(super) fn only_line(layout: &TextLayout, line: usize) -> TextLayout {
    let mut one = layout.clone();
    let y = layout.lines.get(line).map_or(0.0, |l| l.baseline);
    let keep: Vec<bool> = layout.glyphs.iter().map(|g| (g.y - y).abs() < 0.5).collect();
    let mut i = 0;
    one.glyph_ranges.retain(|_| {
        i += 1;
        keep.get(i - 1).copied().unwrap_or(false)
    });
    one.glyphs.retain(|g| (g.y - y).abs() < 0.5);
    one.decorations.clear();
    one
}

/// Where the ink of a line lies against its own start and end, to line big letters up with what stands above and below.
pub(super) fn bearing(layout: &TextLayout, align: i8, size: f64) -> f64 {
    let (Some(ink), Some(lines)) = (photal_text::render::ink_bounds(layout), layout.bounds()) else { return 0.0 };
    let most = size * 0.12;
    match align {
        -1 => (ink[0] - f64::from(lines[0])).clamp(0.0, most),
        1 => -(f64::from(lines[2]) - ink[2]).clamp(0.0, most),
        _ => 0.0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(widths: &[f64]) -> Vec<Word> {
        let mut at = 0;
        widths
            .iter()
            .map(|w| {
                at += 2;
                Word { start: at - 2, end: at - 1, width: *w, space: 10.0 }
            })
            .collect()
    }

    #[test]
    fn a_title_never_ends_with_a_lonely_word() {
        let w = row(&[50.0, 50.0, 50.0, 50.0]);
        assert_eq!(greedy(&w, 175.0).iter().map(|l| l.len().div_ceil(2)).collect::<Vec<_>>(), [3, 1]);
        assert_eq!(break_line(&w, 175.0, true).iter().map(|l| l.len().div_ceil(2)).collect::<Vec<_>>(), [2, 2]);
        assert_eq!(break_line(&w, 1000.0, true).len(), 1);
        assert_eq!(break_line(&w, 10.0, true).len(), 4, "a word wider than the line still stands on one");
    }

    #[test]
    fn a_space_between_figures_and_arabic_is_held() {
        let set = |s: &str| {
            let mut c: Vec<char> = s.chars().collect();
            anchor_spaces(&mut c, None, None);
            c.into_iter().collect::<String>()
        };
        assert_eq!(set("٧٢ نبضة"), "٧٢\u{200F} نبضة");
        assert_eq!(set("قناة الشعر 12"), "قناة الشعر 12");
    }

    #[test]
    fn spaces_are_tidied_but_breaks_are_kept() {
        assert_eq!(tidy("a  b \n  c", false), "a b\nc");
        assert_eq!(tidy(" b", true), "b");
        assert_eq!(tidy(" b", false), " b");
    }
}
