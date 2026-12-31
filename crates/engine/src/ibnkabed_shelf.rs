//! IbnKabed build: what comes ready for a design, on this machine and without a network: the Phosphor
//! and Tabler icons (MIT, `library/icons/`), the seamless textures made here
//! (`assets/textures/`) and the design templates (`docs/design-templates/`, inside the program). `photal-cli design`, the
//! Libraries panel and File › New From Template all read them here.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::OnceLock;

use serde::Deserialize;

/// The largest SVG an icon may be.
const MAX_SVG: usize = 1 << 20;

/// `path` in the folder that holds the program, in the `Resources` of its Mac bundle, or in a folder above it.
fn beside(path: &str) -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    exe.ancestors().skip(1).flat_map(|d| [d.join(path), d.join("Resources").join(path)]).find(|p| p.exists())
}

// ---------------------------------------------------------------- icons

#[derive(Debug, Deserialize)]
pub struct About {
    pub weights: Vec<String>,
    #[serde(default)]
    pub tags: Vec<String>,
}

#[derive(Debug, Deserialize)]
pub struct Set {
    pub icons: BTreeMap<String, About>,
}

/// One drawing: `phosphor:envelope-duotone`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Icon {
    pub set: String,
    pub name: String,
    pub weight: String,
}

impl Icon {
    /// The name a design writes: the plain weight goes unsaid.
    pub fn src(&self) -> String {
        if self.weight == plain(&self.set) { format!("{}:{}", self.set, self.name) } else { format!("{}:{}-{}", self.set, self.name, self.weight) }
    }
}

/// The weight meant when none is said.
fn plain(set: &str) -> &'static str {
    if set == "phosphor" { "regular" } else { "outline" }
}

/// Every set by its name; empty when `library/` is not on this machine.
pub fn sets() -> &'static BTreeMap<String, Set> {
    static SETS: OnceLock<BTreeMap<String, Set>> = OnceLock::new();
    SETS.get_or_init(|| {
        beside("library/icons/index.json").and_then(|p| std::fs::read(p).ok()).and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
    })
}

/// The Arabic words that find an icon, each with the English ones it stands for.
fn arabic() -> &'static BTreeMap<String, Vec<&'static str>> {
    static WORDS: OnceLock<BTreeMap<String, Vec<&'static str>>> = OnceLock::new();
    WORDS.get_or_init(|| {
        include_str!("ibnkabed_icon_words_ar.tsv")
            .lines()
            .filter_map(|l| l.split_once('\t'))
            .flat_map(|(ar, en)| {
                let english: Vec<&str> = en.split(',').map(str::trim).filter(|w| !w.is_empty()).collect();
                ar.split(',').map(|w| (bare(w), english.clone())).collect::<Vec<_>>()
            })
            .collect()
    })
}

/// An Arabic word as people type it: no marks, one form of alef, ya and ta marbuta, no article.
fn bare(word: &str) -> String {
    let w: String = word
        .trim()
        .chars()
        .filter(|c| !matches!(c, '\u{64b}'..='\u{652}' | '\u{640}'))
        .map(|c| match c {
            'أ' | 'إ' | 'آ' => 'ا',
            'ى' => 'ي',
            'ة' => 'ه',
            c => c,
        })
        .collect();
    w.strip_prefix("ال").filter(|r| r.chars().count() > 2).map_or(w.clone(), str::to_string)
}

/// The English words to look for: the query's own, or what its Arabic words stand for.
fn words(query: &str) -> Vec<Vec<String>> {
    let whole = bare(query);
    if let Some(en) = arabic().get(&whole) {
        return vec![en.iter().map(|w| (*w).to_string()).collect()];
    }
    query
        .split(|c: char| c.is_whitespace() || matches!(c, '-' | '_' | ','))
        .filter(|w| !w.is_empty())
        .map(|w| arabic().get(&bare(w)).map_or_else(|| vec![w.to_lowercase()], |en| en.iter().map(|w| (*w).to_string()).collect()))
        .collect()
}

/// How well an icon answers one word; the first of the word's meanings counts a little more.
fn answers(name: &str, about: &About, meanings: &[String]) -> u32 {
    let one = |w: &str| -> u32 {
        if name == w {
            100
        } else if name.split('-').next() == Some(w) {
            70
        } else if name.split('-').any(|p| p == w) {
            60
        } else if about.tags.iter().any(|t| t == w) {
            45
        } else if w.len() > 2 && name.contains(w) {
            30
        } else if w.len() > 2 && about.tags.iter().any(|t| t.contains(w)) {
            15
        } else {
            0
        }
    };
    meanings.iter().enumerate().map(|(i, w)| one(w).saturating_sub(i.min(5) as u32)).max().unwrap_or(0)
}

