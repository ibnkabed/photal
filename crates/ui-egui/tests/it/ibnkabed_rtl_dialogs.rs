//! IbnKabed build: a dialog holding a grid opened in the Arabic window, took its
//! input and was never drawn, because egui's grid is laid out left to right only.

use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use photal_ui_egui::{PhotalApp, i18n, menus, theme::ThemeKind};
use serde_json::json;

#[test]
fn every_dialog_with_a_grid_is_drawn_inside_the_arabic_window() {
    for id in [
        "ai.expand",
        "ai.upscale",
        "layer.duplicate",
        "view.newGuide",
        "view.newGuideLayout",
        "filter.other.custom",
        "file.fileInfo",
        "edit.preferences.interface",
        "edit.preferences.tools",
    ] {
        let mut h: Harness<'static, PhotalApp> = Harness::builder().with_size(vec2(1440.0, 900.0)).build_eframe(|cc| {
            PhotalApp::setup_context(&cc.egui_ctx, ThemeKind::Pro);
            let mut app = PhotalApp::new(
                photal_engine::Session::new(),
                photal_ui_egui::Services { ai_request: Some(Box::new(|_, _| Ok(std::sync::mpsc::channel().1))), ..Default::default() },
            );
            app.run("file.new", json!({"width": 80, "height": 60})).unwrap();
            app.run("select.all", json!({})).unwrap();
            app.session.prefs.edit(|p| p.interface.language = "ar".into());
            app
        });
        h.run_steps(4);
        let ctx = h.ctx.clone();
        menus::invoke(h.state_mut(), &ctx, id, json!({})).unwrap();
        h.run_steps(8);
        let arabic = i18n::Lang::all().into_iter().find(|l| l.code() == "ar").unwrap();
        let cancel = i18n::tr(arabic, "Cancel");
        let shown = h.query_all_by_label(cancel).map(|n| n.rect()).any(|r| r.is_finite() && ctx.content_rect().contains_rect(r));
        assert!(shown, "{id}: its Cancel button is not inside the window");
    }
}
