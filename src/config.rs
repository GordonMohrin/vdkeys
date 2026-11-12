//! Configuration in %APPDATA%\vdkeys\config.toml.
//!
//! The settings UI rewrites the whole file (with comments); editing it by
//! hand still works. Invalid entries are logged and skipped, and fall back
//! to the default.

use std::fmt::Write as _;
use std::fs;
use std::path::PathBuf;

use crate::hotkey::{Hotkey, MOD_ALT, MOD_SHIFT, MOD_WIN};
use crate::{error, info};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    /// Switch to desktop N (1-based).
    Switch(u32),
    /// Move the active window to desktop N and follow it.
    MoveFollow(u32),
    /// Move the active window to desktop N without switching.
    Move(u32),
    /// Pin the active window to all desktops, or unpin it.
    TogglePin,
}

pub const DESKTOPS: u32 = 10;

impl Action {
    /// All actions in a fixed order (the UI and the file use it too).
    pub fn all() -> Vec<Action> {
        let mut all: Vec<Action> = (1..=DESKTOPS).map(Action::Switch).collect();
        all.extend((1..=DESKTOPS).map(Action::MoveFollow));
        all.extend((1..=DESKTOPS).map(Action::Move));
        all.push(Action::TogglePin);
        all
    }

    pub fn label(&self) -> String {
        match self {
            Action::Switch(n) => format!("Switch to desktop {n}"),
            Action::MoveFollow(n) => format!("Move window to desktop {n} and follow"),
            Action::Move(n) => format!("Move window to desktop {n}"),
            Action::TogglePin => "Pin/unpin window on all desktops".into(),
        }
    }

    pub fn default_hotkey(&self) -> Hotkey {
        // Win+1…9 = desktop 1–9, Win+0 = desktop 10.
        let digit = |n: u32| if n == 10 { b'0' } else { b'0' + n as u8 };
        match *self {
            Action::Switch(n) => Hotkey { mods: MOD_WIN, vk: digit(n) },
            Action::MoveFollow(n) => Hotkey { mods: MOD_WIN | MOD_SHIFT, vk: digit(n) },
            Action::Move(n) => Hotkey { mods: MOD_WIN | MOD_ALT, vk: digit(n) },
            Action::TogglePin => Hotkey { mods: MOD_WIN | MOD_SHIFT, vk: b'P' },
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Config {
    pub auto_create: bool,
    /// Each action exactly once, in the order of `Action::all()`.
    pub hotkeys: Vec<(Action, Option<Hotkey>)>,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            auto_create: true,
            hotkeys: Action::all().into_iter().map(|a| (a, Some(a.default_hotkey()))).collect(),
        }
    }
}

impl Config {
    pub fn bindings(&self) -> Vec<(Hotkey, Action)> {
        self.hotkeys.iter().filter_map(|&(a, h)| Some((h?, a))).collect()
    }

    pub fn set(&mut self, action: Action, hotkey: Option<Hotkey>) {
        if let Some(entry) = self.hotkeys.iter_mut().find(|(a, _)| *a == action) {
            entry.1 = hotkey;
        }
    }

    /// Duplicate hotkeys: ones set in the file beat defaults, otherwise the
    /// first one wins; later ones are removed.
    fn dedupe(&mut self, explicit: &[Action], warn: &mut Vec<String>) {
        let mut seen: Vec<(Hotkey, Action)> = Vec::new();
        let (set, defaulted): (Vec<_>, Vec<_>) =
            self.hotkeys.iter_mut().partition(|(action, _)| explicit.contains(action));
        for (action, hotkey) in set.into_iter().chain(defaulted) {
            let Some(h) = *hotkey else { continue };
            if let Some((_, first)) = seen.iter().find(|(s, _)| *s == h) {
                warn.push(format!(
                    "{h} is assigned twice ({} and {}), removed from the latter",
                    first.label(),
                    action.label()
                ));
                *hotkey = None;
            } else {
                seen.push((h, *action));
            }
        }
    }
}

pub fn path() -> Option<PathBuf> {
    std::env::var_os("APPDATA").map(|d| PathBuf::from(d).join("vdkeys").join("config.toml"))
}

/// Reads the file; creates it with defaults on first start.
/// Also returns warnings about skipped entries. `Err` only if the
/// whole file is unreadable (e.g. a syntax error).
pub fn load() -> Result<(Config, Vec<String>), String> {
    let Some(path) = path() else { return Err("APPDATA is not set".into()) };
    match fs::read_to_string(&path) {
        Ok(text) => parse(&text),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            let cfg = Config::default();
            match save(&cfg) {
                Ok(()) => info!("Config file created: {}", path.display()),
                Err(e) => error!("Create config file: {e}"),
            }
            Ok((cfg, Vec::new()))
        }
        Err(e) => Err(format!("{}: {e}", path.display())),
    }
}

