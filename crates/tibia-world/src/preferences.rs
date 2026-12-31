//! Native `Tibia.cfg` parser/serializer matching `Preferences.cpp`
//! (`07_control_preferences_script.md` §2.2 & §3.2).
//!
//! Supports `\r\n` line endings, `#` comments, case-insensitive keys, all 35+ keys,
//! and hotkey trailing `\n` encoding for auto-send.

use crate::script::{ScriptError, ScriptReader, ScriptTokenKind, ScriptWriter};

/// Number of native hotkeys (F1..F12, Shift+F1..F12, Ctrl+F1..F12).
pub const HOTKEY_COUNT: usize = 36;
/// Maximum hotkey text length (excluding NUL).
pub const HOTKEY_MAX_LEN: usize = 255;

/// One hotkey entry in `Tibia.cfg`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct HotkeyEntry {
    pub text: String,
    pub auto_send: bool,
}

/// Saved content window `(WindowID, Height)` pair.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ContentWindowPref {
    pub window_id: i32,
    pub height: i32,
}

/// Saved VIP buddy entry in `Tibia.cfg`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BuddyPref {
    pub character_id: i32,
    pub icon: i32,
    pub description: String,
    pub notify_login: bool,
}

/// Native `Tibia.cfg` configuration matching `Tibia.exe` 7.72 `Preferences.cpp`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TibiaCfg {
    pub test_server: bool,
    pub fullscreen_mode: (i32, i32, i32),
    pub windows_mousepointer: bool,
    pub light_effects: bool,
    pub textual_effects: bool,
    pub creature_info: i32,
    /// Tri-state in memory: `0 = false, 1 = true, 2 = unset` (saved as `no` when unset).
    pub no_stretching: u8,
    pub confine_framerate: i32,
    pub hotkeys: [HotkeyEntry; HOTKEY_COUNT],
    pub windowed_mode: (i32, i32, i32, i32, bool),
    pub console_height: i32,
    pub automap_zoom: i32,
    pub content_windows: Vec<ContentWindowPref>,
    pub buddy_sort_methods: [i32; 3],
    pub buddy_hide_offline: bool,
    pub open_dialogs: Vec<i32>,
    pub last_motd: i32,
    pub info_messages: bool,
    pub event_messages: bool,
    pub status_messages: bool,
    pub time_stamps: bool,
    pub private_messages: bool,
    pub open_channels: Vec<i32>,
    pub classic_control: bool,
    pub auto_chase_off: bool,
    pub attack_mode: i32,
    pub chase_mode: i32,
    pub secure_mode: bool,
    pub buddies: Vec<BuddyPref>,
    pub white_list: Vec<String>,
    pub ignore_list: Vec<String>,
    pub known_hints: Vec<i32>,
    pub show_new_hints: bool,
    pub level_bar: bool,
    pub mag_level_bar: bool,
    pub skill_bars: [bool; 7],
    /// Graphics engine: `-1 = auto, 0 = DX5, 1 = OpenGL, 2 = DX9`.
    pub engine: i32,
}

impl Default for TibiaCfg {
    fn default() -> Self {
        Self {
            test_server: false,
            fullscreen_mode: (0, 0, 0),
            windows_mousepointer: true,
            light_effects: true,
            textual_effects: true,
            creature_info: 2,
            no_stretching: 2,
            confine_framerate: 0,
            hotkeys: std::array::from_fn(|_| HotkeyEntry::default()),
            windowed_mode: (0, 0, 600, 400, false),
            console_height: 0,
            automap_zoom: 2,
            content_windows: Vec::new(),
            buddy_sort_methods: [2, 1, 0],
            buddy_hide_offline: false,
            open_dialogs: Vec::new(),
            last_motd: 0,
            info_messages: false,
            event_messages: true,
            status_messages: false,
            time_stamps: false,
            private_messages: true,
            open_channels: Vec::new(),
            classic_control: false,
            auto_chase_off: true,
            attack_mode: 2,
            chase_mode: 0,
            secure_mode: true,
            buddies: Vec::new(),
            white_list: Vec::new(),
            ignore_list: Vec::new(),
            known_hints: Vec::new(),
            show_new_hints: true,
            level_bar: true,
            mag_level_bar: true,
            skill_bars: [true; 7],
            engine: -1,
        }
    }
}

