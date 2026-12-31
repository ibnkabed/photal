//! IbnKabed build (a saved file is as big as its content needs): how a page's
//! picture is stored. Lossless Flate, with PNG prediction where that helps, suits drawings and
//! text; a photo stored that way is several times its JPEG, so it is written as one.

use photal_codecs::{ChannelLayout, EncodeOptions, Format, Image};

use super::{PrintImage, deflate, flate};

/// The image dictionary's entries for how the samples are stored (the colour space over `space`,
/// the bits, `/Filter` and what it needs), and the stored bytes. Without `jpeg` the fast lossless
/// form of a print job.
pub(super) fn store(img: &PrintImage, space: &str, jpeg: Option<&EncodeOptions>) -> (String, Vec<u8>) {
    let full = format!("/ColorSpace {space} /BitsPerComponent 8");
    let Some(opts) = jpeg else { return (format!("{full} /Filter /FlateDecode"), deflate(&img.data)) };
    let (entry, lossless) = match Indexed::of(img) {
        Some(i) => {
            let (filter, bytes) = lossless(&i.data, i.row, 1, i.bits, img.width);
            (format!("/ColorSpace [/Indexed {space} {} <{}>] /BitsPerComponent {} {filter}", i.last, i.palette, i.bits), bytes)
        }
        None => {
            let (filter, bytes) = lossless(&img.data, (img.width as usize).saturating_mul(img.channels), img.channels, 8, img.width);
            (format!("{full} {filter}"), bytes)
        }
    };
    match as_jpeg(img, opts) {
        // A JPEG that saves little would only lose detail.
        Some(jpeg) if jpeg.len() < lossless.len() / 5 * 3 => {
            // Adobe's CMYK JPEGs hold the ink inverted.
            let decode = if img.channels == 4 { " /Decode [1 0 1 0 1 0 1 0]" } else { "" };
            (format!("{full} /Filter /DCTDecode{decode}"), jpeg)
        }
        _ => (entry, lossless),
    }
}

fn as_jpeg(img: &PrintImage, opts: &EncodeOptions) -> Option<Vec<u8>> {
    let layout = match img.channels {
        1 => ChannelLayout::Gray,
        4 => ChannelLayout::Cmyk,
        _ => ChannelLayout::Rgb,
    };
    let image = Image::from_u8(img.width, img.height, layout, img.data.clone()).ok()?;
    // The page carries the profile; baseline is what every PDF reader decodes.
    let opts = EncodeOptions { embed_icc: false, embed_metadata: false, jpeg_format: photal_codecs::JpegFormat::Baseline, ..opts.clone() };
    photal_codecs::encode(&image, Format::Jpeg, &opts).ok()
}

/// A picture of at most 256 colours, as a scanned page or a drawing is, by palette: the same pixels
/// in 1 to 8 bits each instead of 24.
struct Indexed {
    data: Vec<u8>,
    /// Bytes in a row.
    row: usize,
    bits: usize,
    /// The palette in hexadecimal, and its last index.
    palette: String,
    last: usize,
}

impl Indexed {
    fn of(img: &PrintImage) -> Option<Indexed> {
        let n = img.channels;
        let width = img.width as usize;
        // Below this a palette takes what it saves.
        if n == 0 || width == 0 || img.data.len() / n < 4096 {
            return None;
        }
        let key = |px: &[u8]| px.iter().fold(0u32, |k, v| (k << 8) | u32::from(*v));
        let mut colours = std::collections::BTreeSet::new();
        let mut last = None;
        for px in img.data.chunks_exact(n) {
            let k = key(px);
            if last != Some(k) && colours.insert(k) && colours.len() > 256 {
                return None;
            }
            last = Some(k);
        }
        let bits = match colours.len() {
            0 => return None,
            1..=2 => 1,
            3..=4 => 2,
            5..=16 => 4,
            // Eight bits a pixel is what gray already is.
            _ if n == 1 => return None,
            _ => 8,
        };
        let index: std::collections::HashMap<u32, u8> = colours.iter().zip(0u8..=255).map(|(k, i)| (*k, i)).collect();
        let per_byte = 8 / bits;
        let row = width.div_ceil(per_byte);
        let mut data = Vec::with_capacity(row.saturating_mul(img.height as usize));
        for line in img.data.chunks(width * n) {
            for group in line.chunks(per_byte * n) {
                let packed = group.chunks_exact(n).enumerate().fold(0u8, |byte, (i, px)| {
                    let shift = 8 - bits * (i + 1);
                    byte | (index.get(&key(px)).copied().unwrap_or(0) << shift)
                });
                data.push(packed);
            }
        }
        let digits = 2 * n;
        let palette = colours.iter().map(|k| format!("{k:0digits$x}")).collect();
        Some(Indexed { data, row, bits, palette, last: colours.len() - 1 })
    }
}

