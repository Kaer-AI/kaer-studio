//! The main studio window: created in code (tauri.conf.json has no windows),
//! hidden until the page has loaded, guarded so it never leaves the studio
//! origin.

use crate::backend::Backend;
use crate::menu;
use crate::nav::{self, Allowlist, Nav, SignIn};
use crate::theme;
use kaer_store::config::Theme;
use std::sync::Arc;
use std::time::Duration;
use tauri::webview::{NewWindowResponse, PageLoadEvent};
use tauri::{AppHandle, Manager, Runtime, Url, WebviewUrl, WebviewWindow, WebviewWindowBuilder};

/// The main window's label (capabilities/main.json grants it).
pub const MAIN: &str = "main";
/// Window title.
pub const TITLE: &str = "Kaer Studio";
/// Preferred size, logical px.
pub const SIZE: (f64, f64) = (1440.0, 900.0);
/// Minimum size, logical px.
pub const MIN_SIZE: (f64, f64) = (1024.0, 640.0);
/// Show the window anyway if the page has not finished loading by then
/// (e.g. the dev server is down), so the person sees the error page.
const SHOW_FALLBACK: Duration = Duration::from_secs(5);
/// Share of the screen's work area the window may cover at most.
const MAX_SCREEN_SHARE: f64 = 0.94;

/// The URL the window opens for the server on `port`: its `/auth` (release)
/// or the Vite dev server with `?server&code` (dev builds).
pub fn start_url(dev: Option<&Url>, port: u16, sign_in: &SignIn) -> Url {
    match dev {
        Some(dev) => nav::dev_url(dev, port, sign_in),
        None => nav::release_url(port, sign_in),
    }
}

/// Window and minimum size that fit a work area of `work` logical px:
/// the preferred size, shrunk to the screen (never below what the screen allows).
pub fn fit_size(work: Option<(f64, f64)>) -> ((f64, f64), (f64, f64)) {
    let Some((w, h)) = work.filter(|(w, h)| *w > 0.0 && *h > 0.0) else {
        return (SIZE, MIN_SIZE);
    };
    let (max_w, max_h) = (w * MAX_SCREEN_SHARE, h * MAX_SCREEN_SHARE);
    let min = (MIN_SIZE.0.min(w), MIN_SIZE.1.min(h));
    let size = (SIZE.0.min(max_w).max(min.0), SIZE.1.min(max_h).max(min.1));
    (size, min)
}

/// The Vite dev server the window loads in dev builds (`None` in release).
fn dev_server<R: Runtime>(app: &AppHandle<R>) -> Option<Url> {
    tauri::is_dev().then(|| app.config().build.dev_url.clone().unwrap_or_else(nav::default_dev_url))
}

/// The origins the window may show now: the backend's current server (it
/// changes when the window moves to another one), plus the dev server.
fn allowlist(backend: &Backend, dev: Option<&Url>) -> Option<Allowlist> {
    backend.port().map(|port| Allowlist::new(port, dev))
}

/// Create the main window (hidden until loaded) against `backend`, signed in
/// as the person with a fresh one-time launch code. Blocks while an attached
/// server trades its launch key for the code: call from the main thread.
pub fn create<R: Runtime>(app: &AppHandle<R>, backend: &Arc<Backend>, theme: Theme) -> anyhow::Result<WebviewWindow<R>> {
    let dev = dev_server(app);
    let (port, sign_in) = tauri::async_runtime::block_on(backend.sign_in())?;
    let url = start_url(dev.as_ref(), port, &sign_in);
    let dark = theme::is_dark(theme);
    let ((width, height), (min_w, min_h)) = fit_size(work_area(app));
    tracing::info!(dev = dev.is_some(), port, dark, "opening the studio window");

    let nav_app = app.clone();
    let nav_backend = backend.clone();
    let nav_dev = dev.clone();
    let popup_app = app.clone();
    let popup_backend = backend.clone();
    let builder = WebviewWindowBuilder::new(app, MAIN, WebviewUrl::External(url))
        .title(TITLE)
        .inner_size(width, height)
        .min_inner_size(min_w, min_h)
        .center()
        .visible(false)
        .focused(true)
        .accept_first_mouse(true)
        .theme(theme::window_theme(theme))
        .background_color(theme::background(dark))
        .on_navigation(move |url| on_navigation(&nav_app, allowlist(&nav_backend, nav_dev.as_ref()), url))
        .on_new_window(move |url, _features| {
            let nav = allowlist(&popup_backend, dev.as_ref()).map_or(Nav::Block, |allow| allow.classify_new_window(&url));
            if nav == Nav::External {
                menu::open_url(&popup_app, url.as_str());
            } else {
                tracing::debug!(%url, "blocked a new window");
            }
            NewWindowResponse::Deny
        })
        .on_page_load(|window, payload| {
            if payload.event() == PageLoadEvent::Finished {
                reveal(&window);
            }
        });
    #[cfg(target_os = "macos")]
    let builder = builder.title_bar_style(tauri::TitleBarStyle::Overlay).hidden_title(true);
    let window = builder.build()?;
    show_later(window.clone());
    Ok(window)
}

