//! Steam Buttons - plugin backend for OpenDeck.
//!
//!   steam-buttons -port <n> -pluginUUID <id> -registerEvent <name> -info <json>

mod friends;
mod http;
mod iconstore;
mod images;
mod js;
mod keyicon;
mod opener;
mod plugin;
mod pools;
mod pricefont;
mod recent;
mod steam;
mod steamgriddb;
mod steamweb;
mod urltools;
mod vdf;

fn main() {
    let argv: Vec<String> = std::env::args().collect();
    let args = plugin::parse_args(&argv);
    let (Some(port), Some(uuid), Some(register)) = (args.get("port"), args.get("pluginUUID"), args.get("registerEvent")) else {
        eprintln!("Usage: steam-buttons -port <n> -pluginUUID <id> -registerEvent <name> -info <json>");
        std::process::exit(1);
    };

    #[cfg(target_os = "linux")]
    leave_flatpak_sandbox(&argv);

    std::panic::set_hook(Box::new(|info| eprintln!("[steam-buttons] panic: {info}")));
    #[allow(deprecated)]
    let _ = rustls::crypto::ring::default_provider().install_default();

    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().expect("tokio runtime");
    let local = tokio::task::LocalSet::new();
    local.block_on(
        &rt,
        plugin::run(plugin::Args { port: port.clone(), plugin_uuid: uuid.clone(), register_event: register.clone() }),
    );
    std::process::exit(0);
}

/// When OpenDeck runs as a Flatpak, plugins start inside its sandbox, where Steam's files can't
/// be seen. Node.js plugins were started outside it (on the "host"); do the same here, so the
/// plugin sees the same files and opens steam:// links the same way. If that isn't possible,
/// carry on inside the sandbox.
#[cfg(target_os = "linux")]
fn leave_flatpak_sandbox(argv: &[String]) {
    const MARK: &str = "STEAMBUTTONS_ON_HOST";
    if !std::path::Path::new("/.flatpak-info").exists() || std::env::var_os(MARK).is_some() {
        return;
    }
    let Ok(exe) = std::env::current_exe() else { return };
    let started = std::time::Instant::now();
    let status = std::process::Command::new("flatpak-spawn")
        .arg("--host")
        .arg("--watch-bus")
        .arg(format!("--env={MARK}=1"))
        .arg(exe)
        .args(&argv[1..])
        .status();
    match status {
        // A quick failure means it never got going outside: fall back to the sandbox.
        Ok(s) if s.success() || started.elapsed().as_secs() >= 3 => std::process::exit(s.code().unwrap_or(0)),
        _ => eprintln!("[steam-buttons] couldn't start outside the Flatpak sandbox; running inside it"),
    }
}
