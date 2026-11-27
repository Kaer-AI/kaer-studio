//! Kaer Studio desktop shell (Tauri 2).
//!
//! The app runs the engine and kaer-server in-process and the window loads the
//! UI from that server, so the UI, media URLs and the event WebSocket are
//! same-origin and authenticated by the `kaer_session_<port>` cookie:
//!
//! - release: `http://127.0.0.1:PORT/auth?code=CODE&next=/` with a fresh
//!   one-time launch code (the server sets the cookie and redirects to the
//!   embedded UI, feature `bundle-ui`);
//! - dev (`tauri dev`): the Vite dev server `http://localhost:1420/?server=…&code=…`
//!   (the UI redeems the code at the server's `/auth` and drops it).
//!
//! When a live server already runs for the workspace (`kaer_server::find_live`)
//! the window opens against it instead of starting a second engine, signed in
//! with a one-time code this process trades for that server's launch key (in
//! the per-user config dir) at its `POST /auth/code`. When that server's
//! process exits, the window moves to the workspace's next live server, or the
//! app runs the engine itself, and reloads signed in ([`backend::watch`]).
//! Neither the bearer token nor the launch key ever goes into a window URL:
//! the token would make the window a script, not the person. A second launch
//! focuses the existing window (single instance).

pub mod backend;
pub mod dialog;
pub mod logging;
pub mod menu;
pub mod nav;
pub mod theme;
pub mod window;

use backend::{Backend, Prefs};
use std::sync::Arc;
use tauri::{App, AppHandle, Manager, RunEvent, Runtime};

/// Title of the dialog shown when the app cannot start.
const STARTUP_FAILED: &str = "Kaer Studio could not start";

/// Run the app: logging, plugins, engine + server, window, event loop.
pub fn run() {
    let log_file = logging::init();
    tracing::info!(version = env!("CARGO_PKG_VERSION"), log = ?log_file, "Kaer Studio starting");

    let built = tauri::Builder::default()
        // First, so a second launch exits before it opens anything.
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            tracing::info!("second launch: focusing the open window");
            let _ = window::focus_main(app);
        }))
        .plugin(tauri_plugin_opener::init())
        .on_menu_event(menu::handle)
        .setup(|app| setup(app).map_err(Into::into))
        .build(tauri::generate_context!());
    match built {
        Ok(app) => app.run(on_run_event),
        Err(e) => {
            dialog::error(STARTUP_FAILED, &e.to_string());
            std::process::exit(1);
        }
    }
}

/// Start (or attach to) the backend, install the menu, open the window.
/// Failures show a native dialog and exit; it never returns Err.
fn setup<R: Runtime>(app: &mut App<R>) -> anyhow::Result<()> {
    let prefs = Prefs::load();
    let backend = match Backend::start(&prefs) {
        Ok(b) => Arc::new(b),
        Err(e) => {
            dialog::error(STARTUP_FAILED, &format!("{e:#}"));
            std::process::exit(1);
        }
    };
    app.manage(backend.clone());
    // An Err from the setup hook panics inside the event loop in Tauri 2 (it
    // never reaches `Builder::build`), so report it here and exit cleanly.
    if let Err(e) = open_ui(app.handle(), &backend, &prefs) {
        backend.shutdown();
        dialog::error(STARTUP_FAILED, &format!("{e:#}"));
        std::process::exit(1);
    }
    let handle = app.handle().clone();
    backend::watch(backend, move |port, sign_in| window::reload_signed_in(&handle, port, &sign_in));
    Ok(())
}

fn open_ui<R: Runtime>(app: &AppHandle<R>, backend: &Arc<Backend>, prefs: &Prefs) -> anyhow::Result<()> {
    if cfg!(target_os = "macos") {
        app.set_menu(menu::build(app)?)?;
    }
    window::create(app, backend, prefs.theme)?;
    Ok(())
}

/// Event loop hook: stop the server and engine on exit; re-show the window on
/// a dock click (macOS).
fn on_run_event<R: Runtime>(app: &AppHandle<R>, event: RunEvent) {
    match event {
        RunEvent::ExitRequested { .. } | RunEvent::Exit => {
            if let Some(backend) = app.try_state::<Arc<Backend>>() {
                backend.shutdown();
            }
        }
        #[cfg(target_os = "macos")]
        RunEvent::Reopen { .. } => {
            let _ = window::focus_main(app);
        }
        _ => {}
    }
}
