#![allow(dead_code)]

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use tibia_world::preferences::{HOTKEY_COUNT, HotkeyEntry, TibiaCfg};
use tibia_world::script::ScriptError;

/// One programmable hotkey slot (`F1..F12`, `Shift+F1..F12`, `Ctrl+F1..F12`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HotkeySlot {
    pub text: String,
    pub auto_send: bool,
}

/// Persistent client preferences supporting both native `Tibia.cfg` (35 keys, `\r\n`,
/// case-insensitive, trailing `\n` auto-send hotkeys) and extended Rust options
/// (`hd_enhanced`, `viewport_extended`).
#[derive(Debug, Clone)]
pub struct ClientConfig {
    pub classic_control: bool,
    pub show_light: bool,
    pub show_names: bool,
    pub auto_chase_off: bool,
    pub viewport_extended: bool,
    pub hd_enhanced: bool,
    pub ignored_players: Vec<String>,
    /// 36 slots: `0..12` = F1–F12, `12..24` = Shift+F1–F12, `24..36` = Ctrl+F1–F12.
    pub hotkeys: Vec<HotkeySlot>,
    /// Optional raw `Tibia.cfg` snapshot preserving all 35 native keys on roundtrip.
    pub tibia_cfg: Option<TibiaCfg>,
}

impl Default for ClientConfig {
    fn default() -> Self {
        Self {
            classic_control: true,
            show_light: true,
            show_names: true,
            auto_chase_off: false,
            viewport_extended: false,
            hd_enhanced: false,
            ignored_players: Vec::new(),
            hotkeys: vec![HotkeySlot::default(); HOTKEY_COUNT],
            tibia_cfg: None,
        }
    }
}

impl ClientConfig {
    #[must_use]
    pub fn default_config_dir() -> PathBuf {
        if let Ok(xdg) = std::env::var("XDG_CONFIG_HOME")
            && !xdg.is_empty()
        {
            return PathBuf::from(xdg).join("tibia-rust");
        }
        if let Ok(home) = std::env::var("HOME")
            && !home.is_empty()
        {
            return PathBuf::from(home).join(".config").join("tibia-rust");
        }
        PathBuf::from(".tibia-rust")
    }

    #[must_use]
    pub fn default_path() -> PathBuf {
        Self::default_config_dir().join("client.cfg")
    }

    #[must_use]
    pub fn default_tibia_cfg_path() -> PathBuf {
        Self::default_config_dir().join("Tibia.cfg")
    }

    /// Builds a `ClientConfig` from a parsed native [`TibiaCfg`].
    #[must_use]
    pub fn from_tibia_cfg(tc: &TibiaCfg) -> Self {
        let hotkeys = tc
            .hotkeys
            .iter()
            .map(|hk| HotkeySlot {
                text: hk.text.clone(),
                auto_send: hk.auto_send,
            })
            .collect();
        Self {
            classic_control: tc.classic_control,
            show_light: tc.light_effects,
            show_names: tc.creature_info > 0,
            auto_chase_off: tc.auto_chase_off,
            viewport_extended: false,
            hd_enhanced: false,
            ignored_players: tc.ignore_list.clone(),
            hotkeys,
            tibia_cfg: Some(tc.clone()),
        }
    }

    /// Projects this `ClientConfig` back into a native [`TibiaCfg`].
    #[must_use]
    pub fn to_tibia_cfg(&self) -> TibiaCfg {
        let mut tc = self.tibia_cfg.clone().unwrap_or_default();
        tc.classic_control = self.classic_control;
        tc.light_effects = self.show_light;
        tc.creature_info = if self.show_names { 2 } else { 0 };
        tc.auto_chase_off = self.auto_chase_off;
        tc.ignore_list = self.ignored_players.clone();
        for (i, slot) in self.hotkeys.iter().take(HOTKEY_COUNT).enumerate() {
            tc.hotkeys[i] = HotkeyEntry {
                text: slot.text.clone(),
                auto_send: slot.auto_send,
            };
        }
        tc
    }

    /// Parses native `Tibia.cfg` format (`\r\n`, `#` comments, case-insensitive keys).
    pub fn parse_tibia_cfg(content: &str) -> Result<Self, ScriptError> {
        let tc = TibiaCfg::parse(content)?;
        Ok(Self::from_tibia_cfg(&tc))
    }

