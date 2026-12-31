//! IbnKabed build: PDF Options, asked by File › Save As and Save a Copy before a
//! layered document is written as a PDF: whether to keep the layers in the file, as Photoshop's
//! "Preserve Photoshop Editing Capabilities" does. Kept, the PDF opens here with its layers again
//! (see [`photal_io::ExportOptions::pdf_layers`]).
//!
//! The save is parked in [`Prompt`] while the modal is up, like Targa Options. Cancel drops the
//! save. Scripts skip the prompt by passing `pdfLayers`.

use crate::{ExportSettings, PhotalApp};

/// A save waiting on the PDF Options answer.
pub struct Prompt {
    /// The document that requested the save, even if tabs change while this is open.
    doc: photal_doc::DocId,
    /// Where the document goes.
    pub path: String,
    /// Keep the layers in the file. Off until chosen: they make it several times as big.
    pub layers: bool,
    /// Save a Copy: the document keeps its path and unsaved changes.
    pub copy: bool,
    /// The step the answered save is recorded as (see `targa_options_ui::Prompt::record`).
    pub record: &'static str,
}

/// Whether saving the active document to `path` asks for PDF Options: a PDF of a document with
/// more than one plain layer, which has something to keep.
pub fn wants_prompt(app: &PhotalApp, path: &str) -> bool {
    photal_engine::file_cmds::extension(path).as_deref() == Some("pdf")
        && app.session.active().is_some_and(|st| crate::services::plain_raster(&st.doc).is_none())
}

/// Parks the save behind the prompt. A prompt already waiting is never replaced.
pub fn park(app: &mut PhotalApp, path: String, copy: bool, record: &'static str) -> Result<(), String> {
    if app.save_options_open() {
        return Err(crate::SAVE_OPTIONS_OPEN.into());
    }
    let doc = app.active_doc_id()?;
    app.pdf_options = Some(Prompt { doc, path, layers: false, copy, record });
    Ok(())
}

pub fn show(app: &mut PhotalApp, ctx: &egui::Context) {
    let Some(p) = &mut app.pdf_options else { return };
    let (mut ok, mut cancel) = (false, false);
    let mut layers = p.layers;
    let modal = egui::Modal::new(egui::Id::unique("pdf-options")).show(ctx, |ui| {
        ui.set_max_width(380.0);
        ui.label(egui::RichText::new(tl!("PDF Options")).font(crate::theme::semibold(15.0)));
        ui.add_space(4.0);
        crate::widgets::hairline(ui);
        ui.add_space(8.0);
        crate::widgets::checkbox(ui, &mut layers, tl!("Keep the layers editable in Photal"));
        ui.weak(tl!("Other apps show the same page either way; the file is larger with its layers."));
        ui.add_space(12.0);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 10.0;
            ok = crate::widgets::primary_button(ui, tl!("OK"), 84.0).clicked();
            cancel = crate::widgets::secondary_button(ui, tl!("Cancel"), 84.0).clicked();
        });
    });
    cancel |= modal.should_close();
    p.layers = layers;
    // A focused button takes Enter as its click without consuming the key: Enter on Cancel cancels.
    if ok || (!cancel && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Enter))) {
        let Some(p) = app.pdf_options.take() else { return };
        let settings = ExportSettings { pdf_layers: p.layers, ..app.save_settings() };
        // A plain Save writes whichever file the action is played on: no path.
        let mut step = if p.record == "file.save" { serde_json::json!({}) } else { serde_json::json!({"path": p.path}) };
        step["pdfLayers"] = p.layers.into();
        app.write_answered_save(ctx, p.doc, p.path, &settings, p.copy, (p.record, step));
    } else if cancel {
        app.pdf_options = None;
        app.ui.status = tl!("Save canceled").into();
        app.ui.status_error = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_a_layered_document_saved_as_pdf_asks() {
        let mut app = PhotalApp::new(photal_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"width": 8, "height": 8})).unwrap();
        assert!(!wants_prompt(&app, "a.pdf"), "one plain layer: nothing to keep");
        app.run("layer.new.layer", json!({})).unwrap();
        assert!(wants_prompt(&app, "a.PDF") && !wants_prompt(&app, "a.png"));
        park(&mut app, "a.pdf".into(), true, "file.saveAs").unwrap();
        assert!(app.save_options_open() && app.pdf_options.as_ref().is_some_and(|p| !p.layers), "the small file unless asked");
        assert!(park(&mut app, "b.pdf".into(), true, "file.saveAs").is_err(), "the waiting prompt stays");
    }
}
