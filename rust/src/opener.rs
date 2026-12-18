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

/// Windows: asks the shell directly (ShellExecuteW, what a double-click uses) instead of starting
/// rundll32.exe or explorer.exe. Antivirus behaviour rules flag unknown programs that launch
/// those helpers, and this is also quicker.
#[cfg(windows)]
mod shell {
    use std::ffi::c_void;
    use std::os::windows::ffi::OsStrExt;

    #[link(name = "shell32")]
    unsafe extern "system" {
        fn ShellExecuteW(hwnd: *mut c_void, op: *const u16, file: *const u16, params: *const u16, dir: *const u16, show: i32) -> isize;
    }
    #[link(name = "ole32")]
    unsafe extern "system" {
        fn CoInitializeEx(reserved: *mut c_void, coinit: u32) -> i32;
        fn CoUninitialize();
    }

    fn wide(s: &str) -> Vec<u16> {
        std::ffi::OsStr::new(s).encode_wide().chain(std::iter::once(0)).collect()
    }

    pub fn open(url: &str) -> bool {
        const COINIT_APARTMENTTHREADED: u32 = 0x2;
        const COINIT_DISABLE_OLE1DDE: u32 = 0x4;
        const SW_SHOWNORMAL: i32 = 1;
        let op = wide("open");
        let file = wide(url);
        // SAFETY: plain Win32 calls with NUL-terminated UTF-16 strings that outlive the calls.
        unsafe {
            let hr = CoInitializeEx(std::ptr::null_mut(), COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE);
            let r = ShellExecuteW(std::ptr::null_mut(), op.as_ptr(), file.as_ptr(), std::ptr::null(), std::ptr::null(), SW_SHOWNORMAL);
            if hr >= 0 {
                CoUninitialize();
            }
            r > 32
        }
    }
}

#[cfg_attr(windows, allow(dead_code))]
fn commands_for(url: &str) -> Vec<(&'static str, Vec<&str>)> {
    if cfg!(windows) {
        vec![]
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
    #[cfg(windows)]
    {
        let url = url.to_string();
        return tokio::task::spawn_blocking(move || shell::open(&url)).await.unwrap_or(false);
    }
    #[allow(unreachable_code)]
    for (cmd, args) in commands_for(url) {
        if run(cmd, &args, Duration::from_millis(4000)).await {
            return true;
        }
    }
    false
}