pub fn parse(text: &str) -> Result<(Config, Vec<String>), String> {
    let table: toml::Table =
        text.parse().map_err(|e: toml::de::Error| format!("config.toml: {}", e.message().trim()))?;
    let mut cfg = Config::default();
    let mut warn = Vec::new();
    let mut explicit = Vec::new();
    for (key, value) in &table {
        match key.as_str() {
            "auto_create_desktops" => match value.as_bool() {
                Some(b) => cfg.auto_create = b,
                None => warn.push("auto_create_desktops must be true or false".into()),
            },
            "hotkeys" => match value.as_table() {
                Some(t) => parse_hotkeys(t, &mut cfg, &mut explicit, &mut warn),
                None => warn.push("[hotkeys] must be a table".into()),
            },
            other => warn.push(format!("unknown entry \"{other}\" skipped")),
        }
    }
    cfg.dedupe(&explicit, &mut warn);
    Ok((cfg, warn))
}

fn parse_hotkeys(table: &toml::Table, cfg: &mut Config, explicit: &mut Vec<Action>, warn: &mut Vec<String>) {
    for (key, value) in table {
        let make: fn(u32) -> Action = match key.as_str() {
            "switch" => Action::Switch,
            "move_and_switch" => Action::MoveFollow,
            "move" => Action::Move,
            "toggle_pin" => {
                set_from_value(cfg, Action::TogglePin, value, explicit, warn);
                continue;
            }
            other => {
                warn.push(format!("unknown hotkey entry \"{other}\" skipped"));
                continue;
            }
        };
        let Some(list) = value.as_array() else {
            warn.push(format!("hotkeys.{key} must be a list"));
            continue;
        };
        if list.len() > DESKTOPS as usize {
            warn.push(format!("hotkeys.{key} has more than {DESKTOPS} entries, the rest are ignored"));
        }
        for (i, v) in list.iter().take(DESKTOPS as usize).enumerate() {
            set_from_value(cfg, make(i as u32 + 1), v, explicit, warn);
        }
    }
}

fn set_from_value(
    cfg: &mut Config,
    action: Action,
    value: &toml::Value,
    explicit: &mut Vec<Action>,
    warn: &mut Vec<String>,
) {
    let Some(s) = value.as_str() else {
        warn.push(format!("{} – hotkey must be a string, keeping default", action.label()));
        return;
    };
    if s.trim().is_empty() {
        cfg.set(action, None);
        explicit.push(action);
        return;
    }
    match Hotkey::parse(s) {
        Ok(h) => {
            cfg.set(action, Some(h));
            explicit.push(action);
        }
        Err(e) => warn.push(format!("{} – {e}, keeping default", action.label())),
    }
}

pub fn save(cfg: &Config) -> Result<(), String> {
    let path = path().ok_or("APPDATA is not set")?;
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    // Don't silently replace a broken file (syntax error): back up the manual edits.
    if let Ok(old) = fs::read_to_string(&path)
        && parse(&old).is_err()
    {
        let bak = path.with_extension("toml.bak");
        match fs::copy(&path, &bak) {
            Ok(_) => info!("Broken config file backed up: {}", bak.display()),
            Err(e) => error!("Back up {}: {e}", bak.display()),
        }
    }
    // Write to a sibling file first, then replace: never half-written.
    let tmp = path.with_extension("toml.tmp");
    fs::write(&tmp, render(cfg)).map_err(|e| format!("{}: {e}", tmp.display()))?;
    fs::rename(&tmp, &path).map_err(|e| format!("{}: {e}", path.display()))
}

