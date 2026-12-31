//! IbnKabed build: the paragraph direction (Right-to-Left / Left-to-Right) lives
//! only in the document's `Txt2` block (`photal_text::psd` direction module). A Photal
//! PSD must carry it, and a reopened layer keeps it.

use photal_doc::text::{CharStyle, ParagraphRun, ParagraphStyle, TextDirection, TextRun};
use photal_doc::{Document, Layer, LayerContent, TextLayer};

fn arabic(direction: TextDirection) -> TextLayer {
    let text = "مرحبا abc";
    let mut t = TextLayer {
        text: text.into(),
        runs: vec![TextRun { len: text.len(), style: CharStyle { font_family: "Arial".into(), size_pt: 24.0, ..Default::default() } }],
        paragraphs: vec![ParagraphRun { len: text.len(), style: ParagraphStyle { direction, ..Default::default() } }],
        ..Default::default()
    };
    t.sync_summary();
    t
}

fn save(layers: &[TextLayer]) -> Vec<u8> {
    let mut doc = Document::new("d", photal_geom::Size::new(200, 60), photal_color::ColorMode::Rgb, photal_color::SampleType::U8);
    for (i, t) in layers.iter().enumerate() {
        let mut t = t.clone();
        t.transform = photal_geom::Affine::translate(100.0, 30.0 + 10.0 * i as f64);
        photal_text::TextEngine::new().render_layer(&mut t, doc.resolution_dpi, doc.pixel_format());
        doc.layers.push(Layer::new(format!("t{i}"), LayerContent::Text(t)));
    }
    photal_io::export(&doc, "d.psd", &Default::default()).unwrap().bytes
}

fn directions(bytes: &[u8]) -> Vec<TextDirection> {
    let back = photal_io::import("d.psd", bytes).unwrap().document;
    back.layers
        .iter()
        .filter_map(|l| match &l.content {
            LayerContent::Text(t) => Some(t.paragraph_runs()[0].style.direction),
            _ => None,
        })
        .collect()
}

#[test]
fn paragraph_direction_round_trips_through_psd() {
    let bytes = save(&[arabic(TextDirection::Rtl), arabic(TextDirection::Ltr), arabic(TextDirection::Auto)]);
    // Auto Arabic is written right to left (Photoshop has no Auto) and reopens so.
    assert_eq!(directions(&bytes), vec![TextDirection::Rtl, TextDirection::Ltr, TextDirection::Rtl]);
    if let Some(dir) = std::env::var_os("PHOTAL_RTL_SAMPLE") {
        std::fs::write(std::path::Path::new(&dir).join("photal-rtl.psd"), &bytes).unwrap();
    }
}

#[test]
fn latin_text_still_writes_no_txt2_block() {
    let mut t = arabic(TextDirection::Auto);
    t.text = "Hello".into();
    t.runs[0].len = 5;
    t.paragraphs[0].len = 5;
    let bytes = save(std::slice::from_ref(&t));
    assert!(!bytes.windows(8).any(|w| w == b"8BIMTxt2"), "ordinary left-to-right type needs no Txt2");
    if let Some(dir) = std::env::var_os("PHOTAL_RTL_SAMPLE") {
        let dir = std::path::Path::new(&dir);
        std::fs::write(dir.join("photal-latin.psd"), &bytes).unwrap();
        // A native Txt2 without any right-to-left paragraph (Optical kerning).
        t.runs[0].style.kerning = photal_doc::text::Kerning::Optical;
        std::fs::write(dir.join("photal-optical.psd"), save(&[t])).unwrap();
        std::fs::write(dir.join("photal-rtl-only.psd"), save(&[arabic(TextDirection::Rtl)])).unwrap();
    }
}

#[test]
#[ignore = "requires files saved by Photoshop"]
fn photoshop_right_to_left_file_opens_right_to_left() {
    // Saved by Photoshop 28: "مرحبا abc", one paragraph.
    let dir = std::path::PathBuf::from(std::env::var("PHOTAL_PHOTOSHOP_FILES").expect("set PHOTAL_PHOTOSHOP_FILES")).join("rtl");
    for (name, want) in [("dirRightToLeft.psd", TextDirection::Rtl), ("dirLeftToRight.psd", TextDirection::Ltr)] {
        let bytes = std::fs::read(dir.join(name)).unwrap();
        assert_eq!(directions(&bytes), vec![want], "{name}");
    }
}
