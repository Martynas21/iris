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

/// The regional format chosen in System Settings, as a language tag that browsers accept.
pub async fn locale() -> Option<String> {
    let (locale, force_24_hour, force_12_hour) = tokio::join!(
        global_default("AppleLocale"),
        global_default("AppleICUForce24HourTime"),
        global_default("AppleICUForce12HourTime"),
    );
    let is_on = |value: Option<String>| value.as_deref() == Some("1");
    language_tag(&locale?, is_on(force_24_hour), is_on(force_12_hour))
}

async fn global_default(key: &str) -> Option<String> {
    let output = Command::new("/usr/bin/defaults")
        .args(["read", "-g", key])
        .output()
        .await
        .ok()?;
    let value = String::from_utf8(output.stdout).ok()?;
    let value = value.trim();
    (!value.is_empty()).then(|| value.to_owned())
}

/// Converts a Mac locale such as `en_US@rg=gbzzzz`, where `rg` is a region that replaces the first.
fn language_tag(locale: &str, force_24_hour: bool, force_12_hour: bool) -> Option<String> {
    let (name, keywords) = locale.split_once('@').unwrap_or((locale, ""));
    if name.is_empty() {
        return None;
    }
    let mut parts: Vec<String> = name.split(['_', '-']).map(str::to_owned).collect();
    let region = keywords
        .split(';')
        .find_map(|keyword| keyword.strip_prefix("rg="))
        .and_then(|region| region.get(..2));
    if let Some(region) = region {
        let region = region.to_uppercase();
        match parts.iter().skip(1).position(|part| is_region(part)) {
            Some(index) => parts[index + 1] = region,
            None => parts.push(region),
        }
    }
    let mut tag = parts.join("-");
    if force_24_hour {
        tag.push_str("-u-hc-h23");
    } else if force_12_hour {
        tag.push_str("-u-hc-h12");
    }
    Some(tag)
}

fn is_region(part: &str) -> bool {
    part.len() == 2 || (part.len() == 3 && part.bytes().all(|byte| byte.is_ascii_digit()))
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mac_locales_become_language_tags() {
        for (locale, force_24_hour, force_12_hour, expected) in [
            ("en_GB", false, false, Some("en-GB")),
            ("en_US@rg=gbzzzz", false, false, Some("en-GB")),
            (
                "en_US@calendar=gregorian;rg=gbzzzz",
                false,
                false,
                Some("en-GB"),
            ),
            ("en@rg=gbzzzz", false, false, Some("en-GB")),
            ("zh-Hans_CN", false, false, Some("zh-Hans-CN")),
            ("en_US", true, false, Some("en-US-u-hc-h23")),
            ("en_GB", false, true, Some("en-GB-u-hc-h12")),
            ("", false, false, None),
            ("", true, false, None),
        ] {
            let tag = language_tag(locale, force_24_hour, force_12_hour);
            assert_eq!(tag.as_deref(), expected, "{locale}");
        }
    }
}
