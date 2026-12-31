//! Help › Report an Issue… (IbnKabed build): what a report of a problem needs, gathered on this
//! machine and shown before anything is done with it. Nothing is sent and no web page
//! opens: the text is copied, or saved to a file, for the user to send through Help › Support.

use serde_json::{Value, json};

use crate::PhotalApp;

/// Commands and log lines a report ends with.
const COMMANDS: usize = 20;
const LOG_LINES: usize = 60;
/// A log line longer than this is cut.
const LINE_CHARS: usize = 400;

/// The dialog field that makes the System Info window a report.
pub(crate) const FIELD: &str = "report";

/// The report, in English in every language, like System Info. Commands are listed by id alone:
/// their parameters may hold text or file names.
pub(crate) fn lines(app: &PhotalApp) -> Vec<String> {
    let mut out = crate::gpu_status::system_info(app);
    out.push(String::new());
    match app.session.active() {
        Some(st) => {
            let d = &st.doc;
            out.push(format!("Document: {} x {} px, {:?}, {:?}, {} layers", d.size.width, d.size.height, d.mode, d.depth, d.walk().len()));
        }
        None => out.push("Document: none open".into()),
    }
    if app.ui.status_error {
        out.push(format!("Last message: {}", app.ui.status));
    }
    let journal = &app.session.journal;
    out.push(String::new());
    out.push("Last commands:".into());
    out.extend(journal.iter().skip(journal.len().saturating_sub(COMMANDS)).map(|(id, _)| format!("  {id}")));
    if let Some(log) = app.services.recent_log.as_ref().map(|read| read(LOG_LINES)).filter(|l| !l.is_empty()) {
        out.push(String::new());
        out.push("Log:".into());
        out.extend(log.iter().map(|l| format!("  {}", l.chars().take(LINE_CHARS).collect::<String>())));
    }
    out
}

pub(crate) fn open(app: &mut PhotalApp) -> Value {
    let report = lines(app);
    let mut fields = serde_json::Map::new();
    fields.insert("systemInfo".into(), json!(true));
    fields.insert(FIELD.into(), json!(report));
    json!({"dialog": app.ui.open_dialog(crate::state::DialogKind::About, fields), "report": report})
}

/// The window's content: the report as it was when it opened, so what is read is what is saved.
pub(crate) fn body(app: &mut PhotalApp, ui: &mut egui::Ui, report: &[String]) {
    ui.label(tl!("Nothing is sent. Copy the report or save it, and pass it on with a few words on what happened."));
    ui.add_space(6.0);
    egui::ScrollArea::both().id_salt("problem-report").max_height(360.0).show(ui, |ui| {
        ui.with_layout(egui::Layout::top_down(egui::Align::LEFT), |ui| {
            for line in report {
                ui.add(egui::Label::new(egui::RichText::new(line).font(crate::theme::mono(11.5))).selectable(true).extend());
            }
        });
    });
    ui.add_space(8.0);
    ui.horizontal(|ui| {
        if crate::widgets::secondary_button(ui, tl!("Copy"), 84.0).clicked() {
            ui.ctx().copy_text(report.join("\n"));
        }
        if crate::widgets::secondary_button(ui, tl!("Save…"), 84.0).clicked()
            && let Err(e) = save(app, report)
        {
            app.ui.status = e;
            app.ui.status_error = true;
        }
    });
}

fn save(app: &mut PhotalApp, report: &[String]) -> Result<Value, String> {
    let text = report.join("\r\n");
    app.pick_save("Photal report.txt", move |app, path| {
        let write = app.services.write.as_mut().ok_or("no writer configured")?;
        write(&path, text.as_bytes())?;
        app.ui.status_error = false;
        app.ui.status = crate::i18n::fmt(tl!("Saved the report to {file}"), &[("file", &crate::file_open::display_name(&path))]);
        Ok(Value::Null)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The report names what happened, opens no web page, and leaves command parameters out.
    #[test]
    fn a_report_is_gathered_here_and_sends_nothing() {
        let opened = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let seen = opened.clone();
        let services = crate::Services {
            open_url: Some(Box::new(move |_: &str| {
                seen.store(true, std::sync::atomic::Ordering::Relaxed);
                Ok(())
            })),
            recent_log: Some(Box::new(|n| vec!["ERROR something broke".repeat(100); n.min(2)])),
            ..Default::default()
        };
        let mut app = PhotalApp::new(photal_engine::Session::new(), services);
        app.run("file.new", json!({"width": 30, "height": 20, "name": "private name"})).unwrap();
        app.run("layer.new.layer", json!({"name": "secret layer"})).unwrap();
        let r = crate::menus::invoke(&mut app, &egui::Context::default(), "help.reportIssue", json!({})).unwrap();
        assert!(r["dialog"].is_u64());
        let text = lines(&app).join("\n");
        assert!(text.contains("Document: 30 x 20 px") && text.contains("  layer.new.layer") && text.contains("something broke"), "{text}");
        assert!(!text.contains("secret layer") && !text.contains("private name"), "{text}");
        assert!(text.lines().all(|l| l.chars().count() <= LINE_CHARS + 2));
        assert!(!opened.load(std::sync::atomic::Ordering::Relaxed), "no page opens");
    }
}
