//! IbnKabed build: `montage`'s reading of its JSON spec. Every problem is kept with its JSON path and
//! what is allowed there, and all of them are told at once, because the reader fixes its spec from the message.

use std::cell::RefCell;
use std::ops::RangeInclusive;
use std::path::{Path, PathBuf};

use serde_json::Value;

/// The problems found so far.
#[derive(Default)]
pub(super) struct Errs(RefCell<Vec<String>>);

impl Errs {
    pub(super) fn push(&self, s: String) {
        self.0.borrow_mut().push(s);
    }

    pub(super) fn take(&self) -> Vec<String> {
        self.0.take()
    }
}

/// One value of the spec and where it stands.
#[derive(Clone)]
pub(super) struct Node<'a> {
    pub(super) v: &'a Value,
    pub(super) path: String,
    pub(super) errs: &'a Errs,
}

/// Names a model reaches for, and the ones used here.
const SYNONYMS: &[(&str, &str)] = &[
    ("volume", "gain_db"),
    ("gain", "gain_db"),
    ("db", "gain_db"),
    ("duration", "seconds"),
    ("length", "seconds"),
    ("image", "still"),
    ("photo", "still"),
    ("clip", "video"),
    ("src", "file"),
    ("path", "file"),
    ("source", "file"),
    ("position", "at"),
    ("anchor", "at"),
    ("animation", "enter"),
    ("animate_in", "enter"),
    ("animate_out", "exit"),
    ("font_size", "size"),
    ("fontsize", "size"),
    ("background", "box"),
    ("outline", "stroke"),
    ("trim_start", "in"),
    ("from", "in"),
    ("to", "out"),
    ("move", "camera"),
    ("resolution", "size"),
    ("time", "start"),
    ("srt", "file"),
    ("srt", "write_srt"),
    ("dissolve", "crossfade"),
    ("fade", "crossfade"),
    ("push", "slide"),
    ("zoom-in", "push"),
    ("zoom-out", "pull"),
    ("pan-left", "left"),
    ("pan-right", "right"),
    ("typewriter", "type"),
    ("lower_third", "lower-third"),
];

/// Edits between two words (Levenshtein).
fn distance(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.chars().enumerate() {
        let mut left = i + 1;
        let mut diag = row[0];
        row[0] = left;
        for (j, cb) in b.iter().enumerate() {
            let v = (diag + usize::from(ca != *cb)).min(left + 1).min(row[j + 1] + 1);
            diag = row[j + 1];
            row[j + 1] = v;
            left = v;
        }
    }
    row[b.len()]
}

/// The allowed word `s` most likely meant.
pub(super) fn meant<'b>(s: &str, allowed: impl Iterator<Item = &'b str> + Clone) -> Option<&'b str> {
    let low = s.to_lowercase();
    let known = SYNONYMS.iter().filter(|(from, _)| *from == low).find_map(|(_, to)| allowed.clone().find(|a| a == to));
    known.or_else(|| {
        allowed.map(|a| (distance(&low, &a.to_lowercase()), a)).filter(|(d, a)| *d <= 1 + a.chars().count() / 4).min_by_key(|(d, _)| *d).map(|(_, a)| a)
    })
}

fn hint<'b>(s: &str, allowed: impl Iterator<Item = &'b str> + Clone) -> String {
    meant(s, allowed).map(|m| format!(" (did you mean \"{m}\"?)")).unwrap_or_default()
}

const COLORS: &[(&str, [u8; 3])] = &[
    ("black", [0, 0, 0]),
    ("white", [255, 255, 255]),
    ("red", [229, 57, 53]),
    ("orange", [251, 140, 0]),
    ("yellow", [255, 214, 0]),
    ("green", [67, 160, 71]),
    ("teal", [0, 150, 136]),
    ("blue", [30, 136, 229]),
    ("purple", [142, 36, 170]),
    ("pink", [236, 64, 122]),
    ("gray", [128, 128, 128]),
];

