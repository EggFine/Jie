//! Tray icon on Linux, in the way KDE, and GNOME with its extension, and most panels share.
//! The menu is drawn by the desktop.

use super::Event;
use super::dbus::{Bus, Message, Value, any, table, text};
use Value::{Array, Bool, Byte, Int, Path, Struct, Uint};
use jie_core::ui::tr;
use std::collections::VecDeque;
use std::os::fd::RawFd;

const ITEM: &str = "org.kde.StatusNotifierItem";
const WATCHER: &str = "org.kde.StatusNotifierWatcher";
const MENU: &str = "com.canonical.dbusmenu";
const PROPS: &str = "org.freedesktop.DBus.Properties";

pub struct Tray {
    bus: Bus,
    name: String,
    gone: bool,
    now: Now,
    /// Number of the menu, which grows when its rows change.
    turn: u32,
}

/// What is going on, as far as the tray shows it.
#[derive(Default, Clone, PartialEq)]
struct Now {
    /// For how long something is recorded.
    clock: Option<String>,
    /// The last while is kept.
    keeps: bool,
}

/// Menu rows: what they say and the command they stand for. Empty is a line.
fn rows(now: &Now) -> Vec<(&'static str, &'static str)> {
    let mut v = vec![
        (tr("截图", "Screenshot"), "shot"),
        (tr("过几秒再截", "Screenshot in a few seconds"), "later"),
        (tr("整个屏幕", "Whole screen"), "screen"),
        (tr("长截图", "Scrolling capture"), "scroll"),
        (tr("识别文字", "Read text"), "ocr"),
        (tr("翻译", "Translate"), "translate"),
        (if now.clock.is_some() { tr("录完", "Finish recording") } else { tr("录屏", "Record") }, "record"),
    ];
    if now.keeps {
        v.push((tr("存下刚过去的一段", "Save what just happened"), "replay"));
        v.push((tr("不再留着刚过去的", "Stop keeping the last while"), "forget"));
    } else {
        v.push((tr("随时能存刚过去的一段", "Keep the last while"), "replay"));
    }
    v.extend([
        ("", ""),
        (tr("历史", "History"), "history"),
        (tr("打开图片", "Open a picture"), "choose"),
        (tr("贴剪贴板", "Pin the clipboard"), "pin"),
        (tr("让贴图能点", "Make pins clickable"), "solid"),
        (tr("关掉所有贴图", "Close all pins"), "unpin"),
        ("", ""),
        (tr("设置", "Settings"), "settings"),
        (tr("退出", "Quit"), "quit"),
    ]);
    v
}

impl Tray {
    pub fn new() -> Option<Tray> {
        let mut bus = Bus::connect().ok()?;
        let name = format!("{ITEM}-{}-1", std::process::id());
        let dbus = |bus: &mut Bus, what: &str, body: Vec<Value>| {
            bus.call("org.freedesktop.DBus", "/org/freedesktop/DBus", "org.freedesktop.DBus", what, body, 3).ok()
        };
        dbus(&mut bus, "RequestName", vec![text(&*name), Uint(4)])?;
        // Panels often start after us.
        let rule = format!("type='signal',member='NameOwnerChanged',arg0='{WATCHER}'");
        dbus(&mut bus, "AddMatch", vec![text(rule)])?;
        let mut t = Tray { bus, name, gone: false, now: Now::default(), turn: 1 };
        t.register();
        Some(t)
    }

    /// Whether a panel took the icon.
    fn register(&mut self) -> bool {
        self.bus.call(WATCHER, "/StatusNotifierWatcher", WATCHER, "RegisterStatusNotifierItem", vec![text(&*self.name)], 3).is_ok()
    }

    pub fn filming(&mut self, clock: Option<&str>, keeps: bool) {
        let now = Now { clock: clock.map(String::from), keeps };
        let old = std::mem::replace(&mut self.now, now.clone());
        let rows = (old.clock.is_some(), old.keeps) != (now.clock.is_some(), keeps);
        let mut say = |path: &str, of: &str, what: &str, body: Vec<Value>| {
            let _ = self.bus.send(Message { kind: 4, path: path.into(), interface: of.into(), member: what.into(), body, ..Message::default() });
        };
        if old.clock.is_some() != now.clock.is_some() {
            say("/StatusNotifierItem", ITEM, "NewIcon", vec![]);
        }
        if old.clock != now.clock {
            say("/StatusNotifierItem", ITEM, "NewToolTip", vec![]);
            // Panels that can show words beside the icon know it by this name.
            say("/StatusNotifierItem", ITEM, "XAyatanaNewLabel", vec![text(clock.unwrap_or_default()), text("00:00")]);
        }
        if rows {
            self.turn += 1;
            say("/Menu", MENU, "LayoutUpdated", vec![Uint(self.turn), Int(0)]);
        }
    }

    pub fn fd(&self) -> RawFd {
        if self.gone { -1 } else { self.bus.fd() }
    }

    pub fn read(&mut self, queue: &mut VecDeque<Event>) {
        let Some(all) = self.bus.arrived() else {
            self.gone = true;
            return;
        };
        for m in all {
            if m.kind == 4 && m.member == "NameOwnerChanged" {
                if m.body.get(2).and_then(|v| v.str()).is_some_and(|s| !s.is_empty()) {
                    self.register();
                }
            } else if m.kind == 1 {
                self.serve(&m, queue);
            }
        }
    }