pub fn render(cfg: &Config) -> String {
    let list = |make: fn(u32) -> Action| {
        let items: Vec<String> = (1..=DESKTOPS)
            .map(|n| {
                let h = cfg.hotkeys.iter().find(|(a, _)| *a == make(n)).and_then(|(_, h)| *h);
                format!("\"{}\"", h.map(|h| h.to_string()).unwrap_or_default())
            })
            .collect();
        format!("[{}]", items.join(", "))
    };
    let pin = cfg
        .hotkeys
        .iter()
        .find(|(a, _)| *a == Action::TogglePin)
        .and_then(|(_, h)| *h)
        .map(|h| h.to_string())
        .unwrap_or_default();

    let mut s = String::new();
    let _ = write!(
        s,
        r#"# vdkeys – configuration
#
# Saved by "Settings…" in the tray menu. You can also edit it by hand;
# then choose "Reload config" in the tray menu.
#
# Hotkeys: modifiers Win, Ctrl, Alt, Shift plus exactly one key,
# e.g. "Win+Shift+3". At least Win, Ctrl or Alt is required.
# Keys: 0–9, A–Z, F1–F24, Num0–Num9, Left, Right, Up, Down, Home, End, PageUp,
# PageDown, Insert, Delete, Space, Tab, Enter, Backspace, Esc, Pause, Plus, Minus,
# Comma, Period and VK_xx for any virtual key code (hex).
# "" = no hotkey for this action.

# Create missing desktops when the target number is higher than the desktop count.
auto_create_desktops = {auto}

[hotkeys]
# Switch to desktop 1 … 10
switch = {switch}

# Move the active window to desktop 1 … 10 and follow it
move_and_switch = {move_and_switch}

# Move the active window to desktop 1 … 10 without switching
move = {mv}

# Pin the active window to all desktops, or unpin it
toggle_pin = "{pin}"
"#,
        auto = cfg.auto_create,
        switch = list(Action::Switch),
        move_and_switch = list(Action::MoveFollow),
        mv = list(Action::Move),
    );
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_round_trips() {
        let cfg = Config::default();
        assert_eq!(parse(&render(&cfg)), Ok((cfg, Vec::new())));
    }

    #[test]
    fn edited_round_trips() {
        let mut cfg = Config { auto_create: false, ..Default::default() };
        cfg.set(Action::Switch(3), None);
        cfg.set(Action::TogglePin, Some(Hotkey::parse("Ctrl+Alt+F9").unwrap()));
        assert_eq!(parse(&render(&cfg)), Ok((cfg, Vec::new())));
    }

    #[test]
    fn bad_entries_are_skipped() {
        let text = r#"
            auto_create_desktops = "yes"
            unknown = 1
            [hotkeys]
            switch = ["Win+F1", 5, "Bogus", ""]
            move = "not a list"
            toggle_pin = "Win+Shift+P"
        "#;
        let (cfg, warn) = parse(text).unwrap();
        let get = |a| cfg.hotkeys.iter().find(|(x, _)| *x == a).unwrap().1;
        assert!(cfg.auto_create);
        assert_eq!(get(Action::Switch(1)), Some(Hotkey::parse("Win+F1").unwrap()));
        assert_eq!(get(Action::Switch(2)), Some(Action::Switch(2).default_hotkey()));
        assert_eq!(get(Action::Switch(3)), Some(Action::Switch(3).default_hotkey()));
        assert_eq!(get(Action::Switch(4)), None);
        assert_eq!(get(Action::Move(1)), Some(Action::Move(1).default_hotkey()));
        assert_eq!(warn.len(), 5, "{warn:?}");
    }

    #[test]
    fn duplicates_keep_first() {
        let text = r#"
            [hotkeys]
            switch = ["Win+Shift+P"]
        "#;
        let (cfg, warn) = parse(text).unwrap();
        let get = |a| cfg.hotkeys.iter().find(|(x, _)| *x == a).unwrap().1;
        assert_eq!(get(Action::Switch(1)), Some(Hotkey::parse("Win+Shift+P").unwrap()));
        assert_eq!(get(Action::TogglePin), None);
        assert_eq!(warn.len(), 1, "{warn:?}");
    }

    #[test]
    fn explicit_beats_default() {
        let text = r#"
            [hotkeys]
            toggle_pin = "Win+1"
        "#;
        let (cfg, warn) = parse(text).unwrap();
        let get = |a| cfg.hotkeys.iter().find(|(x, _)| *x == a).unwrap().1;
        assert_eq!(get(Action::TogglePin), Some(Hotkey::parse("Win+1").unwrap()));
        assert_eq!(get(Action::Switch(1)), None);
        assert_eq!(warn.len(), 1, "{warn:?}");
    }

    #[test]
    fn syntax_error_is_err() {
        assert!(parse("auto_create_desktops = ").is_err());
    }
}