impl TibiaCfg {
    /// Parses a `Tibia.cfg` document (case-insensitive keys, `#` comments).
    pub fn parse(input: &str) -> Result<Self, ScriptError> {
        let mut cfg = Self::default();
        let mut r = ScriptReader::new(input);

        while r.next_token()? != ScriptTokenKind::Eof {
            if r.token_type != ScriptTokenKind::Identifier {
                return Err(ScriptError::Expected {
                    line: r.line,
                    expected: "Identifier",
                });
            }
            let key = r.string.clone();
            r.read_special('=')?;

            match key.as_str() {
                "testserver" => cfg.test_server = read_yes_no(&mut r)?,
                "serveraddress" => {
                    let _ = r.read_string()?;
                }
                "serverport" => {
                    let _ = r.read_number()?;
                }
                "fullscreenmode" => {
                    r.read_special('(')?;
                    let w = r.read_number()?;
                    r.read_special(',')?;
                    let h = r.read_number()?;
                    r.read_special(',')?;
                    let bpp = r.read_number()?;
                    r.read_special(')')?;
                    cfg.fullscreen_mode = (w, h, bpp);
                }
                "windowsmousepointer" => cfg.windows_mousepointer = read_yes_no(&mut r)?,
                "lighteffects" => cfg.light_effects = read_yes_no(&mut r)?,
                "textualeffects" => cfg.textual_effects = read_yes_no(&mut r)?,
                "creatureinfo" => cfg.creature_info = r.read_number()?,
                "nostretching" => cfg.no_stretching = u8::from(read_yes_no(&mut r)?),
                "confineframerate" => cfg.confine_framerate = r.read_number()?,
                "hotkey" => {
                    r.read_special('(')?;
                    let idx = r.read_number()?;
                    r.read_special(',')?;
                    let raw = r.read_string()?;
                    r.read_special(')')?;
                    if (0..HOTKEY_COUNT as i32).contains(&idx) {
                        let (text, auto_send) = if let Some(stripped) = raw.strip_suffix('\n') {
                            (stripped.replace('\n', " "), true)
                        } else {
                            (raw.replace('\n', " "), false)
                        };
                        let text: String = text.chars().take(HOTKEY_MAX_LEN).collect();
                        cfg.hotkeys[idx as usize] = HotkeyEntry { text, auto_send };
                    }
                }
                "windowedmode" => {
                    r.read_special('(')?;
                    let x = r.read_number()?;
                    r.read_special(',')?;
                    let y = r.read_number()?;
                    r.read_special(',')?;
                    let w = r.read_number()?;
                    r.read_special(',')?;
                    let h = r.read_number()?;
                    r.read_special(',')?;
                    let maximized = read_yes_no(&mut r)?;
                    r.read_special(')')?;
                    cfg.windowed_mode = (x, y, w, h, maximized);
                }
                "consoleheight" => cfg.console_height = r.read_number()?,
                "automapzoom" => cfg.automap_zoom = r.read_number()?,
                "contentwindow" => {
                    r.read_special('(')?;
                    let window_id = r.read_number()?;
                    r.read_special(',')?;
                    let height = r.read_number()?;
                    r.read_special(')')?;
                    cfg.content_windows.push(ContentWindowPref { window_id, height });
                }
                "buddysortmethods" => {
                    r.read_special('(')?;
                    let a = r.read_number()?;
                    r.read_special(',')?;
                    let b = r.read_number()?;
                    r.read_special(',')?;
                    let c = r.read_number()?;
                    r.read_special(')')?;
                    cfg.buddy_sort_methods = [a, b, c];
                }
                "buddyhideoffline" => cfg.buddy_hide_offline = read_yes_no(&mut r)?,
                "opendialogs" => {
                    let id = r.read_number()?;
                    if !cfg.open_dialogs.contains(&id) {
                        cfg.open_dialogs.push(id);
                    }
                }
                "lastmotd" => cfg.last_motd = r.read_number()?,
                "infomessages" => cfg.info_messages = read_yes_no(&mut r)?,
                "eventmessages" => cfg.event_messages = read_yes_no(&mut r)?,
                "loginmessages" => {
                    let _ = r.read_identifier()?;
                }
                "statusmessages" => cfg.status_messages = read_yes_no(&mut r)?,
                "timestamps" => cfg.time_stamps = read_yes_no(&mut r)?,
                "privatemessages" => cfg.private_messages = read_yes_no(&mut r)?,
                "openchannel" => cfg.open_channels.push(r.read_number()?),
                "classiccontrol" => cfg.classic_control = read_yes_no(&mut r)?,
                "autochaseoff" => cfg.auto_chase_off = read_yes_no(&mut r)?,
                "attackmode" => cfg.attack_mode = r.read_number()?,
                "chasemode" => {
                    let val = r.read_number()?;
                    cfg.chase_mode = if val == 2 { 0 } else { val };
                }
                "securemode" => cfg.secure_mode = r.read_number()? == 1,
                "buddy" => {
                    r.read_special('(')?;
                    let character_id = r.read_number()?;
                    r.read_special(',')?;
                    let icon = r.read_number()?;
                    r.read_special(',')?;
                    let description = r.read_string()?;
                    r.read_special(',')?;
                    let notify_login = read_yes_no(&mut r)?;
                    r.read_special(')')?;
                    cfg.buddies.push(BuddyPref {
                        character_id,
                        icon,
                        description,
                        notify_login,
                    });
                }
                "white" => cfg.white_list = read_string_list(&mut r)?,
                "ignore" => cfg.ignore_list = read_string_list(&mut r)?,
                "knownhints" => cfg.known_hints = read_int_list(&mut r)?,
                "shownewhints" => cfg.show_new_hints = read_yes_no(&mut r)?,
                "levelbar" => cfg.level_bar = read_yes_no(&mut r)?,
                "maglevelbar" => cfg.mag_level_bar = read_yes_no(&mut r)?,
                "skillbars" => {
                    cfg.skill_bars = [false; 7];
                    for idx in read_int_list(&mut r)? {
                        if (0..7).contains(&idx) {
                            cfg.skill_bars[idx as usize] = true;
                        }
                    }
                }
                "engine" => cfg.engine = r.read_number()?,
                _ => {
                    return Err(ScriptError::Expected {
                        line: r.line,
                        expected: "known Tibia.cfg key",
                    });
                }
            }
        }

        Ok(cfg)
    }

