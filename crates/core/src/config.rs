//! Settings: one short text file, editable by hand.

use crate::geom::{Rect, rect};
use crate::input::{Key, Mods, Prefs};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Choice {
    Auto,
    A,
    B,
}

impl Choice {
    fn word(self, a: &'static str, b: &'static str) -> &'static str {
        match self {
            Choice::Auto => "auto",
            Choice::A => a,
            Choice::B => b,
        }
    }
    fn read(s: &str, a: &str, b: &str) -> Choice {
        if s == a {
            Choice::A
        } else if s == b {
            Choice::B
        } else {
            Choice::Auto
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Hotkey {
    pub mods: Mods,
    /// Ctrl on a Mac, the Windows or Super key elsewhere.
    pub meta: bool,
    pub key: Key,
}

impl Hotkey {
    pub fn parse(s: &str) -> Option<Hotkey> {
        let mut h = Hotkey { mods: Mods::default(), meta: false, key: Key::Other };
        for part in s.split('+').map(str::trim) {
            match part.to_ascii_lowercase().as_str() {
                "ctrl" | "cmd" | "⌘" => h.mods.ctrl = true,
                "shift" => h.mods.shift = true,
                "alt" | "option" => h.mods.alt = true,
                "super" | "win" | "control" => h.meta = true,
                "print" | "printscreen" => h.key = Key::Print,
                "space" => h.key = Key::Space,
                p if p.len() > 1 && p.starts_with('f') => h.key = Key::F(p[1..].parse().ok().filter(|n| (1..=24).contains(n))?),
                p if p.chars().count() == 1 => h.key = Key::Char(p.chars().next()?),
                _ => return None,
            }
        }
        (h.key != Key::Other).then_some(h)
    }

    pub fn show(&self) -> String {
        let mac = cfg!(target_os = "macos");
        let mut s = String::new();
        let mut add = |on: bool, mac_name: &str, name: &str| {
            if on {
                s.push_str(if mac { mac_name } else { name });
                if !mac {
                    s.push('+');
                }
            }
        };
        add(self.meta, "⌃", if cfg!(windows) { "Win" } else { "Super" });
        add(self.mods.alt, "⌥", "Alt");
        add(self.mods.shift && mac, "⇧", "Shift");
        add(self.mods.ctrl, "⌘", "Ctrl");
        add(self.mods.shift && !mac, "⇧", "Shift");
        match self.key {
            Key::Char(c) => s.extend(c.to_uppercase()),
            Key::F(n) => s.push_str(&format!("F{n}")),
            Key::Print => s.push_str("PrtSc"),
            Key::Space => s.push_str("Space"),
            _ => {}
        }
        s
    }

    fn store(&self) -> String {
        let mut v = Vec::new();
        for (on, n) in [(self.meta, "super"), (self.mods.ctrl, "ctrl"), (self.mods.alt, "alt"), (self.mods.shift, "shift")] {
            if on {
                v.push(n.to_string());
            }
        }
        v.push(match self.key {
            Key::Char(c) => c.to_string(),
            Key::F(n) => format!("f{n}"),
            Key::Print => "print".into(),
            _ => "space".into(),
        });
        v.join("+")
    }

    /// A lone letter would be stolen from every other program.
    pub fn is_safe(&self) -> bool {
        matches!(self.key, Key::F(_) | Key::Print) || self.mods.ctrl || self.mods.alt || self.meta
    }
}

/// Things a global shortcut can start.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Job {
    Shot,
    PinClipboard,
    Scroll,
    Ocr,
    Screen,
}

pub const JOBS: [Job; 5] = [Job::Shot, Job::PinClipboard, Job::Scroll, Job::Ocr, Job::Screen];

impl Job {
    pub fn word(self) -> &'static str {
        match self {
            Job::Shot => "shot",
            Job::PinClipboard => "pin",
            Job::Scroll => "scroll",
            Job::Ocr => "ocr",
            Job::Screen => "screen",
        }
    }
}

