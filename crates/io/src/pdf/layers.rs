//! IbnKabed build: the layers of a saved PDF, as Photoshop's "Preserve Photoshop
//! Editing Capabilities" keeps them. The document is written a second time, as a PSD, in a private
//! stream of the PDF (`/PieceInfo`, ISO 32000-1 14.5), which other readers skip. The trailer names
//! where the stream lies, so opening the file finds it without a PDF parser; a file another app
//! has changed since no longer ends with our trailer and opens as the pages it shows.

use photal_doc::Document;

use crate::{ExportOptions, IoError};

/// The trailer key: `/PhotalLayers [offset length]`.
const KEY: &str = "/PhotalLayers [";
/// How far from the end of the file our trailer lies at most.
const TAIL: usize = 256;

/// The document as a PSD, with the warnings of that format.
pub(super) fn psd(doc: &Document, opts: &ExportOptions, ctl: &photal_raster::Interrupt) -> Result<(Vec<u8>, Vec<String>), IoError> {
    let opts = ExportOptions {
        image_previews: false,
        psd_maximize_compatibility: false,
        document_path: opts.document_path.clone(),
        read_linked_files: opts.read_linked_files,
        ..ExportOptions::default()
    };
    let r = crate::export_with(doc, "layers.psd", &opts, ctl)?;
    Ok((r.bytes, r.warnings))
}

/// The catalog's entry for the stream in object `object`.
pub(super) fn catalog_entry(object: u32) -> String {
    format!(" /PieceInfo << /Photal << /LastModified (D:19700101000000Z) /Private {object} 0 R >> >>")
}

/// The stream object's body and where the PSD starts in it.
pub(super) fn stream(psd: &[u8]) -> (Vec<u8>, usize) {
    let mut body = format!("<< /Type /PhotalLayers /Length {} >>\nstream\n", psd.len()).into_bytes();
    let at = body.len();
    body.extend_from_slice(psd);
    body.extend_from_slice(b"\nendstream");
    (body, at)
}

/// The trailer's entry for a PSD at `offset`.
pub(super) fn trailer_entry(offset: usize, length: usize) -> String {
    format!(" {KEY}{offset} {length}]")
}

/// The PSD inside a PDF that [`super::export`] wrote and nobody has changed.
pub(crate) fn find(pdf: &[u8]) -> Option<&[u8]> {
    let tail = pdf.get(pdf.len().saturating_sub(TAIL)..)?;
    let at = tail.windows(KEY.len()).rposition(|w| w == KEY.as_bytes())? + KEY.len();
    let rest = tail.get(at..)?;
    // One end-of-file mark after it: a later update would have written its own.
    if !rest.ends_with(b"%%EOF\n") || rest.windows(5).filter(|w| w == b"%%EOF").count() != 1 {
        return None;
    }
    let numbers = std::str::from_utf8(rest.get(..rest.iter().position(|b| *b == b']')?)?).ok()?;
    let (offset, length) = numbers.split_once(' ')?;
    let offset: usize = offset.parse().ok()?;
    let psd = pdf.get(offset..offset.checked_add(length.parse().ok()?)?)?;
    psd.starts_with(b"8BPS").then_some(psd)
}

#[cfg(test)]
mod tests {
    use super::*;
    use photal_color::{ColorMode, SampleType};
    use photal_doc::{Layer, LayerContent};
    use photal_geom::{Rect, Size};

    fn layered() -> Document {
        let mut doc = Document::new("t", Size { width: 12, height: 8 }, ColorMode::Rgb, SampleType::U8);
        for (name, x, colour) in [("low", 0, [1.0, 0.0, 0.0, 1.0]), ("high", 4, [0.0, 0.0, 1.0, 0.5])] {
            let mut s = photal_raster::Surface::new(doc.pixel_format());
            s.fill_rect(Rect::new(x, 0, x + 6, 6), &colour);
            let mut layer = Layer::raster(name, doc.pixel_format());
            layer.content = LayerContent::Raster(s);
            doc.layers.push(layer);
        }
        doc
    }

    #[test]
    fn a_pdf_with_its_layers_opens_as_them() {
        let doc = layered();
        let opts = ExportOptions { pdf_layers: true, ..Default::default() };
        let pdf = crate::export(&doc, "t.pdf", &opts).unwrap().bytes;
        let back = crate::import("t.pdf", &pdf).unwrap().document;
        let names = |d: &Document| d.layers.iter().map(|l| l.name.clone()).collect::<Vec<_>>();
        assert_eq!((names(&back), back.name.as_str()), (names(&doc), "t.pdf"));
        let px = back.layers.last().and_then(Layer::surface).unwrap().pixel(6, 2);
        assert!((px[2] - 1.0).abs() < 0.01 && (px[3] - 0.5).abs() < 0.01, "{px:?}");
        // A PDF parser reads the same file, and its page is the flat one.
        assert_eq!(lopdf::Document::load_mem(&pdf).unwrap().get_pages().len(), 1);
        let flat = crate::export(&doc, "t.pdf", &ExportOptions::default()).unwrap().bytes;
        assert!(find(&flat).is_none() && flat.len() < pdf.len());
    }

    #[test]
    fn a_file_changed_by_another_app_opens_as_its_page() {
        let opts = ExportOptions { pdf_layers: true, ..Default::default() };
        let pdf = crate::export(&layered(), "t.pdf", &opts).unwrap().bytes;
        assert!(find(&pdf).is_some());
        let mut updated = pdf.clone();
        updated.extend_from_slice(b"xref\n0 0\ntrailer\n<< >>\nstartxref\n0\n%%EOF\n");
        assert!(find(&updated).is_none());
        for hostile in ["", "9 9", "99999999999999999999999 1", "18446744073709551615 9", "0 4", "x y"] {
            assert!(find(format!("trailer << {KEY}{hostile}] >>\nstartxref\n0\n%%EOF\n").as_bytes()).is_none(), "{hostile}");
        }
    }
}
