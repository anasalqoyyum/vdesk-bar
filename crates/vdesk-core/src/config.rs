use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::Value;
use std::collections::BTreeMap;
use std::env;
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "kebab-case")]
pub enum BarStyle {
    #[default]
    Dots,
    Numbers,
    Names,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RgbColor {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

impl RgbColor {
    pub const fn new(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b }
    }

    pub fn parse_hex(input: &str) -> Option<Self> {
        let hex = input.strip_prefix('#')?;
        match hex.len() {
            6 => {
                let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
                let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
                let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
                Some(Self { r, g, b })
            }
            3 => {
                let r = u8::from_str_radix(&hex[0..1], 16).ok()?;
                let g = u8::from_str_radix(&hex[1..2], 16).ok()?;
                let b = u8::from_str_radix(&hex[2..3], 16).ok()?;
                Some(Self {
                    r: r * 17,
                    g: g * 17,
                    b: b * 17,
                })
            }
            _ => None,
        }
    }

    pub fn to_hex(self) -> String {
        format!("#{:02X}{:02X}{:02X}", self.r, self.g, self.b)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ActiveColor {
    #[default]
    Neutral,
    Accent,
    Hex(RgbColor),
}

impl Serialize for ActiveColor {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        match self {
            ActiveColor::Neutral => serializer.serialize_str("neutral"),
            ActiveColor::Accent => serializer.serialize_str("accent"),
            ActiveColor::Hex(rgb) => serializer.serialize_str(&rgb.to_hex()),
        }
    }
}

impl<'de> Deserialize<'de> for ActiveColor {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let raw = String::deserialize(deserializer)?;
        let trimmed = raw.trim();
        if trimmed.eq_ignore_ascii_case("neutral") {
            return Ok(ActiveColor::Neutral);
        }
        if trimmed.eq_ignore_ascii_case("accent") {
            return Ok(ActiveColor::Accent);
        }
        if let Some(rgb) = RgbColor::parse_hex(trimmed) {
            return Ok(ActiveColor::Hex(rgb));
        }
        Err(serde::de::Error::custom(format!(
            "invalid activeColor '{raw}': expected 'neutral', 'accent', or '#RRGGBB'"
        )))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "kebab-case")]
pub enum Anchor {
    #[default]
    TaskbarLeft,
    TaskbarRight,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "kebab-case")]
pub enum Spacing {
    Compact,
    #[default]
    Regular,
    Relaxed,
}