/// `#rgb`, `#rrggbb`, `#rrggbbaa` or a name.
pub(super) fn color(s: &str) -> Option<[u8; 4]> {
    if let Some((_, c)) = COLORS.iter().find(|(n, _)| n.eq_ignore_ascii_case(s)) {
        return Some([c[0], c[1], c[2], 255]);
    }
    let hex = s.strip_prefix('#')?;
    if !hex.is_ascii() {
        return None;
    }
    let long: String = if hex.len() == 3 { hex.chars().flat_map(|c| [c, c]).collect() } else { hex.to_string() };
    let byte = |i: usize| long.get(i..i + 2).and_then(|p| u8::from_str_radix(p, 16).ok());
    match long.len() {
        6 => Some([byte(0)?, byte(2)?, byte(4)?, 255]),
        8 => Some([byte(0)?, byte(2)?, byte(4)?, byte(6)?]),
        _ => None,
    }
}

impl<'a> Node<'a> {
    pub(super) fn bad(&self, msg: impl std::fmt::Display) {
        self.errs.push(format!("{}: {msg}", if self.path.is_empty() { "spec" } else { &self.path }));
    }

    /// Whether this is an object; every key outside `allowed` is an error ("note" is always free for a comment).
    pub(super) fn keys(&self, allowed: &[&str]) -> bool {
        let Some(o) = self.v.as_object() else {
            self.bad(format!("must be an object with the keys {}, not {}", allowed.join(", "), short(self.v)));
            return false;
        };
        for k in o.keys().filter(|k| *k != "note" && !allowed.contains(&k.as_str())) {
            self.errs.push(format!("{}: unknown key{}; allowed: {}", self.under(k), hint(k, allowed.iter().copied()), allowed.join(", ")));
        }
        true
    }

    /// The value of a key; `null` is the same as leaving it out.
    pub(super) fn get(&self, key: &str) -> Option<Node<'a>> {
        let v = self.v.get(key).filter(|v| !v.is_null())?;
        Some(Node { v, path: self.under(key), errs: self.errs })
    }

    fn under(&self, key: &str) -> String {
        if self.path.is_empty() { key.to_string() } else { format!("{}.{key}", self.path) }
    }

    pub(super) fn has(&self, key: &str) -> bool {
        self.get(key).is_some()
    }

    pub(super) fn is(&self, b: bool) -> bool {
        self.v.as_bool() == Some(b)
    }

    /// The items of an array; one value alone counts as a list of one.
    pub(super) fn items(&self) -> Vec<Node<'a>> {
        match self.v.as_array() {
            Some(a) => a.iter().enumerate().map(|(i, v)| Node { v, path: format!("{}[{i}]", self.path), errs: self.errs }).collect(),
            None => vec![self.clone()],
        }
    }

    pub(super) fn list(&self, key: &str) -> Vec<Node<'a>> {
        self.get(key).map(|n| n.items()).unwrap_or_default()
    }

    pub(super) fn as_num(&self, range: RangeInclusive<f64>) -> Option<f64> {
        let n = self.v.as_f64().filter(|n| range.contains(n));
        if n.is_none() {
            let (a, b) = (range.start(), range.end());
            let what = if b.is_finite() { format!("a number from {a} to {b}") } else { format!("a number, {a} or more") };
            self.bad(format!("must be {what}, not {}", short(self.v)));
        }
        n
    }

    pub(super) fn num(&self, key: &str, range: RangeInclusive<f64>) -> Option<f64> {
        self.get(key)?.as_num(range)
    }

    pub(super) fn as_text(&self) -> Option<&'a str> {
        let s = self.v.as_str().filter(|s| !s.trim().is_empty());
        if s.is_none() {
            self.bad(format!("must be a text that is not empty, not {}", short(self.v)));
        }
        s
    }

    pub(super) fn text(&self, key: &str) -> Option<&'a str> {
        self.get(key)?.as_text()
    }

    pub(super) fn flag(&self, key: &str) -> Option<bool> {
        let n = self.get(key)?;
        let b = n.v.as_bool();
        if b.is_none() {
            n.bad(format!("must be true or false, not {}", short(n.v)));
        }
        b
    }

    pub(super) fn as_choice<T: Copy>(&self, from: &[(&str, T)]) -> Option<T> {
        let found = self.v.as_str().and_then(|s| from.iter().find(|(n, _)| *n == s));
        if found.is_none() {
            let names: Vec<&str> = from.iter().map(|(n, _)| *n).collect();
            let near = self.v.as_str().map(|s| hint(s, names.iter().copied())).unwrap_or_default();
            self.bad(format!("must be one of {}, not {}{near}", names.join(", "), short(self.v)));
        }
        found.map(|(_, t)| *t)
    }

    pub(super) fn choice<T: Copy>(&self, key: &str, from: &[(&str, T)]) -> Option<T> {
        self.get(key)?.as_choice(from)
    }

    pub(super) fn as_color(&self) -> Option<[u8; 4]> {
        let c = self.v.as_str().and_then(color);
        if c.is_none() {
            let names: Vec<&str> = COLORS.iter().map(|(n, _)| *n).collect();
            self.bad(format!("must be a colour \"#rrggbb\", \"#rrggbbaa\" or one of {}, not {}", names.join(", "), short(self.v)));
        }
        c
    }

    pub(super) fn color(&self, key: &str) -> Option<[u8; 4]> {
        self.get(key)?.as_color()
    }

    /// `n` numbers, each in `range`.
    pub(super) fn nums<const N: usize>(&self, key: &str, range: RangeInclusive<f64>, names: &str) -> Option<[f64; N]> {
        let n = self.get(key)?;
        let v: Vec<f64> = n.v.as_array().map(|a| a.iter().filter_map(Value::as_f64).filter(|x| range.contains(x)).collect()).unwrap_or_default();
        let out = <[f64; N]>::try_from(v.as_slice()).ok().filter(|_| n.v.as_array().is_some_and(|a| a.len() == N));
        if out.is_none() {
            n.bad(format!("must be {names}, each from {} to {}, not {}", range.start(), range.end(), short(n.v)));
        }
        out
    }

    /// A file that exists, by the spec's folder.
    pub(super) fn as_file(&self, dir: &Path) -> Option<PathBuf> {
        let s = self.as_text()?;
        let p = dir.join(s);
        if p.is_file() {
            return Some(p);
        }
        self.bad(format!("no such file: {}", p.display()));
        None
    }

    pub(super) fn file(&self, key: &str, dir: &Path) -> Option<PathBuf> {
        let Some(n) = self.get(key) else {
            self.bad(format!("\"{key}\" is missing"));
            return None;
        };
        n.as_file(dir)
    }
}

