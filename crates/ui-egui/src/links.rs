//! Opening a web page from the app. IbnKabed build: the links to the first maker's website,
//! Discord and GitHub are gone from the Help menu, the start screen and the About window.

use serde_json::{Value, json};

use crate::PhotalApp;

/// The support page, told the program, its version, the system and the language: nothing about the person or their work.
pub(crate) fn support() -> String {
    let system = if cfg!(target_os = "macos") { "mac" } else { std::env::consts::OS };
    let lang = if crate::i18n::current().code() == "ar" { "ar" } else { "en" };
    format!("https://ibnkabed-support.pages.dev/?app=photal&v={}&os={system}&lang={lang}", photal_engine::build_info::VERSION)
}

/// Open `url` in the system browser (a new tab on the web) and note it in the status bar. Prefers
/// the platform `open_url` service (reliable on Windows/macOS/Linux); falls back to `ctx.open_url`.
pub fn open(app: &mut PhotalApp, ctx: &egui::Context, url: &str) -> Value {
    let opened = app.services.open_url.as_ref().map(|f| f(url).is_ok()).unwrap_or(false);
    if !opened {
        ctx.open_url(egui::OpenUrl::new_tab(url));
    }
    let template = "Opened {url}";
    app.ui.status = crate::i18n::fmt(tl!(template), &[("url", url)]);
    json!({"url": url})
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_page_opens_through_the_platform_service() {
        // Issue #14: the `open_url` service, not the unreliable `ctx.open_url`.
        use std::sync::{Arc, Mutex};
        let opened: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
        let rec = opened.clone();
        let services = crate::Services {
            open_url: Some(Box::new(move |u: &str| {
                rec.lock().unwrap().push(u.to_string());
                Ok(())
            })),
            ..Default::default()
        };
        let mut app = PhotalApp::new(photal_engine::Session::new(), services);
        let url = "https://example.com/page";
        assert_eq!(open(&mut app, &egui::Context::default(), url)["url"], url);
        assert_eq!(opened.lock().unwrap().as_slice(), [url]);
        assert_eq!(app.ui.status, format!("Opened {url}"));
    }

    #[test]
    fn the_help_menu_holds_only_our_own_items() {
        let app = PhotalApp::new(photal_engine::Session::new(), Default::default());
        let help: Vec<String> = crate::menus::menu_items(&app).into_iter().filter(|i| i.path == ["Help"]).map(|i| i.id).collect();
        assert_eq!(help, ["help.reportIssue", "help.checkForUpdates", "---", "help.systemInfo", "help.support", "help.about"]);
    }

    #[test]
    fn support_says_the_program_version_system_and_language_only() {
        let url = support();
        let (page, asked) = url.split_once('?').unwrap();
        assert_eq!(page, "https://ibnkabed-support.pages.dev/");
        let keys: Vec<&str> = asked.split('&').filter_map(|p| p.split('=').next()).collect();
        assert_eq!(keys, ["app", "v", "os", "lang"]);
        assert!(asked.starts_with("app=photal&v="));
    }
}