    /// Serializes this config in native `Tibia.cfg` format (`\r\n`, 35 keys, trailing `\n` auto-send).
    #[must_use]
    pub fn serialize_tibia_cfg(&self) -> String {
        self.to_tibia_cfg().serialize()
    }

    /// Loads native `Tibia.cfg` from `path`.
    pub fn load_tibia_cfg(path: &Path) -> Result<Self, io::Error> {
        let content = fs::read_to_string(path)?;
        Self::parse_tibia_cfg(&content)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e.to_string()))
    }

    /// Saves native `Tibia.cfg` to `path`.
    pub fn save_tibia_cfg(&self, path: &Path) -> io::Result<()> {
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            fs::create_dir_all(parent)?;
        }
        fs::write(path, self.serialize_tibia_cfg())
    }

    pub fn load_from(path: &Path) -> Self {
        let Ok(content) = fs::read_to_string(path) else {
            return Self::default();
        };
        if looks_like_tibia_cfg(&content, path)
            && let Ok(parsed) = Self::parse_tibia_cfg(&content)
        {
            return parsed;
        }
        Self::parse(&content)
    }

    #[must_use]
    pub fn parse(content: &str) -> Self {
        let mut cfg = Self::default();
        for raw_line in content.lines() {
            let line = raw_line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let Some((k, v)) = line.split_once('=') else {
                continue;
            };
            let k = k.trim();
            let v = v.trim();
            match k {
                "classic_control" => cfg.classic_control = parse_bool(v),
                "show_light" => cfg.show_light = parse_bool(v),
                "show_names" => cfg.show_names = parse_bool(v),
                "auto_chase_off" => cfg.auto_chase_off = parse_bool(v),
                "viewport_extended" => cfg.viewport_extended = parse_bool(v),
                "hd_enhanced" => cfg.hd_enhanced = parse_bool(v),
                "ignored" => {
                    cfg.ignored_players = v
                        .split(',')
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(ToOwned::to_owned)
                        .collect();
                }
                _ if k.starts_with("hotkey.") && k.ends_with(".text") => {
                    if let Some(idx) = parse_hk_index(k, ".text")
                        && let Some(slot) = cfg.hotkeys.get_mut(idx)
                    {
                        slot.text = unescape_val(v);
                    }
                }
                _ if k.starts_with("hotkey.") && k.ends_with(".send") => {
                    if let Some(idx) = parse_hk_index(k, ".send")
                        && let Some(slot) = cfg.hotkeys.get_mut(idx)
                    {
                        slot.auto_send = parse_bool(v);
                    }
                }
                _ => {}
            }
        }
        cfg
    }

    #[must_use]
    pub fn serialize(&self) -> String {
        let mut out = String::new();
        out.push_str("# OpenTibia 7.72 Rust Client configuration\n");
        out.push_str(&format!("classic_control={}\n", self.classic_control));
        out.push_str(&format!("show_light={}\n", self.show_light));
        out.push_str(&format!("show_names={}\n", self.show_names));
        out.push_str(&format!("auto_chase_off={}\n", self.auto_chase_off));
        out.push_str(&format!("viewport_extended={}\n", self.viewport_extended));
        out.push_str(&format!("hd_enhanced={}\n", self.hd_enhanced));
        if !self.ignored_players.is_empty() {
            out.push_str(&format!("ignored={}\n", self.ignored_players.join(",")));
        }
        for (i, hk) in self.hotkeys.iter().enumerate() {
            if !hk.text.is_empty() || hk.auto_send {
                out.push_str(&format!("hotkey.{i}.text={}\n", escape_val(&hk.text)));
                out.push_str(&format!("hotkey.{i}.send={}\n", hk.auto_send));
            }
        }
        out
    }

    pub fn save_to(&self, path: &Path) -> io::Result<()> {
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            fs::create_dir_all(parent)?;
        }
        fs::write(path, self.serialize())
    }
}

fn looks_like_tibia_cfg(content: &str, path: &Path) -> bool {
    if path
        .file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| n.eq_ignore_ascii_case("Tibia.cfg"))
    {
        return true;
    }
    content.contains("ClassicControl")
        || content.contains("LightEffects")
        || content.contains("WindowedMode")
        || content.contains("Hotkey = (")
}