    /// Serializes this configuration into native `Tibia.cfg` format (`\r\n` endings).
    #[must_use]
    pub fn serialize(&self) -> String {
        let mut w = ScriptWriter::new();
        w.write_comment("Tibia - graphical Multi-User-Dungeon");
        w.write_comment("DO NOT EDIT THIS FILE");
        w.write_newline();

        write_bool_kv(&mut w, "TestServer", self.test_server);
        if self.fullscreen_mode.0 != 0 {
            w.write_raw(&format!(
                "FullscreenMode = ({},{},{})\r\n",
                self.fullscreen_mode.0, self.fullscreen_mode.1, self.fullscreen_mode.2
            ));
        }
        write_bool_kv(&mut w, "WindowsMousepointer", self.windows_mousepointer);
        write_bool_kv(&mut w, "LightEffects", self.light_effects);
        write_bool_kv(&mut w, "TextualEffects", self.textual_effects);
        w.write_raw(&format!("CreatureInfo = {}\r\n", self.creature_info));
        write_bool_kv(&mut w, "NoStretching", self.no_stretching == 1);
        w.write_raw(&format!("ConfineFramerate = {}\r\n", self.confine_framerate));

        for (idx, hk) in self.hotkeys.iter().enumerate() {
            if hk.text.is_empty() {
                continue;
            }
            w.write_raw(&format!("Hotkey = ({idx},"));
            if hk.auto_send {
                w.write_string(&format!("{}\n", hk.text));
            } else {
                w.write_string(&hk.text);
            }
            w.write_raw(")\r\n");
        }

        w.write_raw(&format!(
            "WindowedMode = ({},{},{},{},{})\r\n",
            self.windowed_mode.0,
            self.windowed_mode.1,
            self.windowed_mode.2,
            self.windowed_mode.3,
            if self.windowed_mode.4 { "yes" } else { "no" }
        ));
        w.write_raw(&format!("ConsoleHeight = {}\r\n", self.console_height));
        w.write_raw(&format!("AutomapZoom = {}\r\n", self.automap_zoom));
        for cw in &self.content_windows {
            w.write_raw(&format!(
                "ContentWindow = ({},{})\r\n",
                cw.window_id, cw.height
            ));
        }
        w.write_raw(&format!(
            "BuddySortmethods = ({},{},{})\r\n",
            self.buddy_sort_methods[0], self.buddy_sort_methods[1], self.buddy_sort_methods[2]
        ));
        write_bool_kv(&mut w, "BuddyHideOffline", self.buddy_hide_offline);
        for &d in &self.open_dialogs {
            w.write_raw(&format!("OpenDialogs = {d}\r\n"));
        }
        w.write_raw(&format!("LastMotD = {}\r\n", self.last_motd));
        write_bool_kv(&mut w, "InfoMessages", self.info_messages);
        write_bool_kv(&mut w, "EventMessages", self.event_messages);
        write_bool_kv(&mut w, "StatusMessages", self.status_messages);
        write_bool_kv(&mut w, "TimeStamps", self.time_stamps);
        write_bool_kv(&mut w, "PrivateMessages", self.private_messages);
        for &ch in &self.open_channels {
            w.write_raw(&format!("OpenChannel = {ch}\r\n"));
        }
        write_bool_kv(&mut w, "ClassicControl", self.classic_control);
        write_bool_kv(&mut w, "AutoChaseOff", self.auto_chase_off);
        w.write_raw(&format!("AttackMode = {}\r\n", self.attack_mode));
        w.write_raw(&format!("ChaseMode = {}\r\n", self.chase_mode));
        w.write_raw(&format!(
            "SecureMode = {}\r\n",
            i32::from(self.secure_mode)
        ));
        for b in &self.buddies {
            if b.character_id == 0 {
                continue;
            }
            w.write_raw(&format!("Buddy = ({},{},", b.character_id, b.icon));
            w.write_string(&b.description);
            w.write_raw(&format!(
                ",{})\r\n",
                if b.notify_login { "yes" } else { "no" }
            ));
        }

        write_string_list_kv(&mut w, "White", &self.white_list);
        write_string_list_kv(&mut w, "Ignore", &self.ignore_list);
        write_int_list_kv(&mut w, "KnownHints", &self.known_hints);
        write_bool_kv(&mut w, "ShowNewHints", self.show_new_hints);
        write_bool_kv(&mut w, "LevelBar", self.level_bar);
        write_bool_kv(&mut w, "MagLevelBar", self.mag_level_bar);

        let skills: Vec<i32> = self
            .skill_bars
            .iter()
            .enumerate()
            .filter_map(|(i, &on)| on.then_some(i as i32))
            .collect();
        write_int_list_kv(&mut w, "SkillBars", &skills);
        w.write_raw(&format!("Engine = {}\r\n", self.engine));
        w.finish()
    }
}

