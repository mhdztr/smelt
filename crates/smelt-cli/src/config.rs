//! Configuration file support (`$XDG_CONFIG_HOME/smelt/config.toml`).

use std::path::PathBuf;

use serde::Deserialize;

#[derive(Debug, Default, Clone, Deserialize)]
#[serde(default)]
pub struct Config {
    pub color: Option<String>,
    pub cache: Option<bool>,
    pub ui: UiConfig,
    pub watch: WatchConfig,
}

#[derive(Debug, Default, Clone, Deserialize)]
#[serde(default)]
pub struct UiConfig {
    pub port: Option<u16>,
}

#[derive(Debug, Default, Clone, Deserialize)]
#[serde(default)]
pub struct WatchConfig {
    pub recursive: Option<bool>,
}

impl Config {
    pub fn load() -> Self {
        let Some(path) = Self::default_path() else {
            return Self::default();
        };
        let Ok(content) = std::fs::read_to_string(&path) else {
            return Self::default();
        };
        Self::parse_str(&content)
    }

    pub fn parse_str(content: &str) -> Self {
        toml::from_str(content).unwrap_or_default()
    }

    pub fn default_path() -> Option<PathBuf> {
        std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
            .map(|p| p.join("smelt").join("config.toml"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_config_toml_fields() {
        let raw = r#"
color = "always"
cache = false

[ui]
port = 9090

[watch]
recursive = true
"#;
        let cfg = Config::parse_str(raw);
        assert_eq!(cfg.color.as_deref(), Some("always"));
        assert_eq!(cfg.cache, Some(false));
        assert_eq!(cfg.ui.port, Some(9090));
        assert_eq!(cfg.watch.recursive, Some(true));
    }

    #[test]
    fn parse_invalid_or_empty_falls_back_to_default() {
        assert_eq!(Config::parse_str("# comment only").color, None);
        assert_eq!(Config::parse_str("not = [valid toml").color, None);
        assert_eq!(
            Config::parse_str("color = 'never'").color.as_deref(),
            Some("never")
        );
    }
}