impl Spacing {
    pub fn dip(self) -> f32 {
        match self {
            Spacing::Compact => 6.0,
            Spacing::Regular => 10.0,
            Spacing::Relaxed => 14.0,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum FontPreference {
    #[default]
    System,
    Mono,
    Custom(String),
}

impl FontPreference {
    pub fn family_name(&self) -> &str {
        match self {
            FontPreference::System => "Segoe UI Variable Text",
            FontPreference::Mono => "Cascadia Mono",
            FontPreference::Custom(name) => name.as_str(),
        }
    }
}

impl Serialize for FontPreference {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        match self {
            FontPreference::System => serializer.serialize_str("system"),
            FontPreference::Mono => serializer.serialize_str("mono"),
            FontPreference::Custom(name) => serializer.serialize_str(name),
        }
    }
}

impl<'de> Deserialize<'de> for FontPreference {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let raw = String::deserialize(deserializer)?;
        let trimmed = raw.trim();
        if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("system") {
            Ok(FontPreference::System)
        } else if trimmed.eq_ignore_ascii_case("mono") {
            Ok(FontPreference::Mono)
        } else {
            Ok(FontPreference::Custom(trimmed.to_owned()))
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct MonitorOverride {
    pub enabled: Option<bool>,
    pub anchor: Option<Anchor>,
    pub offset_x: Option<i32>,
    pub offset_y: Option<i32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ResolvedMonitorConfig {
    pub enabled: bool,
    pub anchor: Anchor,
    pub offset_x: i32,
    pub offset_y: i32,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum WorkspaceProvider {
    #[default]
    Native,
    Astur,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct AsturConfig {
    pub endpoint: String,
}

impl Default for AsturConfig {
    fn default() -> Self {
        Self {
            endpoint: "ws://127.0.0.1:6123".into(),
        }
    }
}

/// Modifier keys written as `"alt+shift"` in the config.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Modifiers {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub win: bool,
}

impl Modifiers {
    pub fn parse(input: &str) -> Result<Self, String> {
        let mut parsed = Self::default();
        for key in input.split('+') {
            match key.trim().to_ascii_lowercase().as_str() {
                "ctrl" => parsed.ctrl = true,
                "alt" => parsed.alt = true,
                "shift" => parsed.shift = true,
                "win" => parsed.win = true,
                _ => {
                    return Err(format!(
                        "invalid modifiers '{input}': combine ctrl, alt, shift, and win with '+'"
                    ))
                }
            }
        }
        if !(parsed.ctrl || parsed.alt || parsed.win) {
            return Err(format!(
                "invalid modifiers '{input}': shift alone would block typing symbols"
            ));
        }
        Ok(parsed)
    }
}

impl fmt::Display for Modifiers {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let keys = [
            (self.ctrl, "ctrl"),
            (self.alt, "alt"),
            (self.shift, "shift"),
            (self.win, "win"),
        ];
        let enabled: Vec<&str> = keys.iter().filter(|k| k.0).map(|k| k.1).collect();
        f.write_str(&enabled.join("+"))
    }
}

impl Serialize for Modifiers {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for Modifiers {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw = String::deserialize(deserializer)?;
        Self::parse(&raw).map_err(serde::de::Error::custom)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub struct DesktopManagement {
    pub enabled: bool,
    pub switch_modifiers: Modifiers,
    pub move_modifiers: Modifiers,
    pub remove_empty: bool,
}

impl Default for DesktopManagement {
    fn default() -> Self {
        let alt = Modifiers {
            alt: true,
            ..Modifiers::default()
        };
        Self {
            enabled: false,
            switch_modifiers: alt,
            move_modifiers: Modifiers { shift: true, ..alt },
            remove_empty: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Config {
    pub workspace_provider: WorkspaceProvider,
    pub astur: AsturConfig,
    pub desktop_management: DesktopManagement,
    pub style: BarStyle,
    pub active_color: ActiveColor,
    pub anchor: Anchor,
    pub offset_x: i32,
    pub offset_y: i32,
    pub spacing: Spacing,
    pub show_empty_desktops: bool,
    pub show_occupied_indicators: bool,
    pub scroll_to_switch: bool,
    pub launch_at_login: bool,
    pub show_tray_icon: bool,
    pub fallback_keystroke_switch: bool,
    pub font: FontPreference,
    pub monitors: BTreeMap<String, MonitorOverride>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            workspace_provider: WorkspaceProvider::Native,
            astur: AsturConfig::default(),
            desktop_management: DesktopManagement::default(),
            style: BarStyle::Dots,
            active_color: ActiveColor::Neutral,
            anchor: Anchor::TaskbarLeft,
            offset_x: 12,
            offset_y: 0,
            spacing: Spacing::Regular,
            show_empty_desktops: true,
            show_occupied_indicators: true,
            scroll_to_switch: true,
            launch_at_login: false,
            show_tray_icon: false,
            fallback_keystroke_switch: false,
            font: FontPreference::System,
            monitors: BTreeMap::new(),
        }
    }
}

const KNOWN_TOP_LEVEL_KEYS: &[&str] = &[
    "workspaceProvider",
    "astur",
    "desktopManagement",
    "style",
    "activeColor",
    "anchor",
    "offsetX",
    "offsetY",
    "spacing",
    "showEmptyDesktops",
    "showOccupiedIndicators",
    "scrollToSwitch",
    "launchAtLogin",
    "showTrayIcon",
    "fallbackKeystrokeSwitch",
    "font",
    "monitors",
];

const KNOWN_MONITOR_KEYS: &[&str] = &["enabled", "anchor", "offsetX", "offsetY"];

impl Config {
    pub fn default_json_pretty() -> String {
        serde_json::to_string_pretty(&Config::default())
            .expect("default Config serialization cannot fail")
            + "\n"
    }

    pub fn parse_json_str(input: &str) -> Result<(Config, Vec<String>), String> {
        let value: Value = serde_json::from_str(input).map_err(|e| e.to_string())?;
        let obj = value
            .as_object()
            .ok_or_else(|| "config root must be a JSON object".to_owned())?;

        let mut warnings = Vec::new();
        for key in obj.keys() {
            if !KNOWN_TOP_LEVEL_KEYS.contains(&key.as_str()) {
                warnings.push(format!("unknown config key '{key}' ignored"));
            }
        }

        if let Some(monitors_val) = obj.get("monitors") {
            if let Some(monitors_obj) = monitors_val.as_object() {
                for (mon_key, entry) in monitors_obj {
                    if let Some(entry_obj) = entry.as_object() {
                        for field in entry_obj.keys() {
                            if !KNOWN_MONITOR_KEYS.contains(&field.as_str()) {
                                warnings.push(format!(
                                    "unknown monitor override key 'monitors.{mon_key}.{field}' ignored"
                                ));
                            }
                        }
                    }
                }
            }
        }

        let config: Config = serde_json::from_value(value).map_err(|e| e.to_string())?;
        if config.workspace_provider == WorkspaceProvider::Astur {
            let address = config
                .astur
                .endpoint
                .trim_end_matches('/')
                .strip_prefix("ws://")
                .and_then(|s| s.parse::<std::net::SocketAddr>().ok());
            if !address.is_some_and(|a| a.ip().is_loopback() && a.port() != 0) {
                return Err(
                    "astur.endpoint must be a loopback WebSocket URL such as ws://127.0.0.1:6123"
                        .into(),
                );
            }
        }
        let management = &config.desktop_management;
        if management.switch_modifiers == management.move_modifiers {
            return Err(
                "desktopManagement.switchModifiers and moveModifiers must be different".into(),
            );
        }
        Ok((config, warnings))
    }

    pub fn resolve_for_monitor(
        &self,
        monitor_index: usize,
        device_name: Option<&str>,
    ) -> ResolvedMonitorConfig {
        let mut resolved = ResolvedMonitorConfig {
            enabled: true,
            anchor: self.anchor,
            offset_x: self.offset_x,
            offset_y: self.offset_y,
        };

        let index_key = monitor_index.to_string();
        if let Some(override_cfg) = self.monitors.get(&index_key) {
            apply_override(&mut resolved, override_cfg);
        }

        if let Some(name) = device_name {
            if let Some(override_cfg) = self.monitors.get(name) {
                apply_override(&mut resolved, override_cfg);
            }
        }

        resolved
    }
}

fn apply_override(target: &mut ResolvedMonitorConfig, override_cfg: &MonitorOverride) {
    if let Some(enabled) = override_cfg.enabled {
        target.enabled = enabled;
    }
    if let Some(anchor) = override_cfg.anchor {
        target.anchor = anchor;
    }
    if let Some(offset_x) = override_cfg.offset_x {
        target.offset_x = offset_x;
    }
    if let Some(offset_y) = override_cfg.offset_y {
        target.offset_y = offset_y;
    }
}

pub fn resolve_config_path() -> PathBuf {
    if let Ok(explicit) = env::var("VDESK_BAR_CONFIG") {
        let trimmed = explicit.trim();
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed);
        }
    }

    let base = env::var_os("USERPROFILE")
        .or_else(|| env::var_os("HOME"))
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));

    base.join(".config").join("vdesk-bar").join("config.json")
}

pub fn resolve_config_dir(config_path: &Path) -> PathBuf {
    config_path
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConfigLoadOutcome {
    MissingUsingDefaults,
    Loaded,
    FailedKeptPrevious(String),
}

#[derive(Debug, Clone)]
pub struct ConfigStore {
    path: PathBuf,
    current: Config,
    exists: bool,
    warnings: Vec<String>,
    last_error: Option<String>,
}

impl ConfigStore {
    pub fn new(path: PathBuf) -> Self {
        let mut store = Self {
            path,
            current: Config::default(),
            exists: false,
            warnings: Vec::new(),
            last_error: None,
        };
        let _ = store.reload();
        store
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn config(&self) -> &Config {
        &self.current
    }

    pub fn exists(&self) -> bool {
        self.exists
    }

    pub fn warnings(&self) -> &[String] {
        &self.warnings
    }

    pub fn last_error(&self) -> Option<&str> {
        self.last_error.as_deref()
    }

    pub fn restore_after_error(&mut self, previous: Config, error: String) {
        self.current = previous;
        self.last_error = Some(error);
    }

    pub fn reload(&mut self) -> ConfigLoadOutcome {
        match fs::read_to_string(&self.path) {
            Ok(raw) => {
                self.exists = true;
                match Config::parse_json_str(&raw) {
                    Ok((cfg, warnings)) => {
                        self.current = cfg;
                        self.warnings = warnings;
                        self.last_error = None;
                        ConfigLoadOutcome::Loaded
                    }
                    Err(err) => {
                        self.last_error = Some(err.clone());
                        ConfigLoadOutcome::FailedKeptPrevious(err)
                    }
                }
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                self.exists = false;
                self.current = Config::default();
                self.warnings.clear();
                self.last_error = None;
                ConfigLoadOutcome::MissingUsingDefaults
            }
            Err(err) => {
                let msg = format!("failed to read config: {err}");
                self.last_error = Some(msg.clone());
                ConfigLoadOutcome::FailedKeptPrevious(msg)
            }
        }
    }

    pub fn ensure_default_file(&mut self) -> Result<bool, String> {
        if self.path.exists() {
            return Ok(false);
        }
        if let Some(parent) = self.path.parent() {
            fs::create_dir_all(parent)
                .map_err(|e| format!("failed to create config directory: {e}"))?;
        }
        fs::write(&self.path, Config::default_json_pretty())
            .map_err(|e| format!("failed to write default config: {e}"))?;
        let _ = self.reload();
        Ok(true)
    }

    pub fn set_launch_at_login(&mut self, enabled: bool) -> Result<(), String> {
        self.current.launch_at_login = enabled;
        if self.path.exists() {
            let raw = fs::read_to_string(&self.path).unwrap_or_else(|_| "{}".to_owned());
            if let Ok(mut val) = serde_json::from_str::<Value>(&raw) {
                if let Some(obj) = val.as_object_mut() {
                    obj.insert("launchAtLogin".to_owned(), Value::Bool(enabled));
                    if let Ok(serialized) = serde_json::to_string_pretty(&val) {
                        fs::write(&self.path, serialized + "\n")
                            .map_err(|e| format!("failed to update config: {e}"))?;
                        self.exists = true;
                        self.last_error = None;
                    }
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_config_matches_spec() {
        let cfg = Config::default();
        assert_eq!(cfg.style, BarStyle::Dots);
        assert_eq!(cfg.active_color, ActiveColor::Neutral);
        assert_eq!(cfg.anchor, Anchor::TaskbarLeft);
        assert_eq!(cfg.offset_x, 12);
        assert_eq!(cfg.offset_y, 0);
        assert_eq!(cfg.spacing, Spacing::Regular);
        assert!(cfg.show_empty_desktops);
        assert!(cfg.show_occupied_indicators);
        assert!(cfg.scroll_to_switch);
        assert!(!cfg.launch_at_login);
        assert!(!cfg.show_tray_icon);
        assert!(!cfg.fallback_keystroke_switch);
        assert_eq!(cfg.font, FontPreference::System);
        assert!(cfg.monitors.is_empty());
    }

    #[test]
    fn partial_override_and_unknown_keys_warn_without_failing() {
        let raw = r##"{
            "style": "numbers",
            "activeColor": "#E6E6E6",
            "spacing": "compact",
            "futureOption": 123,
            "monitors": {
                "1": { "anchor": "taskbar-right", "offsetX": 24, "extra": true },
                "\\\\.\\DISPLAY2": { "enabled": false }
            }
        }"##;
        let (cfg, warnings) = Config::parse_json_str(raw).expect("should parse");
        assert_eq!(cfg.style, BarStyle::Numbers);
        assert_eq!(
            cfg.active_color,
            ActiveColor::Hex(RgbColor::new(0xE6, 0xE6, 0xE6))
        );
        assert_eq!(cfg.spacing, Spacing::Compact);
        assert_eq!(cfg.anchor, Anchor::TaskbarLeft);
        assert_eq!(cfg.offset_x, 12);
        assert_eq!(warnings.len(), 2);

        let mon0 = cfg.resolve_for_monitor(0, Some(r"\\.\DISPLAY1"));
        assert!(mon0.enabled);
        assert_eq!(mon0.anchor, Anchor::TaskbarLeft);
        assert_eq!(mon0.offset_x, 12);

        let mon1 = cfg.resolve_for_monitor(1, Some(r"\\.\DISPLAY2"));
        assert!(!mon1.enabled);
        assert_eq!(mon1.anchor, Anchor::TaskbarRight);
        assert_eq!(mon1.offset_x, 24);
    }

    #[test]
    fn workspace_provider_defaults_and_errors() {
        assert_eq!(
            Config::parse_json_str("{}").unwrap().0.workspace_provider,
            WorkspaceProvider::Native
        );
        let (cfg, warnings) = Config::parse_json_str(r#"{"workspaceProvider":"astur"}"#).unwrap();
        assert!(warnings.is_empty());
        assert_eq!(cfg.astur.endpoint, "ws://127.0.0.1:6123");
        assert!(Config::parse_json_str(r#"{"workspaceProvider":"unknown"}"#).is_err());
        assert!(Config::parse_json_str(
            r#"{"workspaceProvider":"astur","astur":{"endpoint":"ws://192.168.1.1:1234"}}"#
        )
        .is_err());
    }

    #[test]
    fn desktop_management_defaults_and_validation() {
        let (cfg, warnings) =
            Config::parse_json_str(r#"{"desktopManagement":{"enabled":true}}"#).unwrap();
        assert!(warnings.is_empty());
        assert!(cfg.desktop_management.enabled);
        assert!(cfg.desktop_management.remove_empty);
        assert_eq!(cfg.desktop_management.switch_modifiers.to_string(), "alt");
        assert_eq!(cfg.desktop_management.move_modifiers.to_string(), "alt+shift");
        assert!(!Config::default().desktop_management.enabled);

        let (roundtrip, _) = Config::parse_json_str(&Config::default_json_pretty()).unwrap();
        assert_eq!(roundtrip, Config::default());

        for rejected in [
            r#"{"switchModifiers":"hyper"}"#,
            r#"{"switchModifiers":"shift"}"#,
            r#"{"switchModifiers":""}"#,
            r#"{"switchModifiers":"Shift + Alt"}"#,
            r#"{"removeEmtpy":false}"#,
        ] {
            let raw = format!(r#"{{"desktopManagement":{rejected}}}"#);
            assert!(Config::parse_json_str(&raw).is_err(), "accepted {raw}");
        }
    }

    #[test]
    fn invalid_json_keeps_previous_valid_config() {
        let dir = env::temp_dir().join(format!(
            "vdesk-core-test-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("config.json");

        // Missing file -> defaults cleanly
        let mut store = ConfigStore::new(path.clone());
        assert!(!store.exists());
        assert_eq!(store.config().style, BarStyle::Dots);
        assert!(store.last_error().is_none());

        // Write valid override
        fs::write(&path, r#"{"style":"names","offsetX":20}"#).unwrap();
        assert_eq!(store.reload(), ConfigLoadOutcome::Loaded);
        assert!(store.exists());
        assert_eq!(store.config().style, BarStyle::Names);
        assert_eq!(store.config().offset_x, 20);

        // Corrupt JSON -> keeps previous valid config
        fs::write(&path, r#"{"style": "broken"#).unwrap();
        let outcome = store.reload();
        assert!(matches!(outcome, ConfigLoadOutcome::FailedKeptPrevious(_)));
        assert_eq!(store.config().style, BarStyle::Names);
        assert_eq!(store.config().offset_x, 20);
        assert!(store.last_error().is_some());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn hex_color_and_font_parsing() {
        assert_eq!(
            RgbColor::parse_hex("#abc"),
            Some(RgbColor::new(0xAA, 0xBB, 0xCC))
        );
        assert_eq!(
            RgbColor::parse_hex("#123456"),
            Some(RgbColor::new(0x12, 0x34, 0x56))
        );
        assert_eq!(RgbColor::parse_hex("123456"), None);
        let (cfg, _) = Config::parse_json_str(r#"{"activeColor":"accent","font":"mono"}"#).unwrap();
        assert_eq!(cfg.active_color, ActiveColor::Accent);
        assert_eq!(cfg.font, FontPreference::Mono);
        assert_eq!(cfg.font.family_name(), "Cascadia Mono");
    }
}
