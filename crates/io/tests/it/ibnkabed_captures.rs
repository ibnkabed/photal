//! IbnKabed build: Photoshop 28's own renders against ours. The files (44 MB) are not in the repository: set
//! PHOTAL_PHOTOSHOP_FILES to their folder and run the ignored tests.
//!
//! Every file holds a layer stack and Photoshop's merged image of it. The limits are the errors
//! measured when each rule was fitted, rounded up; a file above its limit is a regression.

use std::path::PathBuf;

fn captures(sub: &str) -> Vec<PathBuf> {
    let root = PathBuf::from(std::env::var("PHOTAL_PHOTOSHOP_FILES").expect("set PHOTAL_PHOTOSHOP_FILES")).join("captures").join(sub);
    let mut files: Vec<PathBuf> = std::fs::read_dir(root).unwrap().flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "psd")).collect();
    files.sort();
    assert!(!files.is_empty(), "{sub}: no captures");
    files
}

/// Largest and mean difference from Photoshop's merged image, in 8-bit levels.
fn difference(path: &std::path::Path) -> (f32, f32) {
    let bytes = std::fs::read(path).unwrap();
    let file = photal_psd::PsdFile::from_bytes(&bytes).unwrap();
    let doc = photal_io::import(&path.display().to_string(), &bytes).unwrap().document;
    let theirs = photal_io::merged_composite(&file).unwrap();
    let ours = photal_compose::flatten(&doc).into_px();
    assert_eq!(ours.len(), theirs.len());
    let (mut max, mut sum) = (0.0f32, 0.0f64);
    for (a, b) in ours.iter().zip(&theirs) {
        for c in 0..3 {
            let d = (a[c] * a[3] - b[c] * b[3]).abs() * 255.0;
            max = max.max(d);
            sum += f64::from(d);
        }
    }
    (max, (sum / (3 * ours.len()) as f64) as f32)
}

/// Checks a folder: `limits` gives the (max, mean) of the first name prefix that matches.
fn check(sub: &str, limits: &[(&str, f32, f32)]) {
    let mut bad = Vec::new();
    for p in captures(sub) {
        let name = p.file_stem().unwrap_or_default().to_string_lossy().into_owned();
        let Some((_, max, mean)) = limits.iter().find(|(prefix, ..)| name.starts_with(prefix)) else {
            panic!("{sub}/{name}: no limit");
        };
        let (m, a) = difference(&p);
        println!("{sub}/{name}: max {m:.2} mean {a:.3}");
        if m > *max || a > *mean {
            bad.push(format!("{name}: max {m:.2} (limit {max}), mean {a:.3} (limit {mean})"));
        }
    }
    assert!(bad.is_empty(), "{sub}: {bad:#?}");
}

/// `check` prints every file's measured error (`--nocapture`), which is where the limits come from.
/// Photo Filter's largest errors are at colours on the edge of the profile's gamut.
#[test]
#[ignore = "requires files saved by Photoshop"]
fn ibnkabed_captured_cmyk_adjustments_match_photoshop() {
    let limits =
        [("photo-filter", 22.0, 1.0), ("channel-mixer-const", 10.5, 0.4), ("selective-color", 9.0, 0.25), ("hue-saturation", 7.5, 0.6), ("", 4.5, 0.6)];
    check("adjustments/cmyk8", &limits);
    check("adjustments/cmyk16", &limits);
}

/// At 8 bits Photoshop turns hues in whole a and b steps, which near neutral moves a colour far.
#[test]
#[ignore = "requires files saved by Photoshop"]
fn ibnkabed_captured_lab_adjustments_match_photoshop() {
    check(
        "adjustments/lab8",
        &[("hue-only", 34.0, 0.5), ("hue-saturation", 20.0, 0.9), ("saturation-only", 47.0, 0.7), ("photo-filter", 14.0, 0.1), ("", 8.5, 1.3)],
    );
    check("adjustments/lab16", &[("", 2.0, 0.7)]);
}

#[test]
#[ignore = "requires files saved by Photoshop"]
fn ibnkabed_captured_32_bit_adjustments_match_photoshop() {
    check("adjustments/rgb32", &[("selective-color", 3.0, 0.25), ("", 0.1, 0.02)]);
}

/// Chisel Soft's largest errors are pixels covered almost exactly half.
#[test]
#[ignore = "requires files saved by Photoshop"]
fn ibnkabed_captured_effects_match_photoshop() {
    check(
        "effects",
        &[
            ("bevel-pillow-chisel-hard", 16.0, 0.3),
            ("bevel-emboss-chisel-hard", 2.0, 0.2),
            ("bevel-inner-chisel-hard", 2.0, 0.2),
            ("bevel-outer-chisel-hard", 2.0, 0.2),
            ("bevel-", 40.0, 0.45),
            ("inner-glow", 11.0, 0.35),
            ("outer-glow-gradient3-spread40", 14.5, 2.2),
            ("outer-glow-gradient3", 10.5, 1.0),
            ("outer-glow", 7.5, 0.6),
        ],
    );
}
