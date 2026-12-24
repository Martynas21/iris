use std::{
    fs,
    io::ErrorKind,
    path::PathBuf,
    sync::Mutex,
    time::{Duration, Instant, SystemTime},
};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::platform;

const CODE_LIFETIME: Duration = Duration::from_secs(10 * 60);
const SHOW_TIME: Duration = Duration::from_secs(10 * 60);
const LOCK_TIME: Duration = Duration::from_secs(60);
const MAX_WRONG_CODES: u32 = 5;

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Device {
    name: String,
    token_hash: String,
    paired_at: String,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct DeviceFile {
    #[serde(default)]
    devices: Vec<Device>,
}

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

struct State {
    code: Code,
    locked_until: Option<Instant>,
    shown_until: Option<Instant>,
    devices: Vec<Device>,
}

impl State {
    fn refresh_code(&mut self, now: Instant) {
        if now >= self.code.expires_at {
            self.code = Code::new(now);
        }
    }
}

#[derive(Debug)]
pub enum PairError {
    WrongCode,
    Locked,
    Storage(anyhow::Error),
}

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
                shown_until: None,
                devices: file.devices,
            }),
        })
    }

    pub fn code(&self, now: Instant) -> String {
        let mut state = self.state.lock().unwrap();
        state.refresh_code(now);
        state.code.text.clone()
    }

    pub fn show(&self, now: Instant) {
        self.state.lock().unwrap().shown_until = Some(now + SHOW_TIME);
    }

    pub fn visible_code(&self, now: Instant) -> Option<String> {
        let visible = {
            let state = self.state.lock().unwrap();
            state.devices.is_empty() || state.shown_until.is_some_and(|until| now < until)
        };
        visible.then(|| self.code(now))
    }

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

        let token = hex(&rand::random::<[u8; 32]>());
        let mut devices = state.devices.clone();
        devices.push(Device {
            name: name.to_owned(),
            token_hash: hash(&token),
            paired_at: humantime::format_rfc3339_seconds(SystemTime::now()).to_string(),
        });
        let file = DeviceFile { devices };
        self.save(&file).map_err(PairError::Storage)?;
        state.devices = file.devices;
        state.code = Code::new(now);
        state.shown_until = None;
        Ok(token)
    }

    pub fn is_paired(&self, token: &str) -> bool {
        let token_hash = hash(token);
        let state = self.state.lock().unwrap();
        state.devices.iter().any(|d| d.token_hash == token_hash)
    }

    fn save(&self, file: &DeviceFile) -> Result<()> {
        platform::write_private(&self.path, &toml::to_string(file)?)
            .with_context(|| format!("could not save {}", self.path.display()))
    }
}

fn hash(token: &str) -> String {
    hex(&Sha256::digest(token))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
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
    fn the_code_is_hidden_once_a_phone_is_paired_until_asked_for() {
        let folder = TempDir::new().unwrap();
        let pairing = pairing(&folder);
        let now = Instant::now();
        let code = pairing.visible_code(now).unwrap();
        pairing.pair(&code, "First", now).unwrap();
        assert_eq!(pairing.visible_code(now), None);

        pairing.show(now);
        assert!(
            pairing
                .visible_code(now + SHOW_TIME - Duration::from_secs(1))
                .is_some()
        );
        assert_eq!(pairing.visible_code(now + SHOW_TIME), None);

        pairing.show(now);
        let code = pairing.visible_code(now).unwrap();
        pairing.pair(&code, "Second", now).unwrap();
        assert_eq!(pairing.visible_code(now), None);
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
