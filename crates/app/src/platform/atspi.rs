//! What screen readers on Linux ask for: windows and what is in them as objects on a bus of
//! their own. Nothing of this is started unless one of them is running.

use super::dbus::{Bus, Message, Value, any, table, text};
use super::told::{News, Place, Told, name};
use super::{Event, Spoken, WinId};
use Value::{Array, Bool, Int, Path, Struct, Uint};
use jie_core::geom::{Rect, pt};
use jie_core::stops::{Kind, Stop};
use jie_core::ui::tr;
use std::collections::VecDeque;
use std::os::fd::RawFd;

const ROOT: &str = "/org/a11y/atspi/accessible/root";
const PROPS: &str = "org.freedesktop.DBus.Properties";
const ACCESSIBLE: &str = "org.a11y.atspi.Accessible";
const COMPONENT: &str = "org.a11y.atspi.Component";
const ACTION: &str = "org.a11y.atspi.Action";
const VALUE: &str = "org.a11y.atspi.Value";
const TEXT: &str = "org.a11y.atspi.Text";
const APP: &str = "org.a11y.atspi.Application";

pub struct Reader {
    bus: Bus,
    parent: Value,
    told: Told,
}

#[derive(Clone, Copy, PartialEq)]
enum Node {
    Root,
    Win(usize),
    Stop(usize, usize),
}

fn real(v: f64) -> Value {
    Value::Other('d', v.to_le_bytes())
}

/// Left to right along a slider.
fn slide(s: &Stop) -> Option<f32> {
    s.track.map(|t| t.2)
}

fn role(s: &Stop) -> (u32, &'static str) {
    match s.kind {
        Kind::Text => (29, "label"),
        Kind::Button => (43, "push button"),
        Kind::Toggle => (7, "check box"),
        Kind::Choice => (44, "radio button"),
        Kind::Field => (79, "entry"),
        Kind::Slider => (51, "slider"),
        Kind::Drop => (11, "combo box"),
        Kind::Tab => (37, "page tab"),
        Kind::Row => (32, "list item"),
        Kind::Picture => (27, "image"),
    }
}

fn bits(all: &[u32]) -> Value {
    let (mut a, mut b) = (0u32, 0u32);
    for n in all {
        if *n < 32 { a |= 1 << n } else { b |= 1 << (n - 32) }
    }
    Array("u".into(), vec![Uint(a), Uint(b)])
}

fn strings(all: &[&str]) -> Value {
    Array("s".into(), all.iter().map(|s| text(*s)).collect())
}

impl Reader {
    /// Whether anybody reads the screen aloud. Asks without starting anything.
    pub fn wanted() -> bool {
        let asks = |bus: &mut Bus, what| {
            let m = Message {
                kind: 1,
                quiet: true,
                to: "org.a11y.Bus".into(),
                path: "/org/a11y/bus".into(),
                interface: PROPS.into(),
                member: "Get".into(),
                body: vec![text("org.a11y.Status"), text(what)],
                ..Message::default()
            };
            bus.ask(m, 1).is_ok_and(|v| matches!(v.first(), Some(Value::Variant(v)) if **v == Bool(true)))
        };
        let Ok(mut bus) = Bus::connect() else { return false };
        asks(&mut bus, "ScreenReaderEnabled") || asks(&mut bus, "IsEnabled")
    }

    pub fn new() -> Option<Reader> {
        let at = Bus::connect().ok()?.call("org.a11y.Bus", "/org/a11y/bus", "org.a11y.Bus", "GetAddress", vec![], 3).ok()?;
        let mut bus = Bus::at(at.first()?.str()?).ok()?;
        let me = Struct(vec![text(&*bus.name), Path(ROOT.into())]);
        let up = bus.call("org.a11y.atspi.Registry", ROOT, "org.a11y.atspi.Socket", "Embed", vec![me], 3).ok()?;
        Some(Reader { bus, parent: up.into_iter().next()?, told: Told::default() })
    }

    pub fn fd(&self) -> RawFd {
        self.bus.fd()
    }

    // ---- news ----------------------------------------------------------------------------

