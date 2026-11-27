//! A native error dialog for fatal startup errors, shown before (or instead
//! of) the studio window. Uses the platform's own tool so no dialog plugin is
//! needed; falls back to stderr.

use std::process::Command;

/// Show a blocking error dialog with `title` and `message`. Always logs too.
pub fn error(title: &str, message: &str) {
    tracing::error!("{title}: {message}");
    eprintln!("{title}\n{message}");
    let shown = if cfg!(target_os = "macos") {
        let script = format!(
            "display alert \"{}\" message \"{}\" as critical buttons {{\"Quit\"}} default button \"Quit\"",
            applescript_escape(title),
            applescript_escape(message)
        );
        run("osascript", &["-e", &script])
    } else if cfg!(windows) {
        let script = format!(
            "Add-Type -AssemblyName PresentationFramework; [System.Windows.MessageBox]::Show('{}', '{}', 'OK', 'Error') | Out-Null",
            powershell_escape(message),
            powershell_escape(title)
        );
        run("powershell", &["-NoProfile", "-NonInteractive", "-Command", &script])
    } else {
        run("zenity", &["--error", "--title", title, "--text", message]) || run("kdialog", &["--title", title, "--error", message])
    };
    if !shown {
        tracing::warn!("no native dialog available; the error is in the log");
    }
}

fn run(cmd: &str, args: &[&str]) -> bool {
    Command::new(cmd).args(args).status().map(|s| s.success()).unwrap_or(false)
}

/// Escape text for an AppleScript string literal.
pub fn applescript_escape(s: &str) -> String {
    s.replace('\\', "\\\\").replace('"', "\\\"")
}

/// Escape text for a single-quoted PowerShell string.
pub fn powershell_escape(s: &str) -> String {
    s.replace('\'', "''")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escapes_quotes_and_backslashes() {
        assert_eq!(applescript_escape(r#"a "b" \c"#), r#"a \"b\" \\c"#);
        assert_eq!(powershell_escape("it's"), "it''s");
    }
}
