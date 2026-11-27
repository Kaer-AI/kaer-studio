//! The macOS menu bar. The Edit menu's native items are what make copy/paste
//! and undo work in a macOS webview; app-specific items dispatch by id.

use crate::window::{self, MAIN};
use tauri::menu::{AboutMetadataBuilder, Menu, MenuEvent, MenuItemBuilder, SubmenuBuilder};
use tauri::{AppHandle, Manager, Runtime};
use tauri_plugin_opener::OpenerExt;

/// Project home page (Help > Documentation).
pub const DOCS_URL: &str = "https://github.com/kaer-ai/kaer-studio";
/// Issue tracker (Help > Report an Issue).
pub const ISSUES_URL: &str = "https://github.com/kaer-ai/kaer-studio/issues";

/// Menu item ids handled by [`handle`].
pub mod ids {
    /// App > Settings… (Cmd+,).
    pub const SETTINGS: &str = "settings";
    /// View > Reload (Cmd+R).
    pub const RELOAD: &str = "reload";
    /// View > Developer Tools (debug builds).
    pub const DEVTOOLS: &str = "devtools";
    /// Help > Documentation.
    pub const DOCS: &str = "docs";
    /// Help > Report an Issue.
    pub const ISSUES: &str = "issues";
}

/// JavaScript run in the window for Settings….
pub const SETTINGS_JS: &str = "location.hash = \"#/settings\"";

/// Build the menu bar: App, Edit, View, Window, Help.
pub fn build<R: Runtime>(app: &AppHandle<R>) -> tauri::Result<Menu<R>> {
    let info = app.package_info();
    let about = AboutMetadataBuilder::new()
        .name(Some("Kaer Studio"))
        .version(Some(info.version.to_string()))
        .copyright(Some("© Kaer Studio contributors"))
        .license(Some("MIT OR Apache-2.0"))
        .website(Some(DOCS_URL))
        .website_label(Some("github.com/kaer-ai/kaer-studio"))
        .build();
    let settings = MenuItemBuilder::with_id(ids::SETTINGS, "Settings…").accelerator("CmdOrCtrl+,").build(app)?;
    let app_menu = SubmenuBuilder::new(app, "Kaer Studio")
        .about_with_text("About Kaer Studio", Some(about))
        .separator()
        .item(&settings)
        .separator()
        .services()
        .separator()
        .hide_with_text("Hide Kaer Studio")
        .hide_others()
        .show_all()
        .separator()
        .quit_with_text("Quit Kaer Studio")
        .build()?;
    let edit = SubmenuBuilder::new(app, "Edit")
        .undo()
        .redo()
        .separator()
        .cut()
        .copy()
        .paste()
        .select_all()
        .build()?;
    let reload = MenuItemBuilder::with_id(ids::RELOAD, "Reload").accelerator("CmdOrCtrl+R").build(app)?;
    let mut view = SubmenuBuilder::new(app, "View").item(&reload).separator().fullscreen_with_text("Toggle Full Screen");
    if cfg!(debug_assertions) {
        let devtools = MenuItemBuilder::with_id(ids::DEVTOOLS, "Developer Tools").accelerator("Alt+CmdOrCtrl+I").build(app)?;
        view = view.separator().item(&devtools);
    }
    let view = view.build()?;
    let window_menu = SubmenuBuilder::new(app, "Window").minimize().maximize_with_text("Zoom").separator().bring_all_to_front().build()?;
    let docs = MenuItemBuilder::with_id(ids::DOCS, "Documentation").build(app)?;
    let issues = MenuItemBuilder::with_id(ids::ISSUES, "Report an Issue").build(app)?;
    let help = SubmenuBuilder::new(app, "Help").item(&docs).item(&issues).build()?;
    Menu::with_items(app, &[&app_menu, &edit, &view, &window_menu, &help])
}

/// Handle a click on one of the app's own menu items.
pub fn handle<R: Runtime>(app: &AppHandle<R>, event: MenuEvent) {
    let id = event.id().as_ref();
    match id {
        ids::SETTINGS => {
            if let Some(w) = window::focus_main(app) {
                if let Err(e) = w.eval(SETTINGS_JS) {
                    tracing::warn!(error = %e, "could not open settings");
                }
            }
        }
        ids::RELOAD => {
            if let Some(w) = app.get_webview_window(MAIN) {
                if let Err(e) = w.reload() {
                    tracing::warn!(error = %e, "reload failed");
                }
            }
        }
        ids::DEVTOOLS => open_devtools(app),
        ids::DOCS => open_url(app, DOCS_URL),
        ids::ISSUES => open_url(app, ISSUES_URL),
        _ => {}
    }
}

#[cfg(debug_assertions)]
fn open_devtools<R: Runtime>(app: &AppHandle<R>) {
    if let Some(w) = app.get_webview_window(MAIN) {
        w.open_devtools();
    }
}

#[cfg(not(debug_assertions))]
fn open_devtools<R: Runtime>(_app: &AppHandle<R>) {}

/// Open `url` in the person's default browser or mail client.
pub fn open_url<R: Runtime>(app: &AppHandle<R>, url: &str) {
    if let Err(e) = app.opener().open_url(url, None::<&str>) {
        tracing::warn!(error = %e, url, "could not open link");
    }
}