    fn serve(&mut self, m: &Message, queue: &mut VecDeque<Event>) {
        let arg = |i: usize| m.body.get(i);
        let word = |i: usize| arg(i).and_then(|v| v.str()).unwrap_or_default();
        let mut run = |cmd: &str| queue.push_back(Event::Command(cmd.split(' ').map(String::from).collect()));
        let menu = m.path == "/Menu";
        let rows = rows(&self.now);
        let answer = match (m.interface.as_str(), m.member.as_str()) {
            (PROPS, "GetAll") => vec![if menu { menu_props() } else { item_props(&self.now) }],
            (PROPS, "Get") => match (if menu { menu_props() } else { item_props(&self.now) }).field(word(1)) {
                Some(v) => vec![v.clone()],
                None => return self.bus.refuse(m),
            },
            ("org.freedesktop.DBus.Introspectable", _) => vec![text("<node/>")],
            (ITEM, "Activate") => {
                run(if self.now.clock.is_some() { "record" } else { "shot" });
                vec![]
            }
            (ITEM, "SecondaryActivate") => {
                run("pin");
                vec![]
            }
            (ITEM, _) => vec![],
            (MENU, "GetLayout") => {
                let root = arg(0).and_then(|v| v.int()).unwrap_or(0);
                vec![Uint(self.turn), layout(root, &rows)]
            }
            (MENU, "GetGroupProperties") => {
                let ids = arg(0).map(|v| v.items()).unwrap_or_default();
                let all: Vec<i32> = if ids.is_empty() { (0..=rows.len() as i32).collect() } else { ids.iter().filter_map(|v| v.int()).collect() };
                vec![Array("(ia{sv})".into(), all.into_iter().map(|i| Struct(vec![Int(i), row_props(i, &rows)])).collect())]
            }
            (MENU, "GetProperty") => match row_props(arg(0).and_then(|v| v.int()).unwrap_or(0), &rows).field(word(1)) {
                Some(v) => vec![v.clone()],
                None => return self.bus.refuse(m),
            },
            (MENU, "Event") => {
                click(arg(0), word(1), &rows, &mut run);
                vec![]
            }
            (MENU, "EventGroup") => {
                for e in arg(0).map(|v| v.items()).unwrap_or_default() {
                    click(e.items().first(), e.items().get(1).and_then(|v| v.str()).unwrap_or_default(), &rows, &mut run);
                }
                vec![Array("i".into(), vec![])]
            }
            (MENU, "AboutToShow") => vec![Bool(false)],
            (MENU, "AboutToShowGroup") => vec![Array("i".into(), vec![]), Array("i".into(), vec![])],
            _ => return self.bus.refuse(m),
        };
        self.bus.answer(m, answer);
    }
}

type Rows<'a> = &'a [(&'static str, &'static str)];

fn click(id: Option<&Value>, what: &str, rows: Rows, run: &mut dyn FnMut(&str)) {
    let n = id.and_then(|v| v.int()).unwrap_or(0) as usize;
    if what == "clicked"
        && let Some((_, cmd)) = rows.get(n.wrapping_sub(1))
        && !cmd.is_empty()
    {
        run(cmd);
    }
}

fn row_props(i: i32, rows: Rows) -> Value {
    match rows.get((i as usize).wrapping_sub(1)) {
        Some((_, "")) => table([("type", text("separator"))]),
        Some((label, _)) => table([("label", text(*label))]),
        None => table([("children-display", text("submenu"))]),
    }
}

fn layout(root: i32, rows: Rows) -> Value {
    let node = |i: i32, inside: Vec<Value>| Struct(vec![Int(i), row_props(i, rows), Array("v".into(), inside)]);
    let n = rows.len() as i32;
    node(root, if root == 0 { (1..=n).map(|i| any(node(i, vec![]))).collect() } else { vec![] })
}

fn menu_props() -> Value {
    table([("Version", Uint(3)), ("TextDirection", text("ltr")), ("Status", text("normal")), ("IconThemePath", Array("s".into(), vec![]))])
}

fn item_props(now: &Now) -> Value {
    let pic = |s: i32| {
        let img = if now.clock.is_some() { jie_core::film::stop_image(s) } else { jie_core::panels::logo_image(s) };
        let bytes = jie_core::codec::rgba(&img).as_chunks::<4>().0.iter().flat_map(|c| [c[3], c[0], c[1], c[2]]).map(Byte).collect();
        Struct(vec![Int(s), Int(s), Array("y".into(), bytes)])
    };
    let tip = Struct(vec![
        text(""),
        Array("(iiay)".into(), vec![]),
        text(tr("截 Jie", "Jie")),
        text(match &now.clock {
            Some(c) => format!("{} {c}{}", tr("正在录屏", "Recording"), tr("，单击录完", ", click to finish")),
            None => tr("单击截图", "Click for a screenshot").into(),
        }),
    ]);
    table([
        ("XAyatanaLabel", text(now.clock.as_deref().unwrap_or_default())),
        ("XAyatanaLabelGuide", text("00:00")),
        ("Category", text("ApplicationStatus")),
        ("Id", text("jie")),
        ("Title", text("Jie")),
        ("Status", text("Active")),
        ("WindowId", Int(0)),
        ("IconName", text("")),
        ("IconPixmap", Array("(iiay)".into(), vec![pic(22), pic(48)])),
        ("ToolTip", tip),
        ("ItemIsMenu", Bool(false)),
        ("Menu", Path("/Menu".into())),
    ])
}
