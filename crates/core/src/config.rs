//! Settings: one short text file, editable by hand.

use crate::film::Film;
use crate::formats::Format;
use crate::geom::{Rect, rect};
use crate::input::{Key, Mods, Prefs};
use crate::look::{Dress, Look};
use crate::talk::job::Talks;
use crate::ui::Lang;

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
    /// Windows only, no areas.
    Window,
    /// The same area as last time, at once.
    Last,
    History,
    /// Record an area; once more to finish.
    Record,
    /// Keep the last while from now on; once more to save it.
    Replay,
    /// Translate an area.
    Translate,
}

pub const JOBS: [Job; 11] = [
    Job::Shot,
    Job::PinClipboard,
    Job::Scroll,
    Job::Ocr,
    Job::Screen,
    Job::Window,
    Job::Last,
    Job::History,
    Job::Record,
    Job::Replay,
    Job::Translate,
];

impl Job {
    pub fn word(self) -> &'static str {
        match self {
            Job::Shot => "shot",
            Job::PinClipboard => "pin",
            Job::Scroll => "scroll",
            Job::Ocr => "ocr",
            Job::Screen => "screen",
            Job::Window => "window",
            Job::Last => "last",
            Job::History => "history",
            Job::Record => "record",
            Job::Replay => "replay",
            Job::Translate => "translate",
        }
    }
}

#[derive(Clone, PartialEq, Debug)]
pub struct Config {
    pub keys: [Option<Hotkey>; JOBS.len()],
    /// Empty: the system's picture folder.
    pub folder: String,
    /// What files are called, folders included; see [`name_file`].
    pub name: String,
    pub format: Format,
    /// Save at the size seen on the screen, not at every pixel of a fine one.
    pub half: bool,
    pub save_copies: bool,
    pub autostart: bool,
    /// None is the one of the system.
    pub language: Option<Lang>,
    pub theme: Choice,
    pub look: Look,
    pub looks: Vec<(String, Look)>,
    /// Seconds a finished picture waits in the corner; 0 for none.
    pub thumb: u8,
    pub thumb_left: bool,
    pub history: bool,
    /// Days; 0 for always.
    pub keep_days: u16,
    pub keep_mb: u32,
    /// Read the pictures of the history, to find them by their words.
    pub find_text: bool,
    /// Programs whose pictures are never kept.
    pub skip: Vec<String>,
    pub delay: u8,
    pub hide_icons: bool,
    pub hide_self: bool,
    /// Files keep what was brighter than white on the screen.
    pub bright: bool,
    /// The Print Screen key starts Jie.
    pub print_key: bool,
    /// "Copy text from picture" in the file manager's menu.
    pub file_menu: bool,
    pub prefs: Prefs,
    pub film: Film,
    pub talks: Talks,
    /// What recordings were made into last time; empty for as they are.
    pub film_out: String,
    pub last_area: Option<Rect>,
    pub seen_help: bool,
    pub seen_camera: bool,
    pub guided: bool,
}

pub const NAME: &str = "{date} {time}";

impl Default for Config {
    fn default() -> Config {
        let mut keys = [None; JOBS.len()];
        keys[0] = Hotkey::parse("ctrl+shift+1");
        keys[1] = Hotkey::parse("ctrl+shift+2");
        Config {
            keys,
            folder: String::new(),
            name: NAME.into(),
            format: Format::Png,
            half: false,
            save_copies: false,
            autostart: false,
            language: None,
            theme: Choice::Auto,
            look: Look::default(),
            looks: Vec::new(),
            thumb: 6,
            thumb_left: false,
            history: true,
            keep_days: 30,
            keep_mb: 2048,
            find_text: false,
            skip: Vec::new(),
            delay: 3,
            hide_icons: false,
            hide_self: false,
            bright: false,
            print_key: false,
            file_menu: false,
            prefs: Prefs::default(),
            film: Film::default(),
            talks: Talks::default(),
            film_out: String::new(),
            last_area: None,
            seen_help: false,
            seen_camera: false,
            guided: false,
        }
    }
}