    fn say(&mut self, path: String, of: &str, what: &str, detail: &str, n: (i32, i32), v: Value) {
        let body = vec![text(detail), Int(n.0), Int(n.1), any(v), table([])];
        let interface = format!("org.a11y.atspi.Event.{of}");
        let _ = self.bus.send(Message { kind: 4, path, interface, member: what.into(), body, ..Message::default() });
    }

    fn state(&mut self, path: String, what: &str, on: bool) {
        self.say(path, "Object", "StateChanged", what, (on as i32, 0), Int(0));
    }

    pub fn announce(&mut self, words: &str) {
        let path = self.told.wins.last().map_or(ROOT.into(), |w| Self::win_path(w.is.win));
        // Politely: after what is being read now.
        self.say(path, "Object", "Announcement", "", (1, 0), text(words));
    }

    fn win_path(at: WinId) -> String {
        format!("/org/a11y/atspi/accessible/w{at}")
    }

    fn stop_path((at, set, n): Place) -> String {
        format!("/org/a11y/atspi/accessible/w{at}_{set}_{n}")
    }

    pub fn describe(&mut self, all: Vec<Spoken>) {
        for n in self.told.update(all) {
            self.tell(n);
        }
    }

    fn tell(&mut self, n: News) {
        let text_of = |t: &Told, p: Place| t.stop(p).cloned();
        match n {
            News::Gone(w, n) => {
                self.say(Self::win_path(w), "Window", "Destroy", "", (0, 0), Int(0));
                let gone = self.me(Self::win_path(w));
                self.say(ROOT.into(), "Object", "ChildrenChanged", "remove", (n as i32, 0), gone);
            }
            News::Open(w) => {
                let n = self.told.wins.iter().position(|x| x.is.win == w).unwrap_or(0);
                let (path, new) = (Self::win_path(w), self.me(Self::win_path(w)));
                self.say(ROOT.into(), "Object", "ChildrenChanged", "add", (n as i32, 0), new);
                self.say(path.clone(), "Window", "Create", "", (0, 0), Int(0));
                self.say(path.clone(), "Window", "Activate", "", (0, 0), Int(0));
                self.state(path, "active", true);
            }
            News::Other(w) => {
                let set = self.told.window(w).map_or(0, |w| w.set);
                let first = self.me(Self::stop_path((w, set, 0)));
                self.say(Self::win_path(w), "Object", "ChildrenChanged", "add", (0, 0), first);
            }
            News::Name(p) => {
                let Some(s) = text_of(&self.told, p) else { return };
                self.say(Self::stop_path(p), "Object", "PropertyChange", "accessible-name", (0, 0), text(name(&s)));
            }
            News::Mark(p) => {
                let Some(s) = text_of(&self.told, p) else { return };
                let what = if matches!(s.kind, Kind::Tab | Kind::Row | Kind::Picture) { "selected" } else { "checked" };
                self.state(Self::stop_path(p), what, s.on);
            }
            News::Slid(p) => {
                let v = text_of(&self.told, p).and_then(|s| slide(&s)).unwrap_or(0.0);
                self.say(Self::stop_path(p), "Object", "PropertyChange", "accessible-value", (0, 0), real(v as f64));
            }
            News::Typed(p, was) => {
                let Some(s) = text_of(&self.told, p) else { return };
                let long = |t: &str| t.chars().count() as i32;
                self.say(Self::stop_path(p), "Object", "TextChanged", "delete", (0, long(&was)), text(&*was));
                self.say(Self::stop_path(p), "Object", "TextChanged", "insert", (0, long(&s.value)), text(&*s.value));
            }
            News::Focus(was, now) => {
                was.into_iter().for_each(|p| self.state(Self::stop_path(p), "focused", false));
                now.into_iter().for_each(|p| self.state(Self::stop_path(p), "focused", true));
            }
        }
    }

    // ---- questions -----------------------------------------------------------------------

    pub fn read(&mut self, queue: &mut VecDeque<Event>) -> bool {
        let Some(all) = self.bus.arrived() else { return false };
        for m in all.into_iter().filter(|m| m.kind == 1) {
            if m.member == "GetItems" {
                // Nothing to remember in advance: they ask for what they want.
                self.bus.answer(&m, vec![Array("((so)(so)(so)iiassusau)".into(), vec![])]);
                continue;
            }
            match self.find(&m.path).and_then(|n| self.answer(n, &m, queue)) {
                Some(v) => self.bus.answer(&m, v),
                None => self.bus.refuse(&m),
            }
        }
        true
    }

