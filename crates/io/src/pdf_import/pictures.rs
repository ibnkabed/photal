//! IbnKabed build (a saved file is as big as its content needs): what a PDF page
//! that only holds pictures, a scan or a photo, is made of. Rendering it finer than its pictures
//! adds pixels and no detail: a 227 KB photo page opened at 300 dpi held twelve times its pixels
//! and was too big to save again.

use std::panic::AssertUnwindSafe;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use craft_pdf::interpret::font::Glyph;
use craft_pdf::interpret::{
    BlendMode, ClipPath, Context, Device, GlyphDrawMode, Image, InterpreterCache, InterpreterSettings, Paint, PathDrawMode, SoftMask, TransformExt,
    interpret_page,
};
use craft_pdf::syntax::page::Page;
use kurbo::{Affine, BezPath};

/// The pictures of one or more pages.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Pictures {
    /// The finest picture's resolution on its page.
    pub dpi: f64,
    /// The best JPEG quality among them, when every one is a JPEG.
    pub jpeg_quality: Option<u8>,
}

impl Pictures {
    /// Both, as one set.
    fn with(self, other: Pictures) -> Pictures {
        let jpeg_quality = self.jpeg_quality.zip(other.jpeg_quality).map(|(a, b)| a.max(b));
        Pictures { dpi: self.dpi.max(other.dpi), jpeg_quality }
    }
}

/// The pictures of `pages`, or `None` when one of them paints anything else.
pub(super) fn only<'a>(pages: impl Iterator<Item = &'a Page<'a>>) -> Option<Pictures> {
    let mut all: Option<Pictures> = None;
    for page in pages {
        let found = on_page(page)?;
        all = Some(all.map_or(found, |a| a.with(found)));
    }
    all
}

fn on_page<'a>(page: &'a Page<'a>) -> Option<Pictures> {
    let stop = Arc::new(AtomicBool::new(false));
    let settings = InterpreterSettings { cancelled: Some(Arc::clone(&stop)), ..InterpreterSettings::default() };
    let cache = InterpreterCache::new();
    let mut device = Finder { found: None, stop };
    let (width, height) = page.render_dimensions();
    // As for the editable import: a hostile page must not take the process down.
    let result = std::panic::catch_unwind(AssertUnwindSafe(|| {
        let bbox = kurbo::Rect::new(0.0, 0.0, f64::from(width), f64::from(height));
        let mut context = Context::new(page.initial_transform(true).to_kurbo(), bbox, &cache, page.xref(), settings);
        interpret_page(page, &mut context, &mut device);
    }));
    if result.is_err() || device.stop.load(Ordering::Relaxed) {
        return None;
    }
    device.found
}

/// Collects a page's pictures and stops at the first other paint.
struct Finder {
    found: Option<Pictures>,
    stop: Arc<AtomicBool>,
}

impl Finder {
    fn other_paint(&self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

impl<'a> Device<'a> for Finder {
    fn set_soft_mask(&mut self, _mask: Option<SoftMask<'a>>) {}
    fn set_blend_mode(&mut self, _blend_mode: BlendMode) {}
    fn push_clip_path(&mut self, _clip_path: &ClipPath) {}
    fn push_transparency_group(&mut self, _opacity: f32, _mask: Option<SoftMask<'a>>, _blend_mode: BlendMode) {}
    fn pop_clip_path(&mut self) {}
    fn pop_transparency_group(&mut self) {}

    /// White under the pictures is the paper, which many writers paint first.
    fn draw_path(&mut self, _path: &BezPath, _transform: Affine, paint: &Paint<'a>, _draw_mode: &PathDrawMode) {
        let white = matches!(paint, Paint::Color(c) if c.to_rgba().to_rgba8() == [255; 4]);
        if self.found.is_some() || !white {
            self.other_paint();
        }
    }

    /// The hidden text a scanner lays over its picture paints nothing.
    fn draw_glyph(&mut self, _glyph: &Glyph<'a>, _transform: Affine, _glyph_transform: Affine, _paint: &Paint<'a>, draw_mode: &GlyphDrawMode) {
        if !matches!(draw_mode, GlyphDrawMode::Invisible) {
            self.other_paint();
        }
    }

    /// `transform` places the picture's pixels on the page, in points.
    fn draw_image(&mut self, image: Image<'a, '_>, transform: Affine) {
        let [a, b, c, d, ..] = transform.as_coeffs();
        let step = a.hypot(b).min(c.hypot(d));
        let dpi = 72.0 / step;
        if !dpi.is_finite() || dpi <= 0.0 {
            return;
        }
        // The quality is in the JPEG's own tables, when the stream is one as it stands.
        let jpeg_quality = match &image {
            Image::Raster(r) => Some(r.stream().raw_data()).filter(|data| data.starts_with(&[0xFF, 0xD8])).and_then(|data| photal_codecs::jpeg_quality(&data)),
            Image::Stencil(_) => None,
        };
        let one = Pictures { dpi, jpeg_quality };
        self.found = Some(self.found.map_or(one, |all| all.with(one)));
    }
}