/// Fill a file name in: `{date}` `{time}` `{year}` `{month}` `{day}` `{app}` `{title}`
/// `{w}` `{h}`. Slashes make folders. Never empty, never outside the folder.
pub fn name_file(pattern: &str, time: [i32; 6], app: &str, title: &str, size: (i32, i32)) -> String {
    let [y, mo, d, h, mi, s] = time;
    let clean = |s: &str, max: usize| {
        let s: String = s.chars().map(|c| if c.is_control() || r#"/\:*?"<>|"#.contains(c) { ' ' } else { c }).take(max).collect();
        s.split_whitespace().collect::<Vec<_>>().join(" ").trim_matches(['.', ' ']).to_string()
    };
    let mut out = String::new();
    let mut rest = pattern;
    while let Some(i) = rest.find('{') {
        let Some(n) = rest[i..].find('}') else { break };
        out.push_str(&rest[..i]);
        let word = &rest[i + 1..i + n];
        rest = &rest[i + n + 1..];
        out.push_str(&match word {
            "date" => format!("{y:04}-{mo:02}-{d:02}"),
            "time" => format!("{h:02}.{mi:02}.{s:02}"),
            "year" => format!("{y:04}"),
            "month" => format!("{mo:02}"),
            "day" => format!("{d:02}"),
            "app" if app.is_empty() => crate::ui::tr("桌面", "Desktop").into(),
            "app" => clean(app, 40),
            "title" => clean(title, 60),
            "w" => size.0.to_string(),
            "h" => size.1.to_string(),
            _ => String::new(),
        });
    }
    out.push_str(rest);
    // Windows keeps some names for itself, and no name may begin or end with a dot.
    let taken = ["con", "prn", "aux", "nul"];
    let parts: Vec<String> = out
        .split(['/', '\\'])
        .map(|p| clean(p, 120))
        .filter(|p| !p.is_empty())
        .map(|p| if taken.contains(&p.to_ascii_lowercase().as_str()) { format!("{p}_") } else { p })
        .collect();
    if parts.is_empty() { format!("{y:04}-{mo:02}-{d:02} {h:02}.{mi:02}.{s:02}") } else { parts.join("/") }
}

impl Config {
    pub fn parse(text: &str) -> Config {
        let mut c = Config::default();
        let mut old_backdrop = false;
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
            if let Some(name) = k.strip_prefix("look.") {
                if let Some(l) = Look::from_line(v) {
                    c.looks.push((name.trim().to_string(), l));
                }
                continue;
            }
            match k {
                "folder" => c.folder = v.into(),
                "name" if !v.is_empty() => c.name = v.into(),
                "format" => c.format = Format::from_ext(v).unwrap_or_default(),
                "half" => c.half = v == "yes",
                "look" => c.look = Look::from_line(v).unwrap_or_default(),
                "thumb" => c.thumb = v.parse().unwrap_or(6).min(60),
                "thumb_left" => c.thumb_left = v == "yes",
                "history" => c.history = v == "yes",
                "keep_days" => c.keep_days = v.parse().unwrap_or(30),
                "keep_mb" => c.keep_mb = v.parse().unwrap_or(2048),
                "find_text" => c.find_text = v == "yes",
                "skip" => c.skip = v.split(',').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect(),
                "delay" => c.delay = v.parse().unwrap_or(3).clamp(1, 60),
                "hide_icons" => c.hide_icons = v == "yes",
                "hide_self" => c.hide_self = v == "yes",
                "bright" => c.bright = v == "yes",
                "print_key" => c.print_key = v == "yes",
                "file_menu" => c.file_menu = v == "yes",
                "guided" => c.guided = v == "yes",
                "save_copies" => c.save_copies = v == "yes",
                "autostart" => c.autostart = v == "yes",
                "language" => c.language = Lang::read(v),
                "theme" => c.theme = Choice::read(v, "light", "dark"),
                "tools" => {
                    c.prefs = Prefs::from_line(v);
                    old_backdrop = c.prefs.backdrop;
                }
                "film" => c.film = Film::from_line(v).unwrap_or_default(),
                "talk" => c.talks = Talks::from_line(v).unwrap_or_default(),
                "film_out" => c.film_out = v.into(),
                "seen_help" => c.seen_help = v == "yes",
                "seen_camera" => c.seen_camera = v == "yes",
                "last_area" => {
                    let n: Vec<i32> = v.split(' ').filter_map(|x| x.parse().ok()).collect();
                    if let [x, y, w, h] = n[..] {
                        c.last_area = Some(rect(x, y, w, h));
                    }
                }
                _ => {}
            }
        }
        // The first version had one look, and a switch for it among the tools.
        if old_backdrop {
            c.prefs.backdrop = false;
            c.look.dress = Dress::Back;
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
        s += &format!("name = {}\n", self.name.replace(['\n', '\r'], " "));
        s += &format!("format = {}\n", self.format.ext());
        s += &format!("half = {}\n", yes(self.half));
        s += &format!("look = {}\n", self.look.to_line());
        for (name, l) in &self.looks {
            s += &format!("look.{name} = {}\n", l.to_line());
        }
        s += &format!("thumb = {}\n", self.thumb);
        s += &format!("thumb_left = {}\n", yes(self.thumb_left));
        s += &format!("history = {}\n", yes(self.history));
        s += &format!("keep_days = {}\n", self.keep_days);
        s += &format!("keep_mb = {}\n", self.keep_mb);
        s += &format!("find_text = {}\n", yes(self.find_text));
        s += &format!("skip = {}\n", self.skip.join(", "));
        s += &format!("delay = {}\n", self.delay);
        s += &format!("hide_icons = {}\n", yes(self.hide_icons));
        s += &format!("hide_self = {}\n", yes(self.hide_self));
        s += &format!("bright = {}\n", yes(self.bright));
        s += &format!("print_key = {}\n", yes(self.print_key));
        s += &format!("file_menu = {}\n", yes(self.file_menu));
        s += &format!("guided = {}\n", yes(self.guided));
        s += &format!("save_copies = {}\n", yes(self.save_copies));
        s += &format!("autostart = {}\n", yes(self.autostart));
        s += &format!("language = {}\n", self.language.map_or("auto", Lang::code));
        s += &format!("theme = {}\n", self.theme.word("light", "dark"));
        s += &format!("tools = {}\n", self.prefs.to_line());
        s += &format!("film = {}\n", self.film.to_line());
        s += &format!("talk = {}\n", self.talks.to_line());
        s += &format!("film_out = {}\n", self.film_out);
        s += &format!("seen_help = {}\n", yes(self.seen_help));
        s += &format!("seen_camera = {}\n", yes(self.seen_camera));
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
        let mut c = Config { format: Format::Webp, folder: "/home/me/图片".into(), last_area: Some(rect(1, -2, 3, 4)), ..Config::default() };
        c.keys[2] = Hotkey::parse("Super+Alt+F12");
        c.keys[1] = None;
        c.theme = Choice::B;
        c.name = "{app}/{date}".into();
        c.look.dress = Dress::Clear;
        c.looks = vec![("给 PPT 用".into(), Look { ratio: 4, caption: "a = b".into(), ..Look::default() })];
        c.film.mic = true;
        c.film_out = "webp".into();
        c.talks.words = vec![("a = b".into(), "c\nd".into())];
        c.skip = vec!["KeePassXC".into(), "网银".into()];
        assert_eq!(Config::parse(&c.store()), c);
        let d = Config::default();
        let mut keys = d.keys;
        keys[0] = None;
        assert_eq!(Config::parse("nonsense\n= =\nkey.shot = ctrl+"), Config { keys, ..d });
        // From the first version: JPEG, and a backdrop.
        let old = Config::parse("format = jpg\ntools = ef3340,ffc917,1f2328 4,4,4,4,22,22,15,13,0 0 1 0 0 0 1 0 0");
        assert_eq!((old.format, old.look.dress, old.prefs.backdrop), (Format::Jpeg, Dress::Back, false));
    }

    #[test]
    fn file_names() {
        let t = [2027, 1, 2, 9, 5, 7];
        let n = |p: &str, app: &str, title: &str| name_file(p, t, app, title, (800, 600));
        assert_eq!(n(NAME, "", ""), "2027-01-02 09.05.07");
        assert_eq!(n("{app}/{year}/{title} {w}x{h}", "Google Chrome", "a/b: c?"), "Google Chrome/2027/a b c 800x600");
        assert_eq!(n("../../{title}", "", ".."), "2027-01-02 09.05.07");
        assert_eq!(n("/etc/{nothing}x", "", ""), "etc/x");
        assert_eq!(n("con/{date", "", ""), "con_/date".replace("date", "{date"));
    }

    #[test]
    fn hotkeys() {
        assert!(Hotkey::parse("a").is_some_and(|h| !h.is_safe()));
        assert!(Hotkey::parse("F1").unwrap().is_safe());
        assert!(Hotkey::parse("ctrl+f99").is_none());
        assert!(Hotkey::parse("ctrl").is_none());
    }
}