    fn find(&self, path: &str) -> Option<Node> {
        if path == ROOT {
            return Some(Node::Root);
        }
        let mut p = path.strip_prefix("/org/a11y/atspi/accessible/w")?.split('_').map(|n| n.parse::<u32>().ok());
        let at = p.next()??;
        let w = self.told.wins.iter().position(|w| w.is.win == at)?;
        let Some(set) = p.next() else { return Some(Node::Win(w)) };
        let n = p.next()?? as usize;
        (set? == self.told.wins[w].set && n < self.told.wins[w].is.stops.len()).then_some(Node::Stop(w, n))
    }

    /// An object of ours, as others call it.
    fn me(&self, path: String) -> Value {
        Struct(vec![text(&*self.bus.name), Path(path)])
    }

    fn path(&self, n: Node) -> String {
        match n {
            Node::Root => ROOT.into(),
            Node::Win(w) => Self::win_path(self.told.wins[w].is.win),
            Node::Stop(w, n) => Self::stop_path((self.told.wins[w].is.win, self.told.wins[w].set, n)),
        }
    }

    fn children(&self, n: Node) -> Vec<Node> {
        match n {
            Node::Root => (0..self.told.wins.len()).map(Node::Win).collect(),
            Node::Win(w) => (0..self.told.wins[w].is.stops.len()).map(|n| Node::Stop(w, n)).collect(),
            Node::Stop(..) => Vec::new(),
        }
    }

    fn stop(&self, n: Node) -> Option<&Stop> {
        let Node::Stop(w, n) = n else { return None };
        self.told.wins[w].is.stops.get(n)
    }

    fn place(&self, n: Node) -> Rect {
        match n {
            Node::Root => Rect::EMPTY,
            Node::Win(w) => self.told.wins[w].is.r,
            Node::Stop(w, n) => self.told.wins[w].is.stops[n].r,
        }
    }