fn read_yes_no(r: &mut ScriptReader<'_>) -> Result<bool, ScriptError> {
    Ok(r.read_identifier()? == "yes")
}

fn read_string_list(r: &mut ScriptReader<'_>) -> Result<Vec<String>, ScriptError> {
    r.read_special('{')?;
    let mut out = Vec::new();
    loop {
        match r.next_token()? {
            ScriptTokenKind::Special if r.special == '}' => break,
            ScriptTokenKind::String => {
                out.push(r.string.clone());
                match r.next_token()? {
                    ScriptTokenKind::Special if r.special == ',' => continue,
                    ScriptTokenKind::Special if r.special == '}' => break,
                    _ => {
                        return Err(ScriptError::Expected {
                            line: r.line,
                            expected: "',' or '}'",
                        });
                    }
                }
            }
            _ => {
                return Err(ScriptError::Expected {
                    line: r.line,
                    expected: "String or '}'",
                });
            }
        }
    }
    Ok(out)
}

fn read_int_list(r: &mut ScriptReader<'_>) -> Result<Vec<i32>, ScriptError> {
    r.read_special('{')?;
    let mut out = Vec::new();
    loop {
        match r.next_token()? {
            ScriptTokenKind::Special if r.special == '}' => break,
            ScriptTokenKind::Number => {
                out.push(r.number);
                match r.next_token()? {
                    ScriptTokenKind::Special if r.special == ',' => continue,
                    ScriptTokenKind::Special if r.special == '}' => break,
                    _ => {
                        return Err(ScriptError::Expected {
                            line: r.line,
                            expected: "',' or '}'",
                        });
                    }
                }
            }
            _ => {
                return Err(ScriptError::Expected {
                    line: r.line,
                    expected: "Number or '}'",
                });
            }
        }
    }
    Ok(out)
}

