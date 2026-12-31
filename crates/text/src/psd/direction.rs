//! IbnKabed build: the paragraph direction (Photoshop's Paragraph panel
//! Left-to-Right / Right-to-Left, `directionType` in scripting) in the document's `Txt2` block.
//!
//! Measured on Photoshop 28: EngineData writes nothing for it; the text object's paragraph runs
//! (`Txt2 /1 /1 [i] /0 /5 /0`, each `<< /0 << /0 << /0 (name) /5 <<props>> /6 1 >> >> /1 len >>`,
//! lengths in UTF-16 code units) carry it as property `/33`: 0 left to right, 1 right to left.
//! A file saved with Right-to-Left and one with Left-to-Right differ in that key alone (besides
//! the glyph layout Photoshop caches). Photoshop has no Auto: an Auto paragraph is written with the
//! direction of its first strong character, as Photal lays it out.

use photal_doc::TextLayer;
use photal_doc::text::{ParagraphRun, ParagraphStyle, TextAlign, TextDirection};

use super::import::utf16_to_byte_lengths;
use crate::engine_data::Value as E;

/// The `/33` direction key of a paragraph run's properties.
const KEY: &str = "33";
/// Path of the properties inside one paragraph run.
const PROPS: [&str; 3] = ["0", "0", "5"];

/// Whether `text` starts (at its first strong character) right to left.
pub(crate) fn first_strong_rtl(text: &str) -> bool {
    for c in text.chars() {
        let u = c as u32;
        let rtl = matches!(u, 0x0590..=0x08FF | 0xFB1D..=0xFDFF | 0xFE70..=0xFEFF | 0x10800..=0x10FFF | 0x1E800..=0x1EFFF);
        if rtl {
            return true;
        }
        if c.is_alphabetic() {
            return false;
        }
    }
    false
}

/// Photoshop's direction value (0 / 1) for the paragraph of `layer` starting at byte `at`.
fn value_at(layer: &TextLayer, at: usize) -> i64 {
    let mut start = 0usize;
    for run in layer.paragraph_runs() {
        let end = start + run.len;
        if at < end || run.len == 0 {
            return match run.style.direction {
                TextDirection::Rtl => 1,
                TextDirection::Ltr => 0,
                TextDirection::Auto => {
                    let para = layer.text.get(at..).unwrap_or("");
                    let para = para.split(['\n', '\r']).next().unwrap_or("");
                    i64::from(first_strong_rtl(para))
                }
            };
        }
        start = end;
    }
    0
}

/// IbnKabed build: in a right-to-left paragraph Photoshop's stored justification counts from the paragraph's start, so
/// "left" (0) is the right edge. Seen in the captures: right-to-left type stored with 0 is set from the right inside a shape
/// and back from the end of a path. Photal's alignment names the edge itself, so the two are swapped.
pub(crate) fn mirrored(align: TextAlign) -> TextAlign {
    match align {
        TextAlign::Left => TextAlign::Right,
        TextAlign::Right => TextAlign::Left,
        TextAlign::JustifyLeft => TextAlign::JustifyRight,
        TextAlign::JustifyRight => TextAlign::JustifyLeft,
        other => other,
    }
}

/// `style`, the style of the paragraph of `layer` starting at byte `at`, as Photoshop stores its alignment.
pub(crate) fn stored_style(layer: &TextLayer, at: usize, style: &ParagraphStyle) -> ParagraphStyle {
    let mut style = style.clone();
    if value_at(layer, at) == 1 {
        style.align = mirrored(style.align);
    }
    style
}

/// Whether any paragraph of `layer` is written right to left (so a Photal-native file needs
/// a `Txt2` block to carry it).
pub(crate) fn has_rtl(layer: &TextLayer) -> bool {
    let mut at = 0usize;
    for para in layer.text.split('\n') {
        if value_at(layer, at) == 1 {
            return true;
        }
        at += para.len() + 1;
    }
    false
}