/// Rows of `row` bytes, `colors` samples of `bits` bits for each of `width` pixels.
fn lossless(data: &[u8], row: usize, colors: usize, bits: usize, width: u32) -> (String, Vec<u8>) {
    let plain = flate(data, 6);
    if row > 0 {
        let predicted = flate(&predict(data, row, colors), 6);
        if predicted.len() < plain.len() / 10 * 9 {
            let entry = format!("/Filter /FlateDecode /DecodeParms << /Predictor 15 /Colors {colors} /BitsPerComponent {bits} /Columns {width} >>");
            return (entry, predicted);
        }
    }
    ("/Filter /FlateDecode".into(), plain)
}

/// `data` with each row of `row` bytes behind the PNG filter (None, Sub, Up or Paeth) that leaves
/// the smallest differences.
fn predict(data: &[u8], row: usize, channels: usize) -> Vec<u8> {
    let blank = vec![0u8; row];
    let mut above: &[u8] = &blank;
    let mut out = Vec::with_capacity(data.len() + data.len() / row + 1);
    let mut best = Vec::with_capacity(row);
    let mut trial = Vec::with_capacity(row);
    for line in data.chunks(row) {
        let mut chosen = (u64::MAX, 0u8);
        for filter in [0u8, 1, 2, 4] {
            trial.clear();
            trial.extend(line.iter().enumerate().map(|(i, v)| {
                let before = |s: &[u8]| i.checked_sub(channels).and_then(|j| s.get(j)).copied().unwrap_or(0);
                let up = above.get(i).copied().unwrap_or(0);
                v.wrapping_sub(match filter {
                    0 => 0,
                    1 => before(line),
                    2 => up,
                    _ => paeth(before(line), up, before(above)),
                })
            }));
            let cost = trial.iter().map(|v| u64::from(v.cast_signed().unsigned_abs())).sum();
            if cost < chosen.0 {
                chosen = (cost, filter);
                std::mem::swap(&mut best, &mut trial);
            }
        }
        out.push(chosen.1);
        out.extend_from_slice(&best);
        above = line;
    }
    out
}