fn write_bool_kv(w: &mut ScriptWriter, key: &str, v: bool) {
    w.write_ident(key);
    w.write_raw(" = ");
    w.write_bool(v);
    w.write_newline();
}

fn write_string_list_kv(w: &mut ScriptWriter, key: &str, items: &[String]) {
    w.write_ident(key);
    w.write_raw(" = {");
    for (i, s) in items.iter().enumerate() {
        if i > 0 {
            w.write_special(',');
        }
        w.write_string(s);
    }
    w.write_special('}');
    w.write_newline();
}

fn write_int_list_kv(w: &mut ScriptWriter, key: &str, items: &[i32]) {
    w.write_ident(key);
    w.write_raw(" = {");
    for (i, n) in items.iter().enumerate() {
        if i > 0 {
            w.write_special(',');
        }
        w.write_number(*n);
    }
    w.write_special('}');
    w.write_newline();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tibia_cfg_roundtrip_and_case_insensitive_hotkeys() {
        let mut cfg = TibiaCfg {
            test_server: true,
            fullscreen_mode: (1024, 768, 32),
            classic_control: true,
            engine: 1,
            no_stretching: 1,
            white_list: vec!["Alice".to_owned(), "Bob".to_owned()],
            ignore_list: vec!["Spammer".to_owned()],
            known_hints: vec![1, 3, 7],
            buddies: vec![BuddyPref {
                character_id: 42,
                icon: 2,
                description: "Guild mate".to_owned(),
                notify_login: true,
            }],
            content_windows: vec![ContentWindowPref {
                window_id: 3,
                height: 120,
            }],
            ..TibiaCfg::default()
        };
        cfg.hotkeys[0] = HotkeyEntry {
            text: "exura".to_owned(),
            auto_send: true,
        };
        cfg.hotkeys[1] = HotkeyEntry {
            text: "utani hur".to_owned(),
            auto_send: false,
        };
        cfg.skill_bars[0] = false;

        let encoded = cfg.serialize();
        assert!(encoded.contains("\r\n"));
        assert!(encoded.contains("Hotkey = (0,\"exura\\n\")\r\n"));
        assert!(encoded.contains("Hotkey = (1,\"utani hur\")\r\n"));

        let decoded = TibiaCfg::parse(&encoded).expect("roundtrip parse");
        assert_eq!(decoded, cfg);

        // Verify case-insensitive parsing and legacy keys ignored.
        let mixed = "classiccontrol = YES\r\nserveraddress = \"example.com\"\r\nserverport = 7171\r\nloginmessages = yes\r\n";
        let legacy = TibiaCfg::parse(mixed).expect("legacy parse");
        assert!(legacy.classic_control);
    }
}