/// The icons that answer `query` (all of them for an empty one), the best first, in one `weight` when it is given.
pub fn search(query: &str, set: Option<&str>, weight: Option<&str>) -> Vec<Icon> {
    let asked = words(query);
    let mut found: Vec<(u32, Icon)> = Vec::new();
    for (sn, s) in sets().iter().filter(|(n, _)| set.is_none_or(|w| w == n.as_str())) {
        for (name, about) in &s.icons {
            let each: Vec<u32> = asked.iter().map(|m| answers(name, about, m)).collect();
            if each.contains(&0) {
                continue;
            }
            let own = weight.unwrap_or(plain(sn));
            // Without a weight asked, an icon that only comes in another is still shown.
            let Some(w) = about.weights.iter().find(|w| *w == own).or_else(|| about.weights.first().filter(|_| weight.is_none())) else { continue };
            found.push((each.iter().sum(), Icon { set: sn.clone(), name: name.clone(), weight: w.clone() }));
        }
    }
    found.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.name.len().cmp(&b.1.name.len()).then(a.1.name.cmp(&b.1.name))));
    found.into_iter().map(|(_, i)| i).collect()
}

/// Whether `src` names an icon of a set, not a file.
pub fn is_icon(src: &str) -> bool {
    src.split_once(':').is_some_and(|(set, _)| matches!(set, "phosphor" | "tabler"))
}

/// The icon `set:name` or `set:name-weight` means; an unknown one is an error that suggests the nearest.
pub fn icon(src: &str) -> Result<Icon, String> {
    let (set, name) = src.split_once(':').ok_or("an icon is written like phosphor:envelope")?;
    let Some(known) = sets().get(set) else {
        return Err(if sets().is_empty() {
            "the icons are not on this machine (install Photal again)".into()
        } else {
            format!("no set \"{set}\": the sets are {}", sets().keys().cloned().collect::<Vec<_>>().join(", "))
        });
    };
    let made = |name: &str, weight: &str| Icon { set: set.into(), name: name.into(), weight: weight.into() };
    if let Some(a) = known.icons.get(name) {
        let own = plain(set);
        let w = if a.weights.iter().any(|w| w == own) { own } else { a.weights.first().map_or(own, String::as_str) };
        return Ok(made(name, w));
    }
    if let Some((stem, weight)) = name.rsplit_once('-')
        && let Some(a) = known.icons.get(stem)
    {
        let all = ["thin", "light", "regular", "bold", "fill", "duotone", "outline", "filled"];
        if a.weights.iter().any(|w| w == weight) {
            return Ok(made(stem, weight));
        }
        if all.contains(&weight) {
            return Err(format!("\"{stem}\" comes in {}, not {weight}", a.weights.join(", ")));
        }
    }
    let near = search(name, Some(set), None);
    // A word of the Arabic list is a name of its own.
    if !name.is_ascii()
        && let Some(first) = near.first()
    {
        return Ok(first.clone());
    }
    let near: Vec<String> = if near.is_empty() {
        closest(name, known).into_iter().map(|n| made(n, plain(set)).src()).collect()
    } else {
        near.iter().take(4).map(Icon::src).collect()
    };
    let hint = if near.is_empty() { String::new() } else { format!("; the nearest: {}", near.join(", ")) };
    Err(format!("no icon \"{name}\" in {set}{hint} (search with `design --find-icon`)"))
}

/// The names a slip of the hand away.
fn closest<'a>(name: &str, set: &'a Set) -> Vec<&'a str> {
    let pairs = |s: &str| s.as_bytes().windows(2).map(<[u8]>::to_vec).collect::<Vec<_>>();
    let own = pairs(name);
    let mut all: Vec<(usize, &str)> = set
        .icons
        .keys()
        .map(|k| {
            let p = pairs(k);
            (own.iter().filter(|x| p.contains(x)).count() * 200 / (own.len() + p.len()).max(1), k.as_str())
        })
        .filter(|(s, _)| *s >= 50)
        .collect();
    all.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(b.1)));
    all.into_iter().take(4).map(|(_, k)| k).collect()
}

/// The drawing itself.
pub fn svg(icon: &Icon) -> Result<Vec<u8>, String> {
    static ZIPS: OnceLock<BTreeMap<String, Vec<u8>>> = OnceLock::new();
    let zips = ZIPS.get_or_init(|| sets().keys().filter_map(|s| Some((s.clone(), std::fs::read(beside(&format!("library/icons/{s}.zip"))?).ok()?))).collect());
    let bytes = zips.get(&icon.set).ok_or_else(|| format!("library/icons/{}.zip is missing (install Photal again)", icon.set))?;
    let zip = photal_format::zip::ZipReader::new(bytes).map_err(|e| e.to_string())?;
    zip.read_by_name(&format!("{}/{}.svg", icon.weight, icon.name), MAX_SVG).map_err(|e| e.to_string())
}

