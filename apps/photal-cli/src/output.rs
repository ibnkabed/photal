use photal_io::ExportOptions;
use serde_json::Value;
use std::io::Write;

use crate::{Result, args::ExportArgs};

/// The `--format` family's options. A bad value never gets here: clap refused it.
impl From<&ExportArgs> for ExportOptions {
    fn from(a: &ExportArgs) -> Self {
        // TIFF output is flat unless asked: scripted conversions keep predictable sizes.
        let mut o = ExportOptions {
            tiff_layers: a.tiff_layers,
            pdf_layers: a.pdf_layers,
            psd_video: if a.psd_video.as_deref() == Some("shown") { photal_io::PsdVideo::Shown } else { photal_io::PsdVideo::Frames },
            svg: photal_io::SvgOptions { live_text: a.svg_text.as_deref() == Some("live"), flat: a.svg_flat },
            tiff_transparency: a.tiff_transparency,
            tga_bits: a.tga_bits,
            pcraft_full_composite: a.pcraft_full_composite,
            ..Default::default()
        };
        if let Some(q) = a.quality {
            o.encode.jpeg_quality = q;
            // Asking for a quality asks for a lossy WebP; the default WebP stays lossless.
            o.encode.webp_quality = q;
            o.encode.webp_lossless = false;
        }
        o.encode.dpx_bits = a.dpx_bits;
        if let Some(c) = a.tiff_compression {
            o.encode.tiff_compression = c;
        }
        o.encode.tiff_pyramid = a.tiff_pyramid;
        if let Some(f) = a.jpeg_format {
            o.encode.jpeg_format = f;
        }
        if let Some(c) = a.dds_compression {
            o.encode.dds.compression = c;
        }
        o.encode.dds.mipmaps = a.dds_mipmaps;
        o.psd_maximize_compatibility = !a.no_maximize_compatibility;
        // Conversions keep the whole packet unless asked, as Save As does (#733, #9466).
        if let Some(m) = a.metadata {
            o.xmp = m;
        }
        o
    }
}

/// `opts` for saving `doc`: without a `--quality`, a JPEG or lossy WebP is written at the quality
/// its own file had, as a save in the window is. A higher one only makes the file bigger.
pub(crate) fn for_document(opts: &ExportOptions, a: &ExportArgs, doc: &photal_doc::Document) -> ExportOptions {
    let mut opts = opts.clone();
    if a.quality.is_none() {
        photal_io::apply_file_encoding(doc, &mut opts.encode);
    }
    opts
}

pub(crate) fn warn_all(err: &mut dyn Write, ws: &[String]) {
    for w in ws {
        let _ = writeln!(err, "warning: {w}");
    }
}

pub(crate) fn warn_dedup(err: &mut dyn Write, ws: &[String], seen: &mut std::collections::HashSet<String>) {
    for w in ws {
        if seen.insert(w.clone()) {
            let _ = writeln!(err, "warning: {w}");
        }
    }
}

/// How [`print_json`] lays the JSON out.
pub(crate) enum JsonStyle {
    Pretty,
    Compact,
}

pub(crate) fn print_json(out: &mut dyn Write, v: &Value, style: JsonStyle) -> Result {
    let s = match style {
        JsonStyle::Pretty => serde_json::to_string_pretty(v),
        JsonStyle::Compact => serde_json::to_string(v),
    }?;
    Ok(writeln!(out, "{s}")?)
}
