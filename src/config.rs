use std::{
    fs,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result};
use serde::Deserialize;
use url::Url;

use crate::platform;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    pub server_port: u16,
    pub debug_port: u16,
    pub browser: Option<String>,
    pub profile_dir: Option<PathBuf>,
    pub tiles: Vec<Tile>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Tile {
    pub name: String,
    pub url: Url,
}

impl Config {
    pub fn load(path: &Path) -> Result<Self> {
        let text = fs::read_to_string(path)
            .with_context(|| format!("could not read config file {}", path.display()))?;
        toml::from_str(&text).with_context(|| format!("invalid config file {}", path.display()))
    }

    pub fn tile(&self, name: &str) -> Option<&Tile> {
        self.tiles
            .iter()
            .find(|tile| tile.name.eq_ignore_ascii_case(name))
    }

    pub fn profile_dir(&self) -> Result<PathBuf> {
        match &self.profile_dir {
            Some(path) => Ok(std::path::absolute(path)?),
            None => platform::default_profile_dir(),
        }
    }

    pub fn tv_url(&self) -> String {
        format!("http://127.0.0.1:{}/tv", self.server_port)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const VALID: &str = r#"
        server_port = 7777
        debug_port = 9333
        [[tiles]]
        name = "Netflix"
        url = "https://www.netflix.com/browse"
    "#;

    #[test]
    fn parses_config_and_finds_tiles_ignoring_case() {
        let config: Config = toml::from_str(VALID).unwrap();
        assert_eq!(config.server_port, 7777);
        assert_eq!(config.debug_port, 9333);
        assert_eq!(config.tile("netflix").unwrap().name, "Netflix");
        assert!(config.tile("other").is_none());
    }

    #[test]
    fn rejects_unknown_settings() {
        let text = format!("typo = 1\n{VALID}");
        let error = toml::from_str::<Config>(&text).unwrap_err();
        assert!(error.to_string().contains("typo"));
    }

    #[test]
    fn rejects_missing_port_and_invalid_url() {
        assert!(toml::from_str::<Config>(&VALID.replace("server_port = 7777", "")).is_err());
        assert!(
            toml::from_str::<Config>(&VALID.replace("https://www.netflix.com/browse", "nope"))
                .is_err()
        );
    }

    #[test]
    fn missing_file_error_names_the_path() {
        let error = Config::load(Path::new("/does/not/exist.toml")).unwrap_err();
        assert!(error.to_string().contains("/does/not/exist.toml"));
    }
}
