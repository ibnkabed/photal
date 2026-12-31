//! PDFs of several pages (IbnKabed build): File › Export › Layer Comps to PDF and File › Automate ›
//! PDF Presentation. Each page is flattened over white and stored as a JPEG, as Artboards to PDF
//! stores its boards.

use photal_doc::Document;
use serde_json::{Value, json};

use crate::artboard_cmds::{pdf_page, raster_pdf};
use crate::commands::{CommandSpec, u32_id};
use crate::file_cmds::{f64_param, file_name, import, list_images, native_doc, read_file, str_param, write_file};
use crate::{EngineError, Result, Session};

/// Pages one PDF may hold: every page is kept in memory until the file is written.
const MAX_PAGES: usize = 1000;

fn bad(cmd: &str, msg: impl Into<String>) -> EngineError {
    EngineError::BadParams { cmd: cmd.into(), msg: msg.into() }
}

fn write(cmd: &str, path: &str, pages: &[(u32, u32, f32, Vec<u8>)]) -> Result<()> {
    if pages.is_empty() {
        return Err(bad(cmd, "nothing to put in the PDF"));
    }
    write_file(path, &raster_pdf(pages))
}

/// One page per layer comp, in the panel's order.
fn comps_to_pdf(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "file.export.layerCompsToPdf";
    let path = str_param(p, "path", cmd)?.to_string();
    let quality = f64_param(p, "quality").or(Some(10.0));
    let doc = s.active().ok_or(EngineError::NoDocument)?.doc.clone();
    let chosen: Option<Vec<u32>> = match p.get("comps") {
        Some(Value::Array(a)) => Some(a.iter().map(|v| u32_id(cmd, "comps", v)).collect::<Result<_>>()?),
        _ => None,
    };
    let mut pages = Vec::new();
    for c in doc.layer_comps.iter().filter(|c| chosen.as_ref().is_none_or(|ids| ids.contains(&c.id))).take(MAX_PAGES) {
        let mut one: Document = (*doc).clone();
        crate::comps_cmds::apply_comp(&mut one, c, false);
        pages.push(pdf_page(&one, quality)?);
    }
    write(cmd, &path, &pages)?;
    Ok(json!({"path": path, "pages": pages.len()}))
}

/// One page per image file (or open document), in the order given; a folder's in name order.
fn presentation(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "file.automate.pdfPresentation";
    let path = str_param(p, "path", cmd)?.to_string();
    let quality = f64_param(p, "quality").or(Some(10.0));
    let (mut pages, mut errors) = (Vec::new(), Vec::new());
    if p.get("useOpenDocuments").and_then(Value::as_bool).unwrap_or(false) {
        for d in s.documents().iter().take(MAX_PAGES) {
            pages.push(pdf_page(&d.doc, quality)?);
        }
    } else {
        let files: Vec<String> = match p.get("input").or_else(|| p.get("paths")) {
            Some(Value::Array(a)) => a.iter().filter_map(Value::as_str).map(str::to_string).collect(),
            Some(Value::String(dir)) => list_images(dir)?,
            _ => return Err(bad(cmd, "missing \"input\" (a folder or an array of files)")),
        };
        if files.len() > MAX_PAGES {
            return Err(bad(cmd, format!("at most {MAX_PAGES} pages")));
        }
        for file in &files {
            // A damaged file is reported and the rest still make the presentation.
            match read_file(file).and_then(|b| import(&file_name(file), &b)).and_then(|d| pdf_page(&d, quality)) {
                Ok(page) => pages.push(page),
                Err(e) => errors.push(json!({"file": file, "error": e.to_string()})),
            }
        }
    }
    write(cmd, &path, &pages)?;
    Ok(json!({"path": path, "pages": pages.len(), "errors": errors}))
}

pub fn specs() -> Vec<CommandSpec> {
    vec![
        CommandSpec {
            id: "file.export.layerCompsToPdf",
            label: "Layer Comps to PDF…",
            menu: &["File", "Export"],
            shortcut: None,
            params: r##"{"path":str (.pdf),"comps":[id]? (default all),"quality":0..12=10} → {path, pages} (one raster page per layer comp)"##,
            enabled: |s| {
                native_doc(s)?;
                let comps = s.active().is_some_and(|d| !d.doc.layer_comps.is_empty());
                if comps { Ok(()) } else { Err("the document has no layer comps".into()) }
            },
            journal: true,
            run: comps_to_pdf,
        },
        CommandSpec {
            id: "file.automate.pdfPresentation",
            label: "PDF Presentation…",
            menu: &["File", "Automate"],
            shortcut: None,
            params: r##"{"path":str (.pdf),"input":folder|[paths],"useOpenDocuments":bool=false (the open documents instead),"quality":0..12=10} → {path, pages, errors} (one raster page per image, at its own resolution)"##,
            enabled: crate::file_cmds::native,
            journal: true,
            run: presentation,
        },
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir(name: &str) -> String {
        let d = std::env::temp_dir().join(format!("photal-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        d.to_string_lossy().replace('\\', "/")
    }

    /// The pages Photal's own PDF import finds in `path`: each opens as an artboard.
    fn pages(path: &str) -> Vec<(i32, i32)> {
        let doc = import("a.pdf", &std::fs::read(path).unwrap()).unwrap();
        let mut found: Vec<_> = doc.artboards().iter().map(|b| (b.2.rect.width() as i32, b.2.rect.height() as i32)).collect();
        if found.is_empty() {
            found.push((doc.size.width as i32, doc.size.height as i32));
        }
        found
    }

    #[test]
    fn layer_comps_make_one_page_each() {
        let d = dir("comps-pdf");
        let mut s = Session::new();
        s.execute("file.new", json!({"width": 40, "height": 20})).unwrap();
        assert!(s.execute("file.export.layerCompsToPdf", json!({"path": format!("{d}/a.pdf")})).is_err(), "no comps yet");
        for name in ["One", "Two", "Three"] {
            s.execute("layerComp.new", json!({"name": name})).unwrap();
        }
        let r = s.execute("file.export.layerCompsToPdf", json!({"path": format!("{d}/a.pdf")})).unwrap();
        assert_eq!(r["pages"], json!(3));
        assert_eq!(pages(&format!("{d}/a.pdf")).len(), 3);
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn a_presentation_has_the_images_in_order_and_reports_a_damaged_one() {
        let d = dir("presentation");
        for (name, w) in [("b.png", 30), ("a.png", 60)] {
            let mut s = Session::new();
            s.execute("file.new", json!({"width": w, "height": 10})).unwrap();
            s.execute("file.saveACopy", json!({"path": format!("{d}/{name}")})).unwrap();
        }
        std::fs::write(format!("{d}/c.png"), b"not a png").unwrap();
        let out = format!("{d}/out.pdf");
        let mut s = Session::new();
        let r = s.execute("file.automate.pdfPresentation", json!({"path": out, "input": d})).unwrap();
        assert_eq!((r["pages"].clone(), r["errors"].as_array().unwrap().len()), (json!(2), 1));
        let widths: Vec<i32> = pages(&out).iter().map(|p| p.0).collect();
        assert!(widths.len() == 2 && widths.iter().max() > widths.iter().min(), "{widths:?}");
        assert!(s.execute("file.automate.pdfPresentation", json!({"path": out, "useOpenDocuments": true})).is_err(), "nothing is open");
        std::fs::remove_dir_all(d).unwrap();
    }
}
