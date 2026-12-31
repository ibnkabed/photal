//! The engine's messages in the UI language (IbnKabed build, gap G13): commands answer in English,
//! so what the status bar shows is translated here, where it is drawn, and scripts and the control
//! channel keep the English text.
//!
//! The Arabic table is `ibnkabed_engine_ar.tsv`: one message a line, with `{}` standing for the
//! part a message fills in (a layer's name, another message). A message with no line stays as it is.

use std::borrow::Cow;
use std::sync::LazyLock;

use super::Lang;

struct Table {
    fixed: std::collections::HashMap<&'static str, &'static str>,
    /// The English split at each `{}`, and the Arabic.
    patterns: Vec<(Vec<&'static str>, &'static str)>,
}

static ARABIC: LazyLock<Table> = LazyLock::new(|| {
    let mut t = Table { fixed: Default::default(), patterns: Vec::new() };
    let lines = include_str!("ibnkabed_engine_ar.tsv").lines().filter(|l| !l.starts_with('#'));
    for (en, ar) in lines.filter_map(|l| l.split_once('\t')) {
        if en.contains("{}") {
            t.patterns.push((en.split("{}").collect(), ar));
        } else {
            t.fixed.insert(en, ar);
        }
    }
    t
});

/// Wrapped messages are translated inside out this deep.
const MAX_DEPTH: usize = 3;

/// What each `{}` of a pattern split into `parts` stands for in `message`.
fn matches<'a>(parts: &[&str], message: &'a str) -> Option<Vec<&'a str>> {
    let (first, rest) = parts.split_first()?;
    let (last, middle) = rest.split_last()?;
    let mut left = message.strip_prefix(first)?;
    let mut found = Vec::with_capacity(rest.len());
    for part in middle {
        let (arg, after) = left.split_once(part)?;
        found.push(arg);
        left = after;
    }
    found.push(left.strip_suffix(last)?);
    Some(found)
}

fn arabic(message: &str, depth: usize) -> Option<String> {
    if let Some(ar) = ARABIC.fixed.get(message) {
        return Some((*ar).to_string());
    }
    if depth >= MAX_DEPTH {
        return None;
    }
    ARABIC.patterns.iter().find_map(|(parts, ar)| {
        let args = matches(parts, message)?;
        let mut out = String::with_capacity(ar.len() + message.len());
        let mut left = *ar;
        // Left to right over the Arabic alone, so an argument holding braces is never read again.
        while let Some((before, after)) = left.split_once('{') {
            out.push_str(before);
            let Some((n, after)) = after.split_once('}') else {
                out.push('{');
                left = after;
                continue;
            };
            let arg = n.parse::<usize>().ok().and_then(|n| args.get(n.checked_sub(1)?)).copied().unwrap_or("");
            out.push_str(&arabic(arg, depth + 1).unwrap_or_else(|| arg.to_string()));
            left = after;
        }
        out.push_str(left);
        Some(out)
    })
}

/// `message` as the current language shows it.
pub fn localize(message: &str) -> Cow<'_, str> {
    localize_in(super::current(), message)
}

fn localize_in(lang: Lang, message: &str) -> Cow<'_, str> {
    if lang.code() != "ar" {
        return Cow::Borrowed(message);
    }
    arabic(message, 0).map_or(Cow::Borrowed(message), Cow::Owned)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ar(message: &str) -> String {
        localize_in(Lang::from_code("ar").unwrap(), message).into_owned()
    }

    #[test]
    fn engine_messages_are_shown_in_arabic() {
        assert_eq!(ar("the clipboard is empty"), "الحافظة فارغة");
        assert_eq!(ar("command `edit.paste` is not available right now: the clipboard is empty"), "الأمر غير متاح الآن: الحافظة فارغة");
        assert_eq!(ar("active layer is a type layer, not a pixel layer"), "الطبقة النشطة طبقة نص وليست طبقة بكسل");
        assert_eq!(ar("layer \"{1} {2}\" is locked"), "الطبقة «{1} {2}» مقفلة", "a name with braces stays as written");
        assert_eq!(ar("something nobody translated"), "something nobody translated");
        assert_eq!(localize_in(Lang::from_code("en").unwrap(), "no selection"), "no selection");
    }

    /// Every line has one tab, no English twice, and an Arabic whose places exist.
    #[test]
    fn the_table_is_well_formed() {
        let mut seen = std::collections::HashSet::new();
        for line in include_str!("ibnkabed_engine_ar.tsv").lines().filter(|l| !l.starts_with('#')) {
            let (en, ar) = line.split_once('\t').unwrap_or_else(|| panic!("no tab: {line}"));
            assert!(seen.insert(en), "twice: {en}");
            assert!(!ar.trim().is_empty() && !ar.contains('\t'), "{line}");
            let places = en.matches("{}").count();
            for part in ar.split('{').skip(1) {
                let n: usize = part.split_once('}').and_then(|(n, _)| n.parse().ok()).unwrap_or_else(|| panic!("a place without a number: {line}"));
                assert!((1..=places).contains(&n), "{line}");
            }
        }
    }

    /// Real refusals of the engine are in the table, so a reworded message is noticed.
    #[test]
    fn everyday_refusals_of_the_engine_are_translated() {
        let mut s = photal_engine::Session::new();
        let check = |s: &mut photal_engine::Session, id: &str| {
            let message = s.execute(id, serde_json::json!({})).expect_err(id).to_string();
            assert_ne!(ar(&message), message, "{id}");
        };
        check(&mut s, "edit.copy");
        s.execute("file.new", serde_json::json!({"width": 8, "height": 8})).unwrap();
        for id in ["edit.paste", "edit.undo", "select.reselect", "layer.mergeDown"] {
            check(&mut s, id);
        }
    }
}