/// The primary screen's work area in logical px, when known.
fn work_area<R: Runtime>(app: &AppHandle<R>) -> Option<(f64, f64)> {
    let monitor = app.primary_monitor().ok().flatten()?;
    let scale = monitor.scale_factor().max(0.1);
    let size = monitor.work_area().size;
    Some((f64::from(size.width) / scale, f64::from(size.height) / scale))
}

/// Keep the webview on the studio origin; external links go to the browser.
/// Without a backend (shut down) nothing loads.
fn on_navigation<R: Runtime>(app: &AppHandle<R>, allow: Option<Allowlist>, url: &Url) -> bool {
    match allow.map_or(Nav::Block, |allow| allow.classify(url)) {
        Nav::Allow => true,
        Nav::External => {
            menu::open_url(app, url.as_str());
            false
        }
        Nav::Block => {
            tracing::warn!(%url, "blocked a navigation away from the studio");
            false
        }
    }
}

/// Show and focus a window (idempotent).
fn reveal<R: Runtime>(window: &WebviewWindow<R>) {
    if !window.is_visible().unwrap_or(false) {
        let _ = window.show();
        let _ = window.set_focus();
    }
}

fn show_later<R: Runtime>(window: WebviewWindow<R>) {
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(SHOW_FALLBACK).await;
        if !window.is_visible().unwrap_or(true) {
            tracing::warn!("page still loading; showing the window anyway");
            reveal(&window);
        }
    });
}

/// Load the studio again in the main window from the server on `port`,
/// signed in with `sign_in` (after the backend moved to another server).
pub fn reload_signed_in<R: Runtime>(app: &AppHandle<R>, port: u16, sign_in: &SignIn) {
    let Some(window) = app.get_webview_window(MAIN) else { return };
    tracing::info!(port, "reloading the studio window on its new server");
    if let Err(e) = window.navigate(start_url(dev_server(app).as_ref(), port, sign_in)) {
        tracing::warn!(error = %e, "could not reload the studio window");
    }
}

/// Bring the main window forward (second launch, dock click, menu). Returns it.
pub fn focus_main<R: Runtime>(app: &AppHandle<R>) -> Option<WebviewWindow<R>> {
    let window = app.get_webview_window(MAIN)?;
    if window.is_minimized().unwrap_or(false) {
        let _ = window.unminimize();
    }
    let _ = window.show();
    let _ = window.set_focus();
    Some(window)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn start_url_is_the_servers_auth_or_the_dev_server() {
        let code = SignIn::code("c0de");
        assert_eq!(start_url(None, 4777, &code).as_str(), "http://127.0.0.1:4777/auth?code=c0de&next=%2F");
        let dev = nav::default_dev_url();
        assert_eq!(start_url(Some(&dev), 4777, &code).as_str(), "http://localhost:1420/?server=http%3A%2F%2Flocalhost%3A4777&code=c0de");
    }

    #[test]
    fn fits_preferred_size_on_large_screens() {
        assert_eq!(fit_size(Some((2560.0, 1415.0))), (SIZE, MIN_SIZE));
        assert_eq!(fit_size(None), (SIZE, MIN_SIZE));
        assert_eq!(fit_size(Some((0.0, 0.0))), (SIZE, MIN_SIZE));
    }

    #[test]
    fn shrinks_to_small_screens_but_keeps_the_minimum() {
        let ((w, h), min) = fit_size(Some((1280.0, 775.0)));
        assert!(w <= 1280.0 * MAX_SCREEN_SHARE + 0.001 && w >= MIN_SIZE.0, "{w}");
        assert!(h <= 775.0 * MAX_SCREEN_SHARE + 0.001 && h >= MIN_SIZE.1, "{h}");
        assert_eq!(min, MIN_SIZE);
        // A screen smaller than the minimum lowers the minimum to the screen.
        let ((w, h), (mw, mh)) = fit_size(Some((900.0, 600.0)));
        assert_eq!((mw, mh), (900.0, 600.0));
        assert_eq!((w, h), (900.0, 600.0));
    }
}
