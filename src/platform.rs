//! What depends on macOS.

use std::{
    env,
    ffi::OsStr,
    fs,
    io::Write,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, ensure};
use tempfile::NamedTempFile;
use tokio::{
    process::Command,
    signal::unix::{SignalKind, signal},
};

/// The Chromium browsers that Iris offers, by the names of their apps.
const BROWSERS: &[&str] = &[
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
        .iter()
        .copied()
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

/// The name by which other devices on the network can find this computer.
pub async fn local_host_name() -> Option<String> {
    let name = output_of("/usr/sbin/scutil", &["--get", "LocalHostName"]).await?;
    Some(format!("{}.local", name.to_lowercase()))
}

/// The regional format chosen in System Settings, as a language tag that browsers accept.
pub async fn locale() -> Option<String> {
    let (locale, force_24_hour, force_12_hour) = tokio::join!(
        global_default("AppleLocale"),
        global_default("AppleICUForce24HourTime"),
        global_default("AppleICUForce12HourTime"),
    );
    let is_on = |value: Option<String>| value.as_deref() == Some("1");
    let hours = if is_on(force_24_hour) {
        Some(HourCycle::H23)
    } else if is_on(force_12_hour) {
        Some(HourCycle::H12)
    } else {
        None
    };
    language_tag(&locale?, hours)
}

async fn global_default(key: &str) -> Option<String> {
    output_of("/usr/bin/defaults", &["read", "-g", key]).await
}

/// What a command prints, without the space around it. None if that's nothing.
async fn output_of(program: &str, args: &[&str]) -> Option<String> {
    let output = Command::new(program).args(args).output().await.ok()?;
    let text = String::from_utf8(output.stdout).ok()?;
    let text = text.trim();
    (!text.is_empty()).then(|| text.to_owned())
}

/// A clock setting that differs from what's usual in the region.
#[derive(Clone, Copy, Debug)]
enum HourCycle {
    H12,
    H23,
}

/// Converts a Mac locale such as `en_US@rg=gbzzzz`, where `rg` is a region that replaces the first.
fn language_tag(locale: &str, hours: Option<HourCycle>) -> Option<String> {
    let (name, keywords) = locale.split_once('@').unwrap_or((locale, ""));
    if name.is_empty() {
        return None;
    }
    let region = keywords
        .split(';')
        .find_map(|keyword| keyword.strip_prefix("rg="))
        .and_then(|region| region.get(..2))
        .map(str::to_uppercase);
    let mut parts: Vec<&str> = name.split(['_', '-']).collect();
    if let Some(region) = &region {
        // The first part is the language, which can look like a region.
        match parts.iter().skip(1).position(|part| is_region(part)) {
            Some(index) => parts[index + 1] = region,
            None => parts.push(region),
        }
    }
    let hours = match hours {
        Some(HourCycle::H12) => "-u-hc-h12",
        Some(HourCycle::H23) => "-u-hc-h23",
        None => "",
    };
    Some(parts.join("-") + hours)
}

fn is_region(part: &str) -> bool {
    part.len() == 2 || (part.len() == 3 && part.bytes().all(|byte| byte.is_ascii_digit()))
}

/// Replaces a file in one step with one that only this user can read.
pub fn write_private(path: &Path, text: &str) -> Result<()> {
    let folder = path.parent().context("the path has no folder")?;
    fs::create_dir_all(folder)?;
    // Temporary files are private from the start, and stay so when they're moved.
    let mut file = NamedTempFile::new_in(folder)?;
    file.write_all(text.as_bytes())?;
    file.as_file().sync_all()?;
    file.persist(path)?;
    Ok(())
}

/// Starts another instance of an app, without bringing it to the front.
pub async fn launch_in_background(
    app: &str,
    args: impl IntoIterator<Item = impl AsRef<OsStr>>,
) -> Result<()> {
    let status = Command::new("/usr/bin/open")
        .args(["-g", "-n", "-a", app, "--args"])
        .args(args)
        .status()
        .await
        .context("could not run the open command")?;
    ensure!(status.success(), "could not launch {app}");
    Ok(())
}

/// The process of the active app.
pub async fn app_in_front() -> Option<u32> {
    const SCRIPT: &str = "ObjC.import('AppKit'); \
         $.NSWorkspace.sharedWorkspace.frontmostApplication.processIdentifier";
    let id = output_of("/usr/bin/osascript", &["-l", "JavaScript", "-e", SCRIPT]).await?;
    id.parse().ok()
}

/// Makes an app the active one, in front of the others.
pub async fn bring_to_front(process: u32) -> Result<()> {
    // Any app may ask for this through AppKit, without the permission that `System Events` needs.
    const ACTIVATE_IGNORING_OTHER_APPS: u8 = 2;
    let script = format!(
        "ObjC.import('AppKit'); $.NSRunningApplication\
         .runningApplicationWithProcessIdentifier({process})\
         .activateWithOptions({ACTIVATE_IGNORING_OTHER_APPS})"
    );
    let output = Command::new("/usr/bin/osascript")
        .args(["-l", "JavaScript", "-e", &script])
        .output()
        .await
        .context("could not run osascript")?;
    ensure!(
        output.status.success(),
        "could not bring the TV browser to the front: {}",
        String::from_utf8_lossy(&output.stderr).trim()
    );
    Ok(())
}

/// Waits until the user or the system asks Iris to stop.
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
    use std::os::unix::fs::PermissionsExt;

    use tempfile::TempDir;

    use super::*;

    #[test]
    fn mac_locales_become_language_tags() {
        for (locale, hours, expected) in [
            ("en_GB", None, Some("en-GB")),
            ("en_US@rg=gbzzzz", None, Some("en-GB")),
            ("en_US@calendar=gregorian;rg=gbzzzz", None, Some("en-GB")),
            ("en@rg=gbzzzz", None, Some("en-GB")),
            ("zh-Hans_CN", None, Some("zh-Hans-CN")),
            ("es_419@rg=mxzzzz", None, Some("es-MX")),
            ("en_US", Some(HourCycle::H23), Some("en-US-u-hc-h23")),
            ("en_GB", Some(HourCycle::H12), Some("en-GB-u-hc-h12")),
            ("", None, None),
            ("", Some(HourCycle::H23), None),
        ] {
            let tag = language_tag(locale, hours);
            assert_eq!(tag.as_deref(), expected, "{locale}");
        }
    }

    #[test]
    fn private_files_are_replaced_whole_and_only_for_this_user() {
        let folder = TempDir::new().unwrap();
        let path = folder.path().join("new/folder/file");
        for text in ["a longer first version", "second"] {
            write_private(&path, text).unwrap();
            assert_eq!(fs::read_to_string(&path).unwrap(), text);
        }
        let mode = fs::metadata(&path).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
        let files = fs::read_dir(path.parent().unwrap()).unwrap().count();
        assert_eq!(files, 1, "a temporary file is left over");
    }
}