    /// Everything that is an object on the bus can be asked this much.
    fn parts(&self, n: Node) -> Vec<&'static str> {
        let mut v = vec![ACCESSIBLE];
        match self.stop(n) {
            None if n == Node::Root => v.push(APP),
            None => v.push(COMPONENT),
            Some(s) => {
                v.push(COMPONENT);
                if s.kind != Kind::Text {
                    v.push(ACTION);
                }
                if s.track.is_some() {
                    v.push(VALUE);
                }
                if matches!(s.kind, Kind::Field | Kind::Drop) {
                    v.push(TEXT);
                }
            }
        }
        v
    }

    fn states(&self, n: Node) -> Value {
        // Enabled and sensitive, showing and visible.
        let mut v = vec![25, 30];
        let Some(s) = self.stop(n) else {
            v.extend([8, 24]);
            if matches!(n, Node::Win(w) if self.told.focus.is_some_and(|f| f.0 == self.told.wins[w].is.win) || w + 1 == self.told.wins.len()) {
                v.push(1);
            }
            return bits(&v);
        };
        if !s.off {
            v.extend([8, 24]);
        }
        if s.kind != Kind::Text {
            v.push(11);
        }
        if self.told.focus.map(Self::stop_path) == Some(self.path(n)) {
            v.push(12);
        }
        match s.kind {
            Kind::Toggle | Kind::Choice => v.extend([41].into_iter().chain(s.on.then_some(4))),
            Kind::Tab | Kind::Row | Kind::Picture => v.extend([22].into_iter().chain(s.on.then_some(23))),
            Kind::Field => v.extend([7, 26]),
            Kind::Drop => v.push(42),
            Kind::Slider => v.push(14),
            _ => {}
        }
        bits(&v)
    }

    /// One of the values that an object has.
    fn prop(&self, n: Node, of: &str, what: &str) -> Option<Value> {
        let s = self.stop(n);
        Some(match (of, what) {
            (ACCESSIBLE, "Name") => match (n, s) {
                (Node::Win(w), _) => text(self.told.wins[w].is.title),
                (_, Some(s)) => text(name(s)),
                _ => text("Jie"),
            },
            (ACCESSIBLE, "Description") => text(s.map_or("", |s| &s.help)),
            (ACCESSIBLE, "Parent") => match n {
                Node::Root => self.parent.clone(),
                Node::Win(_) => self.me(ROOT.into()),
                Node::Stop(w, _) => self.me(self.path(Node::Win(w))),
            },
            (ACCESSIBLE, "ChildCount") => Int(self.children(n).len() as i32),
            (ACCESSIBLE, "Locale") => text(std::env::var("LANG").unwrap_or_default()),
            (ACCESSIBLE, "AccessibleId" | "HelpText") => text(""),
            (APP, "ToolkitName") => text("Jie"),
            (APP, "Version" | "ToolkitVersion") => text(env!("CARGO_PKG_VERSION")),
            (APP, "AtspiVersion") => text("2.1"),
            (APP, "Id") => Int(0),
            (ACTION, "NActions") => Int(1),
            (VALUE, "MinimumValue") => real(0.0),
            (VALUE, "MaximumValue") => real(1.0),
            (VALUE, "MinimumIncrement") => real(0.05),
            (VALUE, "CurrentValue") => real(slide(s?)? as f64),
            (VALUE, "Text") => text(&*s?.value),
            (TEXT, "CharacterCount" | "CaretOffset") => Int(s?.value.chars().count() as i32),
            _ => return None,
        })
    }

    fn answer(&self, n: Node, m: &Message, queue: &mut VecDeque<Event>) -> Option<Vec<Value>> {
        let arg = |i: usize| m.body.get(i).and_then(|v| v.int()).unwrap_or(0);
        let word = |i: usize| m.body.get(i).and_then(|v| v.str()).unwrap_or_default();
        let nobody = || Struct(vec![text(""), Path("/org/a11y/atspi/null".into())]);
        let one = |n: Option<Node>| n.map_or(nobody(), |n| self.me(self.path(n)));
        let many = |v: Vec<Node>| Array("(so)".into(), v.into_iter().map(|n| one(Some(n))).collect());
        let s = self.stop(n);
        let go = |press: bool, queue: &mut VecDeque<Event>| {
            if let Node::Stop(w, n) = n {
                queue.push_back(Event::Reach(self.told.wins[w].is.win, n, press));
            }
            matches!(n, Node::Stop(..))
        };
        // From the corner of the window if that is asked for, else of the screen.
        let base = |kind: i32| match n {
            Node::Stop(w, _) if kind == 1 => pt(self.told.wins[w].is.r.x, self.told.wins[w].is.r.y),
            _ => pt(0, 0),
        };
        let long = s.map_or(0, |s| s.value.chars().count() as i32);
        let cut = |a: i32, b: i32| {
            let b = if b < 0 { long } else { b };
            s.map_or(String::new(), |s| s.value.chars().skip(a.max(0) as usize).take((b - a).max(0) as usize).collect())
        };
        Some(match (m.interface.as_str(), m.member.as_str()) {
            (PROPS, "Get") => vec![any(self.prop(n, word(0), word(1))?)],
            (PROPS, "GetAll") => {
                let all: &[&'static str] = match word(0) {
                    ACCESSIBLE => &["Name", "Description", "Parent", "ChildCount", "Locale", "AccessibleId"],
                    APP => &["ToolkitName", "Version", "ToolkitVersion", "AtspiVersion", "Id"],
                    ACTION => &["NActions"],
                    VALUE => &["MinimumValue", "MaximumValue", "MinimumIncrement", "CurrentValue", "Text"],
                    TEXT => &["CharacterCount", "CaretOffset"],
                    _ => &[],
                };
                vec![table(all.iter().filter_map(|k| Some((*k, self.prop(n, word(0), k)?))))]
            }
            (PROPS, "Set") => {
                if let (VALUE, "CurrentValue", Node::Stop(w, n)) = (word(0), word(1), n)
                    && let Some(Value::Variant(v)) = m.body.get(2)
                    && let Value::Other('d', d) = **v
                {
                    queue.push_back(Event::Slide(self.told.wins[w].is.win, n, f64::from_le_bytes(d) as f32));
                }
                vec![]
            }
            ("org.freedesktop.DBus.Introspectable", _) => vec![text("<node/>")],
            ("org.freedesktop.DBus.Peer", _) => vec![],
            (ACCESSIBLE, "GetChildAtIndex") => vec![one(self.children(n).get(arg(0) as usize).copied())],
            (ACCESSIBLE, "GetChildren") => vec![many(self.children(n))],
            (ACCESSIBLE, "GetIndexInParent") => vec![Int(match n {
                Node::Root => 0,
                Node::Win(n) | Node::Stop(_, n) => n as i32,
            })],
            (ACCESSIBLE, "GetRelationSet") => vec![Array("(ua(so))".into(), vec![])],
            (ACCESSIBLE, "GetRole") => vec![Uint(match n {
                Node::Root => 75,
                Node::Win(_) => 23,
                Node::Stop(..) => role(s?).0,
            })],
            (ACCESSIBLE, "GetRoleName" | "GetLocalizedRoleName") => vec![text(match n {
                Node::Root => "application",
                Node::Win(_) => "frame",
                Node::Stop(..) => role(s?).1,
            })],
            (ACCESSIBLE, "GetState") => vec![self.states(n)],
            (ACCESSIBLE, "GetAttributes") => vec![Array("{ss}".into(), vec![])],
            (ACCESSIBLE, "GetApplication") => vec![self.me(ROOT.into())],
            (ACCESSIBLE, "GetInterfaces") => vec![strings(&self.parts(n))],
            (APP, "GetLocale") => vec![text(std::env::var("LANG").unwrap_or_default())],
            (COMPONENT, "GetExtents") => {
                let (r, o) = (self.place(n), base(arg(0)));
                vec![Struct([r.x - o.x, r.y - o.y, r.w, r.h].map(Int).to_vec())]
            }
            (COMPONENT, "GetPosition") => {
                let (r, o) = (self.place(n), base(arg(0)));
                vec![Int(r.x - o.x), Int(r.y - o.y)]
            }
            (COMPONENT, "GetSize") => vec![Int(self.place(n).w), Int(self.place(n).h)],
            (COMPONENT, "Contains") => vec![Bool(self.place(n).contains(pt(arg(0), arg(1)) + base(arg(2))))],
            (COMPONENT, "GetAccessibleAtPoint") => {
                let p = pt(arg(0), arg(1)) + if arg(2) == 1 { pt(self.place(n).x, self.place(n).y) } else { pt(0, 0) };
                let hit = self.children(n).into_iter().filter(|c| self.place(*c).contains(p)).min_by_key(|c| self.place(*c).area());
                vec![one(hit.or(self.place(n).contains(p).then_some(n)))]
            }
            (COMPONENT, "GetLayer") => vec![Uint(if matches!(n, Node::Win(_)) { 7 } else { 3 })],
            (COMPONENT, "GetMDIZOrder") => vec![Value::Other('n', [0; 8])],
            (COMPONENT, "GetAlpha") => vec![real(1.0)],
            (COMPONENT, "GrabFocus") => vec![Bool(go(false, queue))],
            (ACTION, "DoAction") => vec![Bool(go(true, queue))],
            (ACTION, "GetName") => vec![text("press")],
            (ACTION, "GetLocalizedName") => vec![text(tr("按下", "Press"))],
            (ACTION, "GetDescription" | "GetKeyBinding") => vec![text("")],
            (ACTION, "GetActions") => vec![Array("(sss)".into(), vec![Struct(vec![text("press"), text(""), text("")])])],
            (TEXT, "GetText") => vec![text(cut(arg(0), arg(1)))],
            (TEXT, "GetStringAtOffset" | "GetTextAtOffset" | "GetTextBeforeOffset" | "GetTextAfterOffset") => {
                vec![text(cut(0, -1)), Int(0), Int(long)]
            }
            (TEXT, "GetCharacterAtOffset") => vec![Int(s?.value.chars().nth(arg(0) as usize).map_or(0, |c| c as i32))],
            (TEXT, "GetCharacterExtents") => {
                let r = self.place(n);
                [r.x, r.y, r.w, r.h].map(Int).to_vec()
            }
            (TEXT, "GetNSelections") => vec![Int(0)],
            (TEXT, "GetAttributes" | "GetAttributeRun") => vec![Array("{ss}".into(), vec![]), Int(0), Int(long)],
            (TEXT, "GetDefaultAttributes" | "GetDefaultAttributeSet") => vec![Array("{ss}".into(), vec![])],
            _ => return None,
        })
    }
}
