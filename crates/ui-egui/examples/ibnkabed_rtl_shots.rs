//! IbnKabed build: offscreen screenshots of the Arabic (right-to-left) interface, to check the
//! mirrored layout without opening a window.
//!
//! ```powershell
//! cargo run --release -p photal-ui-egui --example ibnkabed_rtl_shots -- <out dir> [lang]
//! ```
//!
//! Writes `shell.png` (the window with a document), `menu-file.png` (File open),
//! `menu-sub.png` (a submenu open), `dialog.png` (Image Size) and `panel-menu.png`.

use egui::{Event, PointerButton, Pos2, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use photal_ui_egui::{PhotalApp, i18n, menus, theme::ThemeKind};
use serde_json::json;

type H = Harness<'static, PhotalApp>;

fn save(h: &mut H, dir: &std::path::Path, name: &str) {
    match h.render() {
        Ok(img) => {
            let path = dir.join(format!("{name}.png"));
            if let Err(e) = img.save(&path) {
                eprintln!("{name}: {e}");
            } else {
                println!("wrote {}", path.display());
            }
        }
        Err(e) => eprintln!("{name}: render failed: {e}"),
    }
}

fn click(h: &mut H, at: Pos2) {
    h.event(Event::PointerMoved(at));
    h.run_steps(2);
    for pressed in [true, false] {
        h.event(Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE });
        h.run_steps(1);
    }
    h.run_steps(3);
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let dir = std::path::PathBuf::from(args.first().cloned().unwrap_or_else(|| "rtl-shots".into()));
    let lang_code = args.get(1).cloned().unwrap_or_else(|| "ar".into());
    let _ = std::fs::create_dir_all(&dir);
    let mut h: H = Harness::builder().with_step_dt(1.0 / 60.0).with_size(vec2(1440.0, 900.0)).wgpu().build_eframe(move |cc| {
        PhotalApp::setup_context(&cc.egui_ctx, ThemeKind::Pro);
        let mut app = PhotalApp::new(
            photal_engine::Session::new(),
            photal_ui_egui::Services {
                ai_request: Some(Box::new(|_, _| Ok(std::sync::mpsc::channel().1))),
                template: Some(std::sync::Arc::new(|_: &str, _: &str| Err("only looked at".to_string()))),
                ..Default::default()
            },
        );
        let _ = app.run("file.new", json!({"width": 800, "height": 600}));
        app
    });
    h.run_steps(3);
    let ctx = h.ctx.clone();
    h.state_mut().set_theme(&ctx, ThemeKind::Pro);
    h.ctx.all_styles_mut(|style| style.animation_time = 0.0);
    h.state_mut().session.prefs.edit(|p| p.interface.language = lang_code.clone());
    h.run_steps(6);
    let lang = i18n::Lang::all().into_iter().find(|l| l.code() == lang_code).unwrap_or_else(i18n::current);
    let tr = |s: &str| i18n::tr(lang, s).to_string();
    save(&mut h, &dir, "shell");

    // Where the program says whose it is: the Help menu, About and the start screen.
    // `<dir> <lang> identity` draws these three alone.
    let help = h.query_all_by_label_contains(&tr("Help")).map(|n| n.rect()).find(|r| r.top() < 32.0).map(|r| r.center());
    if let Some(at) = help {
        click(&mut h, at);
        save(&mut h, &dir, "menu-help");
        h.event(Event::Key { key: egui::Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE });
        h.run_steps(3);
    }
    h.state_mut().ui.open_dialog(photal_ui_egui::state::DialogKind::About, serde_json::Map::new());
    h.run_steps(6);
    save(&mut h, &dir, "about");
    h.event(Event::Key { key: egui::Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE });
    h.run_steps(3);
    h.state_mut().ui.chrome.home = Some(1);
    h.run_steps(6);
    save(&mut h, &dir, "start");
    h.state_mut().ui.chrome.home = None;
    h.run_steps(3);
    if args.get(2).is_some_and(|only| only == "identity") {
        return;
    }

    // File menu, then a submenu (Open Recent is empty; use Image › Mode).
    let file = h.query_all_by_label_contains(&tr("File")).map(|n| n.rect()).find(|r| r.top() < 32.0).map(|r| r.center());
    if let Some(at) = file {
        click(&mut h, at);
        save(&mut h, &dir, "menu-file");
        h.event(Event::Key { key: egui::Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE });
        h.run_steps(3);
    } else {
        eprintln!("File menu title not found");
    }
    // Edit menu (IbnKabed build: Fill from Surroundings (AI) at its end).
    let edit = h.query_all_by_label_contains(&tr("Edit")).map(|n| n.rect()).find(|r| r.top() < 32.0).map(|r| r.center());
    if let Some(at) = edit {
        click(&mut h, at);
        save(&mut h, &dir, "menu-edit");
        h.event(Event::Key { key: egui::Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE });
        h.run_steps(3);
    }
    let image = h.query_all_by_label_contains(&tr("Image")).map(|n| n.rect()).find(|r| r.top() < 32.0).map(|r| r.center());
    if let Some(at) = image {
        click(&mut h, at);
        let mode = h.query_all_by_label_contains(&tr("Mode")).map(|n| n.rect()).find(|r| r.top() > 32.0).map(|r| r.center());
        if let Some(m) = mode {
            h.event(Event::PointerMoved(m));
            h.run_steps(8);
        }
        save(&mut h, &dir, "menu-sub");
        h.event(Event::Key { key: egui::Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE });
        h.event(Event::Key { key: egui::Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE });
        h.run_steps(3);
    }

    // A dialog: Image Size.
    let ctx = h.ctx.clone();
    if let Err(e) = menus::invoke(h.state_mut(), &ctx, "image.imageSize", json!({})) {
        eprintln!("image.imageSize: {e}");
    }
    h.run_steps(6);
    save(&mut h, &dir, "dialog");

    // Every kind of dialog that holds a grid (IbnKabed build, 2026-12-30: egui's own grid drew nothing in Arabic).
    let _ = h.state_mut().run("select.all", json!({}));
    for id in [
        "ai.fill",
        "ai.upscale",
        "layer.duplicate",
        "view.newGuide",
        "view.newGuideLayout",
        "filter.other.custom",
        "file.fileInfo",
        "file.export.saveForWebLegacy",
        "file.export.layersToFiles",
        "file.automate.batch",
        "edit.preferences.interface",
        "edit.preferences.performance",
        "edit.preferences.tools",
        "edit.preferences.scratchDisks",
        "edit.keyboardShortcuts",
    ] {
        h.event(Event::Key { key: egui::Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE });
        h.run_steps(4);
        if let Err(e) = menus::invoke(h.state_mut(), &ctx, id, json!({})) {
            eprintln!("{id}: {e}");
        }
        h.run_steps(8);
        save(&mut h, &dir, &format!("grid-{}", id.replace('.', "-")));
    }

    let escape = |h: &mut H| {
        h.event(Event::Key { key: egui::Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE });
        h.run_steps(4);
    };
    escape(&mut h);
    // File > New from Template, then Export As with SVG chosen.
    for (name, id, params) in [("new-template", "file.newFromTemplate", json!({})), ("new-export", "file.export.exportAs", json!({}))] {
        if let Err(e) = menus::invoke(h.state_mut(), &ctx, id, params) {
            eprintln!("{id}: {e}");
        }
        if let Some(d) = h.state_mut().ui.dialogs.last_mut().filter(|_| name == "new-export") {
            d.fields.insert("format".into(), json!("svg"));
        }
        for _ in 0..20 {
            std::thread::sleep(std::time::Duration::from_millis(100));
            h.run_steps(2);
        }
        save(&mut h, &dir, name);
        escape(&mut h);
    }
    // An icon and a texture out of the Libraries panel.
    let (red, blue) = (json!({"color": "#c0392b"}), json!({}));
    for (library, item, more) in [("Phosphor", "phosphor:envelope-duotone", red), ("Textures", "wood-light", blue)] {
        let mut p = json!({"library": library, "item": item, "kind": if library == "Textures" { "picture" } else { "icon" }});
        if let (Some(p), Some(more)) = (p.as_object_mut(), more.as_object()) {
            p.extend(more.clone());
        }
        if let Err(e) = h.state_mut().run("library.place", p) {
            eprintln!("library.place {item}: {e}");
        }
        h.run_steps(6);
        save(&mut h, &dir, &format!("new-place-{library}"));
    }
    // A document with a video layer asks what a PSD keeps of it.
    if let Err(e) = h.state_mut().run("layer.videoLayers.newBlankVideoLayer", json!({})) {
        eprintln!("video layer: {e}");
    }
    let film = dir.join("film.psd").to_string_lossy().into_owned();
    if let Err(e) = photal_ui_egui::psd_video_ui::park(h.state_mut(), film, false, "file.saveAs") {
        eprintln!("park: {e}");
    }
    for _ in 0..10 {
        std::thread::sleep(std::time::Duration::from_millis(100));
        h.run_steps(2);
    }
    save(&mut h, &dir, "new-psd-video");
}
