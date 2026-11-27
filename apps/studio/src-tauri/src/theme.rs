//! Window theme and background colour, so the window opens in the UI's
//! colours (no white flash): `settings.theme`, or the OS appearance.

use kaer_store::config::Theme;
use std::process::Command;
use tauri::window::Color;

/// `--bg-app` in light mode (apps/studio/src/styles/tokens.css).
pub const LIGHT_BG: Color = Color(0xff, 0xff, 0xff, 0xff);
/// `--bg-app` in dark mode.
pub const DARK_BG: Color = Color(0x14, 0x14, 0x14, 0xff);

/// True when the window should open dark.
pub fn is_dark(theme: Theme) -> bool {
    match theme {
        Theme::Dark => true,
        Theme::Light => false,
        Theme::System => os_prefers_dark(),
    }
}

/// The background colour for a light or dark window.
pub fn background(dark: bool) -> Color {
    if dark {
        DARK_BG
    } else {
        LIGHT_BG
    }
}

/// The native window theme: pinned for an explicit setting, `None` (follow
/// the OS) for "system".
pub fn window_theme(theme: Theme) -> Option<tauri::Theme> {
    match theme {
        Theme::Dark => Some(tauri::Theme::Dark),
        Theme::Light => Some(tauri::Theme::Light),
        Theme::System => None,
    }
}

/// The OS appearance before any window exists (one short system query).
/// Unknown -> light, like a browser's `prefers-color-scheme` default.
pub fn os_prefers_dark() -> bool {
    if cfg!(target_os = "macos") {
        // Prints "Dark" in dark mode; the key is absent (non-zero exit) in light mode.
        return output("defaults", &["read", "-g", "AppleInterfaceStyle"]).is_some_and(|s| s.trim().eq_ignore_ascii_case("dark"));
    }
    if cfg!(windows) {
        let key = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Themes\Personalize";
        return output("reg", &["query", key, "/v", "AppsUseLightTheme"]).is_some_and(|s| s.contains("0x0"));
    }
    output("gsettings", &["get", "org.gnome.desktop.interface", "color-scheme"]).is_some_and(|s| s.contains("dark"))
}

fn output(cmd: &str, args: &[&str]) -> Option<String> {
    let out = Command::new(cmd).args(args).output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn explicit_theme_wins() {
        assert!(is_dark(Theme::Dark));
        assert!(!is_dark(Theme::Light));
        assert_eq!(background(true), DARK_BG);
        assert_eq!(background(false), LIGHT_BG);
        assert_eq!(window_theme(Theme::System), None);
        assert_eq!(window_theme(Theme::Dark), Some(tauri::Theme::Dark));
    }

    #[test]
    fn system_query_does_not_fail() {
        // Whatever the machine's appearance, the query answers without panicking.
        let _ = is_dark(Theme::System);
    }
}
