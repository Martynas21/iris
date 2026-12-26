//! Pairs phones with a code shown on the TV, and remembers them.

use std::{
    fs,
    io::ErrorKind,
    path::PathBuf,
    sync::Mutex,
    time::{Duration, Instant},
};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use thiserror::Error;
use time::OffsetDateTime;

use crate::platform;

const CODE_LIFETIME: Duration = Duration::from_mins(10);
const LOCK_TIME: Duration = Duration::from_mins(1);
const MAX_WRONG_CODES: u32 = 5;

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Device {
    name: String,
    token_hash: String,
    #[serde(with = "time::serde::rfc3339")]
    paired_at: OffsetDateTime,
}

#[derive(Debug, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct DeviceFile {
    #[serde(default)]
    devices: Vec<Device>,
}

#[derive(Debug)]
struct Code {
    text: String,
    expires_at: Instant,
    wrong_attempts: u32,
}

impl Code {
    fn new(now: Instant) -> Self {
        Self {
            text: format!("{:06}", rand::random_range(0..1_000_000)),
            expires_at: now + CODE_LIFETIME,
            wrong_attempts: 0,
        }
    }
}

#[derive(Debug)]
struct State {
    code: Code,
    locked_until: Option<Instant>,
    devices: Vec<Device>,
}

impl State {
    fn refresh_code(&mut self, now: Instant) {
        if now >= self.code.expires_at {
            self.code = Code::new(now);
        }
    }
}

/// Why a phone wasn't paired, in words for whoever holds it.
#[derive(Debug, Error)]
pub enum PairError {
    #[error("That code is wrong or has expired. Check the TV for the current one.")]
    WrongCode,
    #[error("Too many wrong codes. Wait a minute, then enter the new code on the TV.")]
    Locked,
    #[error("Iris couldn't save this phone. See the terminal for details.")]
    Storage(#[source] anyhow::Error),
}

#[derive(Debug)]
pub struct Pairing {
    path: PathBuf,
    state: Mutex<State>,
}

impl Pairing {
    pub fn load(path: PathBuf) -> Result<Self> {
        let file = match fs::read_to_string(&path) {
            Ok(text) => toml::from_str(&text)
                .with_context(|| format!("invalid paired devices file {}", path.display()))?,
            Err(error) if error.kind() == ErrorKind::NotFound => DeviceFile::default(),
            Err(error) => {
                return Err(error).with_context(|| format!("could not read {}", path.display()));
            }
        };
        Ok(Self {
            path,
            state: Mutex::new(State {
                code: Code::new(Instant::now()),
                locked_until: None,
                devices: file.devices,
            }),
        })
    }

    /// The code to show on the TV. It changes when it expires or is used.
    pub fn code(&self, now: Instant) -> String {
        let mut state = self.state.lock().unwrap();
        state.refresh_code(now);
        state.code.text.clone()
    }

    /// Pairs a phone that sent the current code, and returns the token that identifies it.
    pub fn pair(&self, code: &str, name: &str, now: Instant) -> Result<String, PairError> {
        let mut state = self.state.lock().unwrap();
        if state.locked_until.is_some_and(|until| now < until) {
            return Err(PairError::Locked);
        }
        state.refresh_code(now);
        if code != state.code.text {
            state.code.wrong_attempts += 1;
            if state.code.wrong_attempts < MAX_WRONG_CODES {
                return Err(PairError::WrongCode);
            }
            state.code = Code::new(now);
            state.locked_until = Some(now + LOCK_TIME);
            return Err(PairError::Locked);
        }

        let token = hex::encode(rand::random::<[u8; 32]>());
        let mut devices = state.devices.clone();
        devices.push(Device {
            name: name.to_owned(),
            token_hash: hash(&token),
            paired_at: OffsetDateTime::now_utc().truncate_to_second(),
        });
        let file = DeviceFile { devices };
        self.save(&file).map_err(PairError::Storage)?;
        state.devices = file.devices;
        state.code = Code::new(now);
        Ok(token)
    }

    pub fn is_paired(&self, token: &str) -> bool {
        let token_hash = hash(token);
        let state = self.state.lock().unwrap();
        state
            .devices
            .iter()
            .any(|device| device.token_hash == token_hash)
    }

