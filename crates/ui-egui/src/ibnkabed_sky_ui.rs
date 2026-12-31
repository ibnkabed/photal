//! IbnKabed build: the dialog of Edit › Sky Replacement
//! (`photal_engine::ibnkabed_sky_cmds`): the sky, its picture and its settings.

use serde_json::{Map, Value, json};

use crate::PhotalApp;
use crate::state::DialogKind;

pub(crate) const CMD: &str = "edit.skyReplacement";
/// The kinds of picture the Browse… button offers.
const PICTURES: [&str; 11] = ["png", "jpg", "jpeg", "webp", "tif", "tiff", "psd", "heic", "jxl", "bmp", "exr"];

/// Opens the dialog for a parameterless Sky Replacement; anything else is not handled here.
pub fn menu(app: &mut PhotalApp, id: &str, params: &Value) -> Option<Result<Value, String>> {
    if id != CMD || params.as_object().is_some_and(|m| m.keys().any(|k| !k.starts_with("__"))) {
        return None;
    }
    if let Some(spec) = photal_engine::command_specs().iter().find(|s| s.id == id)
        && let Err(why) = (spec.enabled)(&app.session)
    {
        return Some(Err(why));
    }
    let mut f = Map::new();
    f.insert("__command".into(), json!(CMD));
    f.insert("__form".into(), json!(true));
    f.insert("__label".into(), json!("Sky Replacement…"));
    f.insert("__choices".into(), json!({"sky": ["blue", "sunset", "dusk", "overcast", "picture"]}));
    f.insert(
        "__order".into(),
        json!(["sky", "path", "scale", "flip", "shiftEdge", "fadeEdge", "brightness", "temperature", "foregroundLighting", "colorAdjustment"]),
    );
    f.insert(
        "__labels".into(),
        json!({
            "sky": tl!("Sky"),
            "blue": tl!("Blue Sky"),
            "sunset": tl!("Sunset"),
            "dusk": tl!("Dusk"),
            "overcast": tl!("Overcast"),
            "picture": tl!("Picture File"),
            "path": tl!("Picture File"),
            "scale": tl!("Scale"),
            "flip": tl!("Flip"),
            "shiftEdge": tl!("Shift Edge"),
            "fadeEdge": tl!("Fade Edge"),
            "brightness": tl!("Brightness"),
            "temperature": tl!("Temperature"),
            "foregroundLighting": tl!("Foreground Lighting"),
            "colorAdjustment": tl!("Color Adjustment"),
        }),
    );
    for (key, value) in [
        ("sky", json!("blue")),
        ("path", json!("")),
        ("scale", json!(100)),
        ("flip", json!(false)),
        ("shiftEdge", json!(0)),
        ("fadeEdge", json!(50)),
        ("brightness", json!(0)),
        ("temperature", json!(0)),
        ("foregroundLighting", json!(50)),
        ("colorAdjustment", json!(50)),
    ] {
        f.insert(key.into(), value);
    }
    Some(Ok(json!({ "dialog": app.ui.open_dialog(DialogKind::Command, f) })))
}

/// Whether `key` of the form `f` is this dialog's picture, which Browse… picks.
pub(crate) fn picks_picture(f: &Map<String, Value>, key: &str) -> bool {
    key == "path" && f.get("__command").and_then(Value::as_str) == Some(CMD)
}

/// Browse…: what the file dialog is asked for.
pub(crate) fn request(app: &PhotalApp) -> crate::file_dialog::FileDialogRequest {
    let initial_dir = crate::file_dialog::last_used_dir(&app.ui.recent_files);
    let extensions = Some(PICTURES.iter().map(|e| (*e).to_string()).collect());
    crate::file_dialog::FileDialogRequest::Open { multiple: false, initial_dir, extensions }
}

/// The picked picture is the sky now.
pub(crate) fn picked(app: &mut PhotalApp, id: u64) {
    if let Some(d) = app.ui.dialog_mut(id) {
        d.fields.insert("sky".into(), json!("picture"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_menu_opens_the_form_and_params_skip_it() {
        let mut app = PhotalApp::new(photal_engine::Session::new(), crate::Services::default());
        assert!(menu(&mut app, CMD, &json!({})).unwrap().is_err(), "no document");
        app.run("file.new", json!({"width": 64, "height": 64})).unwrap();
        let id = menu(&mut app, CMD, &json!({})).unwrap().unwrap()["dialog"].as_u64().unwrap();
        assert!(menu(&mut app, CMD, &json!({"sky": "dusk"})).is_none());
        let f = &app.ui.dialogs.last().unwrap().fields;
        assert!(picks_picture(f, "path") && !picks_picture(f, "sky"));
        picked(&mut app, id);
        assert_eq!(app.ui.dialogs.last().unwrap().fields["sky"], "picture");
        assert!(crate::menus::menu_items(&app).iter().any(|i| i.id == CMD && i.path == ["Edit"]));
    }
}