/// The PNG specification's Paeth predictor.
fn paeth(left: u8, up: u8, corner: u8) -> u8 {
    let p = i16::from(left) + i16::from(up) - i16::from(corner);
    let [a, b, c] = [left, up, corner].map(|v| (p - i16::from(v)).abs());
    if a <= b && a <= c {
        left
    } else if b <= c {
        up
    } else {
        corner
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use photal_color::{ColorMode, SampleType};
    use photal_doc::{Document, Layer};
    use photal_geom::{Rect, Size};

    /// A document of `mode` holding what `at` gives each pixel.
    fn picture(mode: ColorMode, side: u32, at: impl Fn(u32, u32) -> f32) -> Document {
        let mut doc = Document::new("t", Size { width: side, height: side }, mode, SampleType::U8);
        let n = mode.color_channels();
        let values: Vec<f32> = (0..side * side)
            .flat_map(|i| {
                let v = at(i % side, i / side);
                (0..=n).map(move |c| if c == n { 1.0 } else { v * (1.0 - 0.15 * c as f32) })
            })
            .collect();
        let mut layer = Layer::raster("Background", doc.pixel_format());
        if let photal_doc::LayerContent::Raster(s) = &mut layer.content {
            s.write_region(Rect::new(0, 0, side as i32, side as i32), &values);
        }
        doc.layers.push(layer);
        doc
    }

    /// Smooth light with sensor noise.
    fn photo(x: u32, y: u32) -> f32 {
        let noise = (x.wrapping_mul(7919) ^ y.wrapping_mul(104_729)).wrapping_mul(2_654_435_761) >> 24;
        (0.2 + (x + y) as f32 / 1000.0 + noise as f32 / 255.0 * 0.06).min(1.0)
    }

    fn save(doc: &Document) -> Vec<u8> {
        crate::export(doc, "t.pdf", &crate::ExportOptions::default()).unwrap().bytes
    }

    fn has(pdf: &[u8], needle: &str) -> bool {
        pdf.windows(needle.len()).any(|w| w == needle.as_bytes())
    }

    #[test]
    fn a_photo_is_stored_as_a_jpeg_and_opens_as_it_was() {
        for mode in [ColorMode::Rgb, ColorMode::Grayscale, ColorMode::Cmyk] {
            let doc = picture(mode, 256, photo);
            let pdf = save(&doc);
            assert!(has(&pdf, "/DCTDecode"), "{mode:?}");
            // The same page stored without loss is the reference.
            let n = mode.color_channels();
            assert!(pdf.len() < 256 * 256 * n / 3, "{mode:?}: {} bytes", pdf.len());
            let opts = crate::ImportOptions { pdf_dpi: doc.resolution_dpi, ..Default::default() };
            let open = |bytes: &[u8]| crate::import_with_options("t.pdf", bytes, &opts).unwrap().document;
            let back = open(&pdf);
            let mut flat = crate::ExportOptions::default();
            flat.encode.jpeg_quality = 100;
            let fine = open(&crate::export(&doc, "t.pdf", &flat).unwrap().bytes);
            let px = |d: &Document| photal_compose::flatten(d).px.to_vec();
            let lossless = photal_compose::flatten(&doc).px.to_vec();
            assert_eq!(px(&back).len(), lossless.len());
            for (a, b) in px(&back).iter().zip(px(&fine)).step_by(97) {
                assert!(a.iter().zip(b).all(|(a, b)| (a - b).abs() < 0.08), "{mode:?}: {a:?} {b:?}");
            }
            if mode != ColorMode::Cmyk {
                for (a, b) in px(&back).iter().zip(&lossless).step_by(97) {
                    assert!(a.iter().zip(b).all(|(a, b)| (a - b).abs() < 0.08), "{mode:?}: {a:?} {b:?}");
                }
            } else {
                // Inverted ink would turn the light corner dark.
                let (corner, end) = (px(&back)[0], px(&back)[256 * 256 - 1]);
                assert!(corner[0] > end[0] + 0.1, "more ink is darker: {corner:?} {end:?}");
            }
        }
    }

    #[test]
    fn a_drawing_stays_lossless_and_is_predicted_where_that_helps() {
        let lines = picture(ColorMode::Rgb, 256, |x, y| if (x / 9 + y / 7) % 2 == 0 { 1.0 } else { 0.0 });
        assert!(!has(&save(&lines), "/DCTDecode"));
        // A ramp that never repeats a row: nothing for Flate alone, everything for prediction.
        let ramp = PrintImage {
            width: 256,
            height: 64,
            channels: 1,
            data: (0..64u32).flat_map(|y| (0..256u32).map(move |x| (x * 3 + y * y) as u8)).collect(),
            icc: None,
        };
        let (entry, bytes) = lossless(&ramp.data, 256, 1, 8, 256);
        assert!(entry.contains("/Predictor 15") && bytes.len() < flate(&ramp.data, 6).len());
    }

    /// Few colours go by palette, at every depth of index and with rows that end inside a byte.
    #[test]
    fn few_colours_are_stored_by_palette_and_open_the_same() {
        for (colours, bits) in [(2u32, 1), (4, 2), (13, 4), (200, 8)] {
            let doc = picture(ColorMode::Rgb, 85, |x, y| ((x / 3 + y * 7) % colours) as f32 / colours as f32);
            let pdf = save(&doc);
            assert!(has(&pdf, "[/Indexed ") && has(&pdf, &format!("/BitsPerComponent {bits} ")), "{colours} colours");
            assert!(!has(&pdf, "/DCTDecode"), "{colours} colours");
            let back = crate::import("t.pdf", &pdf).unwrap().document;
            assert_eq!((back.size, back.resolution_dpi), (doc.size, doc.resolution_dpi), "its own pixels, not 300 dpi");
            let (a, b) = (photal_compose::flatten(&back), photal_compose::flatten(&doc));
            assert!(a.px.iter().flatten().zip(b.px.iter().flatten()).all(|(a, b)| (a - b).abs() < 0.004), "{colours} colours");
        }
    }

    /// A small PDF opened and saved again stays small and keeps its size.
    #[test]
    fn a_photo_page_opened_and_saved_again_does_not_grow() {
        let doc = picture(ColorMode::Rgb, 400, photo);
        let mut opts = crate::ExportOptions::default();
        opts.encode.jpeg_quality = 40;
        let small = crate::export(&doc, "t.pdf", &opts).unwrap().bytes;
        let opened = crate::import("t.pdf", &small).unwrap().document;
        assert_eq!((opened.size, opened.resolution_dpi), (doc.size, doc.resolution_dpi));
        let quality = opened.file_encoding.jpeg_quality.unwrap();
        assert!((35..=45).contains(&quality), "{quality}");
        let mut again = crate::ExportOptions::default();
        crate::apply_file_encoding(&opened, &mut again.encode);
        let saved = crate::export(&opened, "t.pdf", &again).unwrap().bytes;
        assert!(saved.len() < small.len() * 11 / 10, "{} bytes became {}", small.len(), saved.len());
    }

    #[test]
    fn a_print_job_keeps_every_pixel() {
        let img = PrintImage { width: 8, height: 8, channels: 1, data: (0..64).collect(), icc: None };
        let entry = "/ColorSpace /DeviceGray /BitsPerComponent 8 /Filter /FlateDecode".to_string();
        assert_eq!(store(&img, "/DeviceGray", None), (entry, deflate(&img.data)));
    }
}