    fn save(&self, file: &DeviceFile) -> Result<()> {
        platform::write_private(&self.path, &toml::to_string(file)?)
            .with_context(|| format!("could not save {}", self.path.display()))
    }
}

fn hash(token: &str) -> String {
    hex::encode(Sha256::digest(token))
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt;

    use tempfile::TempDir;

    use super::*;

    fn pairing(folder: &TempDir) -> Pairing {
        Pairing::load(folder.path().join("iris/devices.toml")).unwrap()
    }

    fn wrong(code: &str) -> &'static str {
        if code == "000000" { "000001" } else { "000000" }
    }

    #[test]
    fn a_code_pairs_only_one_phone() {
        let folder = TempDir::new().unwrap();
        let pairing = pairing(&folder);
        let now = Instant::now();
        let code = pairing.code(now);
        assert!(matches!(
            pairing.pair(wrong(&code), "Phone", now),
            Err(PairError::WrongCode)
        ));
        let token = pairing.pair(&code, "Phone", now).unwrap();
        assert!(pairing.is_paired(&token));
        assert!(!pairing.is_paired("made up"));
        assert_ne!(pairing.code(now), code);
    }

    #[test]
    fn expired_codes_are_rejected() {
        let folder = TempDir::new().unwrap();
        let pairing = pairing(&folder);
        let now = Instant::now();
        let code = pairing.code(now);
        let later = now + CODE_LIFETIME;
        assert!(pairing.pair(&code, "Phone", later).is_err());
        assert!(pairing.pair(&pairing.code(later), "Phone", later).is_ok());
    }

    #[test]
    fn too_many_wrong_codes_lock_pairing_for_a_while() {
        let folder = TempDir::new().unwrap();
        let pairing = pairing(&folder);
        let now = Instant::now();
        let first = pairing.code(now);
        for _ in 1..MAX_WRONG_CODES {
            assert!(matches!(
                pairing.pair(wrong(&first), "Phone", now),
                Err(PairError::WrongCode)
            ));
        }
        assert!(matches!(
            pairing.pair(wrong(&first), "Phone", now),
            Err(PairError::Locked)
        ));
        let second = pairing.code(now);
        assert_ne!(first, second);
        assert!(matches!(
            pairing.pair(&second, "Phone", now),
            Err(PairError::Locked)
        ));
        assert!(pairing.pair(&second, "Phone", now + LOCK_TIME).is_ok());
    }

    #[test]
    fn a_phone_that_cannot_be_saved_is_not_paired() {
        let folder = TempDir::new().unwrap();
        let pairing = pairing(&folder);
        // A file where the folder should be.
        fs::write(folder.path().join("iris"), "").unwrap();
        let now = Instant::now();
        let code = pairing.code(now);
        assert!(matches!(
            pairing.pair(&code, "Phone", now),
            Err(PairError::Storage(_))
        ));
        assert_eq!(pairing.code(now), code);
    }

    #[test]
    fn devices_files_from_earlier_versions_still_load() {
        let folder = TempDir::new().unwrap();
        let path = folder.path().join("devices.toml");
        let device = format!(
            "[[devices]]\nname = \"Phone\"\ntoken_hash = \"{}\"\npaired_at = \"2026-12-24T09:30:00Z\"\n",
            hash("token")
        );
        fs::write(&path, device).unwrap();
        assert!(Pairing::load(path).unwrap().is_paired("token"));
    }

    #[test]
    fn a_damaged_devices_file_is_reported_rather_than_replaced() {
        let folder = TempDir::new().unwrap();
        let path = folder.path().join("devices.toml");
        fs::write(&path, "devices = 1").unwrap();
        let error = Pairing::load(path).unwrap_err();
        assert!(error.to_string().contains("devices.toml"));
    }

    #[test]
    fn phones_stay_paired_after_a_restart_without_storing_tokens() {
        let folder = TempDir::new().unwrap();
        let now = Instant::now();
        let before = pairing(&folder);
        let first = before.pair(&before.code(now), "First", now).unwrap();
        let second = before.pair(&before.code(now), "Second", now).unwrap();

        let after = pairing(&folder);
        assert!(after.is_paired(&first));
        assert!(after.is_paired(&second));

        let text = fs::read_to_string(&after.path).unwrap();
        assert!(text.contains("First") && text.contains("Second"));
        assert!(!text.contains(&first) && !text.contains(&second));
        let mode = fs::metadata(&after.path).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }
}
