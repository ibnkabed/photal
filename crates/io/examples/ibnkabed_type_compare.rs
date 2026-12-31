//! IbnKabed build: how each type layer of a Photoshop file is drawn from its text model against the pixels Photoshop
//! stored for it (`oracle_diff` shows those stored pixels, so it can't judge the type engine).
//!
//! ```sh
//! cargo run --release -p photal-io --example ibnkabed_type_compare -- <file.psd or folder> [out folder for PNGs]
//! ```
//! One line per layer: ink bounds (Photoshop, ours), overlap (IoU, 1 is identical). A PNG shows Photoshop red, ours cyan.
use photal_doc::{Layer, LayerContent};
use photal_geom::Rect;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let path = std::path::PathBuf::from(args.next().ok_or("a PSD file or folder is needed")?);
    let out = args.next().map(std::path::PathBuf::from);
    let mut files = if path.is_dir() { std::fs::read_dir(&path)?.filter_map(|e| Some(e.ok()?.path())).collect() } else { vec![path] };
    files.retain(|f| f.extension().is_some_and(|e| e.eq_ignore_ascii_case("psd")));
    files.sort();
    let mut engine = photal_text::TextEngine::with_system_fonts();
    for f in files {
        let name = f.file_name().unwrap_or_default().to_string_lossy().to_string();
        let imported = photal_io::import(&name, &std::fs::read(&f)?)?;
        for w in &imported.warnings {
            println!("{name}: {w}");
        }
        let doc = imported.document;
        for (i, (_, _, layer)) in doc.walk().into_iter().enumerate() {
            compare(&mut engine, &doc, &name, i, layer, out.as_deref())?;
        }
    }
    Ok(())
}

fn compare(
    engine: &mut photal_text::TextEngine,
    doc: &photal_doc::Document,
    name: &str,
    index: usize,
    layer: &Layer,
    out: Option<&std::path::Path>,
) -> Result<(), Box<dyn std::error::Error>> {
    let LayerContent::Text(t) = &layer.content else { return Ok(()) };
    let Some(theirs) = &t.cache else { return Ok(()) };
    let (_, ours) = engine.render(t, doc.resolution_dpi, doc.pixel_format());
    let (a, b) = (theirs.content_bounds(), ours.surface.content_bounds());
    let u = Rect::new(a.x0.min(b.x0), a.y0.min(b.y0), a.x1.max(b.x1), a.y1.max(b.y1));
    let alpha = |s: &photal_raster::Surface| -> Vec<f32> { s.read_region(u).chunks_exact(s.channels()).map(|p| p.last().copied().unwrap_or(0.0)).collect() };
    let (pa, pb) = (alpha(theirs), alpha(&ours.surface));
    let (inter, union) = pa.iter().zip(&pb).fold((0.0f32, 0.0f32), |(i, j), (x, y)| (i + x.min(*y), j + x.max(*y)));
    if std::env::var_os("SHOW").is_some() {
        for p in t.paragraph_runs() {
            println!("  {:?} {:?}", p.style.align, p.style.direction);
        }
    }
    let shape = format!("{:?}", t.shape);
    let r = |r: Rect| format!("({},{})-({},{})", r.x0, r.y0, r.x1, r.y1);
    let kind = shape.split([' ', '{']).next().unwrap_or("");
    println!("{name:38} {kind:6} Photoshop {:22} ours {:22} IoU {:.3}", r(a), r(b), if union > 0.0 { inter / union } else { 1.0 });
    if let Some(dir) = out {
        std::fs::create_dir_all(dir)?;
        let (w, h) = (u.width().max(1), u.height().max(1));
        const K: u32 = 3;
        let mut px = Vec::with_capacity((w * h * K * K * 3) as usize);
        for y in 0..h * K {
            for x in 0..w * K {
                let i = ((y / K) * w + x / K) as usize;
                let v = |p: &[f32]| (255.0 * (1.0 - p.get(i).copied().unwrap_or(0.0).clamp(0.0, 1.0))) as u8;
                px.extend([v(&pb), v(&pa), v(&pa)]);
            }
        }
        let img = photal_codecs::Image::from_raw(w * K, h * K, photal_codecs::ChannelLayout::Rgb, photal_codecs::SampleType::U8, px)?;
        std::fs::write(dir.join(format!("{name}-{index}.png")), photal_codecs::encode(&img, photal_codecs::Format::Png, &Default::default())?)?;
    }
    Ok(())
}