// ---------------------------------------------------------------- textures

/// The seamless textures by name, in order.
pub fn textures() -> Vec<(String, PathBuf)> {
    let mut found: Vec<(String, PathBuf)> = beside("assets/textures")
        .and_then(|d| std::fs::read_dir(d).ok())
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| ["jpg", "png"].iter().any(|k| e.eq_ignore_ascii_case(k))))
        .filter_map(|p| Some((p.file_stem()?.to_str()?.to_string(), p)))
        .collect();
    found.sort();
    found
}

// ---------------------------------------------------------------- templates

macro_rules! templates {
    ($($name:literal),* $(,)?) => {
        /// Every template: its name and its file.
        pub const TEMPLATES: &[(&str, &str)] = &[$(($name, include_str!(concat!("../../../docs/design-templates/", $name, ".json")))),*];
    };
}

templates![
    "event-poster",
    "announcement",
    "social-post",
    "story",
    "quote",
    "book-cover",
    "thumbnail",
    "business-card",
    "certificate",
    "invitation",
    "greeting",
    "price-list",
    "product-card",
    "store-shot",
    "slide-title",
    "slide-content",
    "slide-numbers",
    "slide-chart",
    "report-cover",
    "cv",
    "timetable",
    "worksheet",
    "sale",
    "before-after",
];

/// A template as its file holds it.
#[derive(Debug, Deserialize)]
pub struct Template {
    /// What it is, by language.
    pub about: BTreeMap<String, String>,
    pub slots: serde_json::Map<String, serde_json::Value>,
    pub spec: serde_json::Value,
}

pub fn template(name: &str) -> Option<Result<Template, String>> {
    TEMPLATES.iter().find(|(n, _)| *n == name).map(|(_, text)| serde_json::from_str(text).map_err(|e| format!("template {name}: {e}")))
}

/// The small picture of a template in a language, for a list of them.
pub fn template_picture(name: &str, lang: &str) -> Option<PathBuf> {
    beside(&format!("assets/templates/{name}-{lang}.jpg"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arabic_words_are_read_as_they_are_typed() {
        assert_eq!(bare("الإعدادات"), "اعدادات");
        assert_eq!(bare("مدرسة"), bare("المدرسه"));
        assert!(words("بريد")[0].iter().any(|w| w == "envelope" || w == "mail"), "{:?}", words("بريد"));
        assert_eq!(words("arrow left").len(), 2);
    }

    #[test]
    fn the_word_answers_before_its_tag() {
        let a = |tags: &[&str]| About { weights: vec!["regular".into()], tags: tags.iter().map(|t| (*t).to_string()).collect() };
        let w = |s: &str| vec![s.to_string()];
        assert!(answers("mail", &a(&[]), &w("mail")) > answers("mail-open", &a(&[]), &w("mail")));
        assert!(answers("mail-open", &a(&[]), &w("mail")) > answers("envelope", &a(&["mail"]), &w("mail")));
        assert_eq!(answers("envelope", &a(&[]), &w("car")), 0);
    }

    /// Reads the icons when they are on this machine; elsewhere there is nothing to look at.
    #[test]
    fn every_set_and_weight_is_drawn_and_a_slip_is_answered() {
        if sets().is_empty() {
            return;
        }
        assert_eq!(icon("phosphor:envelope-duotone").unwrap().weight, "duotone");
        assert_eq!(icon("tabler:mail").unwrap().weight, "outline");
        assert!(icon("phosphor:بريد").unwrap().name.contains("envelope"));
        assert!(icon("phosphor:envelop").unwrap_err().contains("envelope"));
        assert!(icon("phosphor:envelope-filled").unwrap_err().contains("duotone"));
        for (name, s) in sets() {
            let mut seen = std::collections::BTreeSet::new();
            for (i, a) in &s.icons {
                for w in &a.weights {
                    if seen.insert(w.clone()) {
                        let svg = svg(&Icon { set: name.clone(), name: i.clone(), weight: w.clone() }).unwrap();
                        assert!(String::from_utf8_lossy(&svg).contains("<svg"), "{name} {w}");
                    }
                }
            }
        }
    }

    #[test]
    fn every_template_is_whole() {
        for (name, _) in TEMPLATES {
            let t = template(name).unwrap().unwrap();
            assert!(["en", "ar"].iter().all(|l| t.about.get(*l).is_some_and(|a| !a.is_empty())), "{name}");
            assert!(t.spec["size"].is_string() || t.spec["size"].is_array(), "{name}");
        }
    }
}