/// Sets `/33` on every paragraph run of text model `model` (`Txt2 /1 /1 [i] /0`) from `layer`'s
/// paragraph directions. A run that already says the same is left alone, and so is a run without
/// the key that is left to right, so an unedited block stays byte for byte.
pub(crate) fn write(model: &mut E, layer: &TextLayer) {
    let text = model.get("0").and_then(E::as_str).unwrap_or("").to_string();
    let Some(E::Array(runs)) = model.get_mut("5").and_then(|p| p.get_mut("0")) else { return };
    let lens: Vec<f64> = runs.iter().map(|r| r.get("1").and_then(E::as_f64).unwrap_or(0.0)).collect();
    let bytes = utf16_to_byte_lengths(&text, &lens);
    let mut at = 0usize;
    for (run, len) in runs.iter_mut().zip(bytes) {
        let start = at.min(layer.text.len());
        let want = value_at(layer, start);
        at += len;
        // A run without the key reads back as Auto ([`read`]): when Auto lays the paragraph out
        // left to right too, the key is not added, so a block an unedited save rewrote stays
        // byte for byte (#2374).
        let para = layer.text.get(start..).unwrap_or("").split(['\n', '\r']).next().unwrap_or("");
        match run.path(&PROPS).and_then(|p| p.get(KEY)).and_then(E::as_i64) {
            Some(v) if v == want => continue,
            None if want == 0 && !first_strong_rtl(para) => continue,
            _ => {}
        }
        if !matches!(run, E::Dict(_)) {
            continue;
        }
        let mut node = run;
        for k in PROPS {
            if !matches!(node.get(k), Some(E::Dict(_))) {
                node.set(k, E::dict());
            }
            let Some(next) = node.get_mut(k) else { return };
            node = next;
        }
        node.set(KEY, E::Int(want));
    }
}