/// A value as the message shows it.
pub(super) fn short(v: &Value) -> String {
    let s = v.to_string();
    if s.chars().count() > 60 { s.chars().take(57).chain("...".chars()).collect() } else { s }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_wrong_key_names_its_path_the_allowed_ones_and_the_likely_one() {
        let v = json!({"scenes": [{"video": "a.mp4", "volume": -3, "note": "free"}]});
        let errs = Errs::default();
        let root = Node { v: &v, path: String::new(), errs: &errs };
        let s = root.list("scenes").remove(0);
        assert!(s.keys(&["video", "gain_db"]));
        assert_eq!(errs.take(), ["scenes[0].volume: unknown key (did you mean \"gain_db\"?); allowed: video, gain_db"]);
        assert_eq!(meant("transtion", ["transition", "overlays"].into_iter()), Some("transition"));
        assert_eq!(meant("zzz", ["transition", "overlays"].into_iter()), None);
    }

    #[test]
    fn wrong_values_say_what_is_allowed() {
        let v = json!({"fps": "x", "fit": "covr", "color": "#12", "focus": [0.5], "loop": 1, "gain": 200});
        let errs = Errs::default();
        let n = Node { v: &v, path: "s".into(), errs: &errs };
        assert_eq!(n.num("fps", 1.0..=120.0), None);
        assert_eq!(n.choice("fit", &[("cover", 1), ("blur", 2)]), None);
        assert_eq!(n.color("color"), None);
        assert_eq!(n.nums::<2>("focus", 0.0..=1.0, "[x, y]"), None);
        assert_eq!(n.flag("loop"), None);
        assert_eq!(n.num("gain", 0.0..=f64::INFINITY), Some(200.0));
        let e = errs.take();
        assert_eq!(e.len(), 5);
        assert_eq!(e[0], "s.fps: must be a number from 1 to 120, not \"x\"");
        assert_eq!(e[1], "s.fit: must be one of cover, blur, not \"covr\" (did you mean \"cover\"?)");
        assert!(e[2].starts_with("s.color: must be a colour"));
    }

    #[test]
    fn colours_are_read_in_every_form() {
        assert_eq!(color("#fff"), Some([255, 255, 255, 255]));
        assert_eq!(color("#10203040"), Some([16, 32, 48, 64]));
        assert_eq!(color("Black"), Some([0, 0, 0, 255]));
        assert_eq!(color("#12345"), None);
        assert_eq!(color("#ééé"), None);
    }
}
