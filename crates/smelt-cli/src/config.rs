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
        let xdg = std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from);
        let appdata = if cfg!(windows) {
            std::env::var_os("APPDATA").map(PathBuf::from)
        } else {
            None
        };
        let userprofile = if cfg!(windows) {
            std::env::var_os("USERPROFILE").map(PathBuf::from)
        } else {
            None
        };
        let home = std::env::var_os("HOME").map(PathBuf::from);
        resolve_config_path(xdg, appdata, home, userprofile)
    }
}

fn resolve_config_path(
    xdg: Option<PathBuf>,
    appdata: Option<PathBuf>,
    home: Option<PathBuf>,
    userprofile: Option<PathBuf>,
) -> Option<PathBuf> {
    if let Some(base) = xdg.filter(|p| !p.as_os_str().is_empty()) {
        return Some(base.join("smelt").join("config.toml"));
    }
    if let Some(base) = appdata.filter(|p| !p.as_os_str().is_empty()) {
        return Some(base.join("smelt").join("config.toml"));
    }
    if let Some(base) = userprofile.filter(|p| !p.as_os_str().is_empty()) {
        return Some(base.join(".config").join("smelt").join("config.toml"));
    }
    home.filter(|p| !p.as_os_str().is_empty())
        .map(|h| h.join(".config").join("smelt").join("config.toml"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolve_config_path_prefers_xdg_then_windows_then_home() {
        assert_eq!(
            resolve_config_path(
                Some(PathBuf::from("/xdg")),
                Some(PathBuf::from("C:/AppData")),
                Some(PathBuf::from("/home/u")),
                Some(PathBuf::from("C:/Users/u")),
            ),
            Some(PathBuf::from("/xdg/smelt/config.toml"))
        );
        assert_eq!(
            resolve_config_path(
                None,
                Some(PathBuf::from("C:/AppData")),
                None,
                Some(PathBuf::from("C:/Users/u")),
            ),
            Some(PathBuf::from("C:/AppData/smelt/config.toml"))
        );
        assert_eq!(
            resolve_config_path(None, None, None, Some(PathBuf::from("C:/Users/u"))),
            Some(PathBuf::from("C:/Users/u/.config/smelt/config.toml"))
        );
        assert_eq!(
            resolve_config_path(None, None, Some(PathBuf::from("/home/u")), None),
            Some(PathBuf::from("/home/u/.config/smelt/config.toml"))
        );
    }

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
