//! Hands a steam:// URL to the operating system, which forwards it to Steam (starting Steam
//! first if it isn't running).

use std::process::Stdio;
use std::time::Duration;

/// Runs a command; true if it finished successfully, or is still running after `timeout`
/// (some handlers stay alive until the target app is up).
async fn run(cmd: &str, args: &[&str], timeout: Duration) -> bool {
    let mut c = tokio::process::Command::new(cmd);
    c.args(args).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    #[cfg(windows)]
    {
        c.creation_flags(0x08000000); // CREATE_NO_WINDOW
    }
    let Ok(mut child) = c.spawn() else { return false };
    match tokio::time::timeout(timeout, child.wait()).await {
        Ok(Ok(status)) => status.success(),
        Ok(Err(_)) => false,
        Err(_) => true, // still running: leave it be
    }
}

fn commands_for(url: &str) -> Vec<(&'static str, Vec<&str>)> {
    if cfg!(windows) {
        vec![("rundll32.exe", vec!["url.dll,FileProtocolHandler", url]), ("explorer.exe", vec![url])]
    } else if cfg!(target_os = "macos") {
        vec![("open", vec![url])]
    } else {
        vec![
            ("xdg-open", vec![url]),
            ("gio", vec!["open", url]),
            ("flatpak-spawn", vec!["--host", "xdg-open", url]),
            ("steam", vec![url]),
        ]
    }
}

/// True if some launcher accepted the URL.
pub async fn open_steam_url(url: &str) -> bool {
    if std::env::var_os("STEAMBUTTONS_DRY_RUN").is_some() {
        println!("[dry-run] open {url}");
        return true;
    }
    for (cmd, args) in commands_for(url) {
        if run(cmd, &args, Duration::from_millis(4000)).await {
            return true;
        }
    }
    false
}
