//! IbnKabed build: Preferences › General › Color Picker: System. The Color Picker still
//! opens as a dialog, so everything that waits for its colour works the same, but it only says that
//! the system's colour window is open and closes with that window's answer. Without a system window
//! (other platforms, one already open) the app's own picker shows.

use std::sync::mpsc::{Receiver, TryRecvError};

use photal_engine::prefs::ColorPicker;
use serde_json::{Map, Value, json};

use crate::PhotalApp;
use crate::color_picker_ui::{owns, parse_hex, set_picked};

/// The picker is waiting for the system's window.
const WAITING: &str = "__systemColor";
/// The system's window was tried for this picker already.
const TRIED: &str = "__systemColorTried";

/// The system window being waited for: the dialog it answers, and its answer.
pub(crate) type Open = (u64, Receiver<Option<[u8; 3]>>);

/// Whether the dialog with fields `f` shows only that the system's window is open.
pub(crate) fn waiting(f: &Map<String, Value>) -> bool {
    f.contains_key(WAITING)
}

/// Each frame, before the dialogs draw: opens the system's window for a new Color Picker, and
/// takes its answer.
pub(crate) fn tick(app: &mut PhotalApp, ctx: &egui::Context) {
    if let Some((id, rx)) = app.system_color.take() {
        match rx.try_recv() {
            Err(TryRecvError::Empty) => {
                app.system_color = Some((id, rx));
                ctx.request_repaint_after(std::time::Duration::from_millis(100));
                return;
            }
            answer => finish(app, id, answer.ok()),
        }
        ctx.request_repaint();
    }
    if app.session.prefs().general.color_picker != ColorPicker::System {
        return;
    }
    let Some(d) = app.ui.dialogs.last_mut().filter(|d| owns(&d.fields) && !d.fields.contains_key(TRIED)) else { return };
    let Some(open) = app.services.system_color.as_mut() else { return };
    let rgb = d.fields.get("color").and_then(Value::as_str).and_then(parse_hex).unwrap_or([0.0; 3]);
    d.fields.insert(TRIED.into(), json!(true));
    d.fields.insert(WAITING.into(), json!(true));
    app.system_color = Some((d.id, open(rgb.map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8))));
    ctx.request_repaint();
}

/// `answer`: the colour chosen, `Some(None)` for Cancel, `None` when no window opened.
fn finish(app: &mut PhotalApp, id: u64, answer: Option<Option<[u8; 3]>>) {
    // Closed meanwhile (its parent dialog closed, the control channel): nobody waits.
    let Some(d) = app.ui.dialog_mut(id) else { return };
    d.fields.remove(WAITING);
    let done = match answer {
        None => return,
        Some(None) => super::cancel(app, id),
        Some(Some(rgb)) => {
            set_picked(&mut d.fields, rgb.map(|v| f32::from(v) / 255.0));
            super::confirm(app, id)
        }
    };
    if let Err(e) = done {
        app.ui.status = e;
        app.ui.status_error = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::{Sender, channel};
    use std::sync::{Arc, Mutex};

    type Asked = Arc<Mutex<Vec<([u8; 3], Sender<Option<[u8; 3]>>)>>>;

    fn app() -> (PhotalApp, Asked) {
        let asked: Asked = Arc::default();
        let log = asked.clone();
        let services = crate::Services {
            system_color: Some(Box::new(move |rgb| {
                let (tx, rx) = channel();
                log.lock().unwrap().push((rgb, tx));
                rx
            })),
            ..Default::default()
        };
        (PhotalApp::new(photal_engine::Session::new(), services), asked)
    }

    #[test]
    fn the_system_window_answers_for_the_picker() {
        let (mut app, asked) = app();
        let ctx = egui::Context::default();
        app.session.tools.foreground = [1.0, 0.0, 0.0, 1.0];
        // The preference is off: the app's own picker.
        let id = crate::color_picker_ui::open(&mut app, "foreground");
        tick(&mut app, &ctx);
        assert!(asked.lock().unwrap().is_empty());
        crate::dialogs::cancel(&mut app, id).unwrap();
        app.session.edit_prefs(|p| p.general.color_picker = ColorPicker::System);

        crate::color_picker_ui::open(&mut app, "foreground");
        tick(&mut app, &ctx);
        tick(&mut app, &ctx);
        assert!(waiting(&app.ui.dialogs[0].fields));
        let (rgb, tx) = asked.lock().unwrap().remove(0);
        assert_eq!(rgb, [255, 0, 0], "opened once, on the current colour");
        tx.send(Some([0, 128, 255])).unwrap();
        tick(&mut app, &ctx);
        assert!(app.ui.dialogs.is_empty());
        let c = app.session.tools.foreground;
        assert_eq!([c[0], c[1], c[2]].map(|v| (v * 255.0).round() as u8), [0, 128, 255]);

        // Cancel changes nothing; a window that never opened leaves the app's own picker.
        crate::color_picker_ui::open(&mut app, "foreground");
        tick(&mut app, &ctx);
        let (_, tx) = asked.lock().unwrap().remove(0);
        tx.send(None).unwrap();
        tick(&mut app, &ctx);
        assert!(app.ui.dialogs.is_empty() && app.session.tools.foreground == c);
        crate::color_picker_ui::open(&mut app, "foreground");
        tick(&mut app, &ctx);
        asked.lock().unwrap().clear();
        tick(&mut app, &ctx);
        tick(&mut app, &ctx);
        assert!(!waiting(&app.ui.dialogs[0].fields) && asked.lock().unwrap().is_empty());
    }
}
