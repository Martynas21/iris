use std::{
    env, fs,
    io::Write,
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, ensure};
use tokio::{
    process::Command,
    signal::unix::{SignalKind, signal},
};

const BROWSERS: [&str; 7] = [
    "Google Chrome",
    "Brave Browser",
    "Microsoft Edge",
    "Opera",
    "Opera GX",
    "Vivaldi",
    "Chromium",
];

pub fn installed_browsers() -> Vec<&'static str> {
    let mut folders = vec![PathBuf::from("/Applications")];
    folders.extend(env::home_dir().map(|home| home.join("Applications")));
    BROWSERS
        .into_iter()
        .filter(|name| {
            folders
                .iter()
                .any(|folder| folder.join(format!("{name}.app")).exists())
        })
        .collect()
}

pub fn default_profile_dir() -> Result<PathBuf> {
    let home = env::home_dir().context("could not find your home folder")?;
    Ok(home.join("Library/Application Support/Iris/profiles"))
}

pub async fn local_host_name() -> Option<String> {
    let output = Command::new("/usr/sbin/scutil")
        .args(["--get", "LocalHostName"])
        .output()
        .await
        .ok()?;
    let name = String::from_utf8(output.stdout).ok()?;
    let name = name.trim().to_lowercase();
    (!name.is_empty()).then(|| format!("{name}.local"))
}

pub fn write_private(path: &Path, text: &str) -> Result<()> {
    if let Some(folder) = path.parent() {
        fs::create_dir_all(folder)?;
    }
    let temporary = path.with_extension("tmp");
    if temporary.exists() {
        fs::remove_file(&temporary)?;
    }
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&temporary)?;
    file.write_all(text.as_bytes())?;
    file.sync_all()?;
    fs::rename(&temporary, path)?;
    Ok(())
}

pub async fn launch_in_background(browser: &str, profile: &Path, args: &[String]) -> Result<()> {
    let status = Command::new("/usr/bin/open")
        .args(["-g", "-n", "-a", browser, "--args"])
        .arg(format!("--user-data-dir={}", profile.display()))
        .args(args)
        .status()
        .await
        .context("could not run the open command")?;
    ensure!(status.success(), "could not launch {browser}");
    Ok(())
}

pub async fn shutdown_signal() -> Result<()> {
    let mut terminate = signal(SignalKind::terminate())?;
    let mut interrupt = signal(SignalKind::interrupt())?;
    tokio::select! {
        _ = terminate.recv() => {}
        _ = interrupt.recv() => {}
    }
    Ok(())
}