#[derive(Clone, PartialEq, Debug)]
pub struct Config {
    pub keys: [Option<Hotkey>; 5],
    /// Empty: the system's picture folder.
    pub folder: String,
    pub jpeg: bool,
    pub save_copies: bool,
    pub autostart: bool,
    pub language: Choice,
    pub theme: Choice,
    pub prefs: Prefs,
    pub last_area: Option<Rect>,
    pub seen_help: bool,
}

impl Default for Config {
    fn default() -> Config {
        Config {
            keys: [Hotkey::parse("ctrl+shift+1"), Hotkey::parse("ctrl+shift+2"), None, None, None],
            folder: String::new(),
            jpeg: false,
            save_copies: false,
            autostart: false,
            language: Choice::Auto,
            theme: Choice::Auto,
            prefs: Prefs::default(),
            last_area: None,
            seen_help: false,
        }
    }
}

impl Config {
    pub fn parse(text: &str) -> Config {
        let mut c = Config::default();
        for line in text.lines() {
            let Some((k, v)) = line.split_once('=') else {
                continue;
            };
            let (k, v) = (k.trim(), v.trim());
            if let Some(job) = k.strip_prefix("key.") {
                if let Some(i) = JOBS.iter().position(|j| j.word() == job) {
                    c.keys[i] = Hotkey::parse(v);
                }
                continue;
            }
            match k {
                "folder" => c.folder = v.into(),
                "format" => c.jpeg = v == "jpg",
                "save_copies" => c.save_copies = v == "yes",
                "autostart" => c.autostart = v == "yes",
                "language" => c.language = Choice::read(v, "zh", "en"),
                "theme" => c.theme = Choice::read(v, "light", "dark"),
                "tools" => c.prefs = Prefs::from_line(v),
                "seen_help" => c.seen_help = v == "yes",
                "last_area" => {
                    let n: Vec<i32> = v.split(' ').filter_map(|x| x.parse().ok()).collect();
                    if let [x, y, w, h] = n[..] {
                        c.last_area = Some(rect(x, y, w, h));
                    }
                }
                _ => {}
            }
        }
        c
    }

    pub fn store(&self) -> String {
        let yes = |b: bool| if b { "yes" } else { "no" };
        let mut s = String::from("# Jie\n");
        for (j, k) in JOBS.iter().zip(&self.keys) {
            s += &format!("key.{} = {}\n", j.word(), k.map_or("none".into(), |k| k.store()));
        }
        s += &format!("folder = {}\n", self.folder);
        s += &format!("format = {}\n", if self.jpeg { "jpg" } else { "png" });
        s += &format!("save_copies = {}\n", yes(self.save_copies));
        s += &format!("autostart = {}\n", yes(self.autostart));
        s += &format!("language = {}\n", self.language.word("zh", "en"));
        s += &format!("theme = {}\n", self.theme.word("light", "dark"));
        s += &format!("tools = {}\n", self.prefs.to_line());
        s += &format!("seen_help = {}\n", yes(self.seen_help));
        if let Some(r) = self.last_area {
            s += &format!("last_area = {} {} {} {}\n", r.x, r.y, r.w, r.h);
        }
        s
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_round_trip() {
        let mut c = Config { jpeg: true, folder: "/home/me/图片".into(), last_area: Some(rect(1, -2, 3, 4)), ..Config::default() };
        c.keys[2] = Hotkey::parse("Super+Alt+F12");
        c.keys[1] = None;
        c.theme = Choice::B;
        assert_eq!(Config::parse(&c.store()), c);
        assert_eq!(Config::parse("nonsense\n= =\nkey.shot = ctrl+"), Config { keys: [None, c_def(1), None, None, None], ..Config::default() });
    }

    fn c_def(i: usize) -> Option<Hotkey> {
        Config::default().keys[i]
    }

    #[test]
    fn hotkeys() {
        assert!(Hotkey::parse("a").is_some_and(|h| !h.is_safe()));
        assert!(Hotkey::parse("F1").unwrap().is_safe());
        assert!(Hotkey::parse("ctrl+f99").is_none());
        assert!(Hotkey::parse("ctrl").is_none());
    }
}