fn parse_bool(s: &str) -> bool {
    matches!(s, "1" | "true" | "yes" | "on")
}

fn parse_hk_index(key: &str, suffix: &str) -> Option<usize> {
    let mid = key.strip_prefix("hotkey.")?.strip_suffix(suffix)?;
    let idx: usize = mid.parse().ok()?;
    (idx < HOTKEY_COUNT).then_some(idx)
}

fn escape_val(s: &str) -> String {
    s.replace('\\', "\\\\").replace('\n', "\\n")
}

fn unescape_val(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.next() {
                Some('n') => out.push('\n'),
                Some('\\') => out.push('\\'),
                Some(other) => out.push(other),
                None => {}
            }
        } else {
            out.push(c);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_roundtrip_preserves_flags_and_hotkeys() {
        let mut cfg = ClientConfig {
            classic_control: false,
            show_light: false,
            show_names: true,
            auto_chase_off: true,
            viewport_extended: true,
            hd_enhanced: true,
            ignored_players: vec!["Spammer".to_owned(), "Troll".to_owned()],
            hotkeys: vec![HotkeySlot::default(); HOTKEY_COUNT],
            tibia_cfg: None,
        };
        cfg.hotkeys[0] = HotkeySlot {
            text: "exura".to_owned(),
            auto_send: true,
        };
        cfg.hotkeys[13] = HotkeySlot {
            text: "utani hur".to_owned(),
            auto_send: false,
        };
        let raw = cfg.serialize();
        let parsed = ClientConfig::parse(&raw);
        assert!(!parsed.classic_control);
        assert!(!parsed.show_light);
        assert!(parsed.auto_chase_off);
        assert!(parsed.viewport_extended);
        assert!(parsed.hd_enhanced);
        assert_eq!(parsed.ignored_players, vec!["Spammer", "Troll"]);
        assert_eq!(parsed.hotkeys[0].text, "exura");
        assert!(parsed.hotkeys[0].auto_send);
        assert_eq!(parsed.hotkeys[13].text, "utani hur");
        assert!(!parsed.hotkeys[13].auto_send);
    }

    #[test]
    fn tibia_cfg_roundtrip_crlf_case_insensitive_and_hotkey_autosend() {
        let mut cfg = ClientConfig {
            classic_control: true,
            show_light: false,
            show_names: true,
            auto_chase_off: true,
            viewport_extended: false,
            hd_enhanced: false,
            ignored_players: vec!["Spammer".to_owned(), "Troll".to_owned()],
            hotkeys: vec![HotkeySlot::default(); HOTKEY_COUNT],
            tibia_cfg: None,
        };
        cfg.hotkeys[0] = HotkeySlot {
            text: "exura".to_owned(),
            auto_send: true,
        };
        cfg.hotkeys[2] = HotkeySlot {
            text: "hi".to_owned(),
            auto_send: false,
        };

        let raw = cfg.serialize_tibia_cfg();
        assert!(raw.contains("\r\n"));
        assert!(raw.contains("Hotkey = (0,\"exura\\n\")\r\n"));
        assert!(raw.contains("Hotkey = (2,\"hi\")\r\n"));

        let parsed = ClientConfig::parse_tibia_cfg(&raw).expect("parse serialized Tibia.cfg");
        assert!(parsed.classic_control);
        assert!(!parsed.show_light);
        assert!(parsed.show_names);
        assert!(parsed.auto_chase_off);
        assert_eq!(parsed.ignored_players, vec!["Spammer", "Troll"]);
        assert_eq!(parsed.hotkeys[0].text, "exura");
        assert!(parsed.hotkeys[0].auto_send);
        assert_eq!(parsed.hotkeys[2].text, "hi");
        assert!(!parsed.hotkeys[2].auto_send);
        assert!(parsed.tibia_cfg.is_some());

        // Case-insensitive keys
        let lower = "classiccontrol = YES\r\nlighteffects = NO\r\nengine = 1\r\n";
        let from_lower = ClientConfig::parse_tibia_cfg(lower).expect("case-insensitive parse");
        assert!(from_lower.classic_control);
        assert!(!from_lower.show_light);
        assert_eq!(from_lower.tibia_cfg.as_ref().unwrap().engine, 1);
    }
}