/// Reads the paragraph directions of text model `model` into `layer`: a paragraph Photoshop
/// marks right to left becomes Right-to-Left, one it marks left to right Left-to-Right; runs
/// without the key leave the layer's direction as it is.
pub(crate) fn read(model: &E, layer: &mut TextLayer) {
    let text = model.get("0").and_then(E::as_str).unwrap_or("");
    let Some(runs) = model.path(&["5", "0"]).and_then(E::as_array) else { return };
    let lens: Vec<f64> = runs.iter().map(|r| r.get("1").and_then(E::as_f64).unwrap_or(0.0)).collect();
    let bytes = utf16_to_byte_lengths(text, &lens);
    // (byte start, direction) of every run that says one.
    let mut marks: Vec<(usize, TextDirection)> = Vec::new();
    let mut at = 0usize;
    for (run, len) in runs.iter().zip(bytes) {
        match run.path(&PROPS).and_then(|p| p.get(KEY)).and_then(E::as_i64) {
            Some(1) => marks.push((at, TextDirection::Rtl)),
            Some(0) => marks.push((at, TextDirection::Ltr)),
            _ => {}
        }
        at += len;
    }
    if marks.is_empty() {
        return;
    }
    // One run per paragraph (a run may span several), each with its own direction, then
    // neighbours that came out equal joined again.
    let runs = layer.paragraph_runs();
    let style_at = |at: usize| {
        let mut start = 0usize;
        for r in &runs {
            if at < start + r.len {
                return r.style.clone();
            }
            start += r.len;
        }
        runs.last().map(|r| r.style.clone()).unwrap_or_default()
    };
    let mut out: Vec<ParagraphRun> = Vec::new();
    let mut start = 0usize;
    for para in layer.text.split_inclusive('\n') {
        let mut style = style_at(start);
        if let Some((_, d)) = marks.iter().rev().find(|(m, _)| *m <= start) {
            style.direction = *d;
            if *d == TextDirection::Rtl {
                style.align = mirrored(style.align);
            }
        }
        match out.last_mut() {
            Some(last) if last.style == style => last.len += para.len(),
            _ => out.push(ParagraphRun { len: para.len(), style }),
        }
        start += para.len();
    }
    // A trailing empty paragraph keeps its own run (see `TextLayer::paragraph_runs`).
    if let Some(last) = runs.last().filter(|r| r.len == 0) {
        out.push(last.clone());
    }
    if !out.is_empty() {
        layer.paragraphs = out;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine_data as ed;
    use photal_doc::text::ParagraphStyle;

    fn model(text: &str, dirs: &[(usize, Option<i64>)]) -> E {
        let runs = dirs
            .iter()
            .map(|&(len, d)| {
                let props = match d {
                    Some(v) => E::Dict(vec![("33".into(), E::Int(v))]),
                    None => E::dict(),
                };
                let inner = E::Dict(vec![("0".into(), E::Dict(vec![("5".into(), props)]))]);
                E::Dict(vec![("0".into(), inner), ("1".into(), E::Int(len as i64))])
            })
            .collect();
        E::Dict(vec![("0".into(), E::String(text.into())), ("5".into(), E::Dict(vec![("0".into(), E::Array(runs))]))])
    }

    fn layer(text: &str) -> TextLayer {
        TextLayer { text: text.into(), ..Default::default() }
    }

    #[test]
    fn photoshop_right_to_left_reads_as_rtl() {
        let mut l = layer("مرحبا abc");
        read(&model("مرحبا abc\r", &[(10, Some(1))]), &mut l);
        assert_eq!(l.paragraph_runs()[0].style.direction, TextDirection::Rtl);
        let mut l = layer("مرحبا abc");
        read(&model("مرحبا abc\r", &[(10, Some(0))]), &mut l);
        assert_eq!(l.paragraph_runs()[0].style.direction, TextDirection::Ltr);
        let mut l = layer("مرحبا abc");
        read(&model("مرحبا abc\r", &[(10, None)]), &mut l);
        assert_eq!(l.paragraph_runs()[0].style.direction, TextDirection::Auto);
    }

    #[test]
    fn each_paragraph_keeps_its_direction() {
        let mut l = layer("abc\nمرحبا");
        read(&model("abc\rمرحبا\r", &[(4, Some(0)), (6, Some(1))]), &mut l);
        let dirs: Vec<_> = l.paragraph_runs().iter().map(|p| p.style.direction).collect();
        assert_eq!(dirs, vec![TextDirection::Ltr, TextDirection::Rtl]);
        let mut m = model("abc\rمرحبا\r", &[(4, None), (6, None)]);
        write(&mut m, &l);
        let mut back = layer("abc\nمرحبا");
        read(&m, &mut back);
        // The Latin paragraph needs no key: it reads back as Auto, laid out left to right.
        assert_eq!(back.paragraph_runs().iter().map(|p| p.style.direction).collect::<Vec<_>>(), vec![TextDirection::Auto, TextDirection::Rtl]);
    }

    #[test]
    fn auto_is_written_from_the_first_strong_character() {
        let mut m = model("123 مرحبا\r", &[(10, None)]);
        write(&mut m, &layer("123 مرحبا"));
        assert_eq!(m.path(&["5", "0"]).and_then(E::as_array).and_then(|a| a[0].path(&PROPS)).and_then(|p| p.get(KEY)).and_then(E::as_i64), Some(1));
        let key = |m: &E| m.path(&["5", "0"]).and_then(E::as_array).and_then(|a| a[0].path(&PROPS)).and_then(|p| p.get(KEY)).and_then(E::as_i64);
        let mut m = model("abc\r", &[(4, None)]);
        write(&mut m, &layer("abc"));
        assert_eq!(key(&m), None, "left to right needs no key where Auto agrees");
        assert!(has_rtl(&layer("x\nمرحبا")) && !has_rtl(&layer("abc")));
        // Arabic set Left-to-Right must say so, or it would read back as Auto (right to left).
        let mut ltr = layer("مرحبا");
        ltr.paragraphs = vec![ParagraphRun { len: ltr.text.len(), style: ParagraphStyle { direction: TextDirection::Ltr, ..Default::default() } }];
        assert!(!has_rtl(&ltr));
        let mut m = model("مرحبا\r", &[(6, None)]);
        write(&mut m, &ltr);
        assert_eq!(key(&m), Some(0));
    }

    #[test]
    fn a_matching_run_is_left_untouched() {
        let mut m = model("abc\r", &[(4, Some(0))]);
        let before = ed::write(&m);
        write(&mut m, &layer("abc"));
        assert_eq!(ed::write(&m), before);
    }
}
