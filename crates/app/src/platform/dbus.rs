//! Just enough D-Bus for a tray icon and for asking the desktop for a screenshot.

use super::Result;
use jie_core::codec::decode_png;
use jie_core::config::Hotkey;
use jie_core::image::Image;
use jie_core::input::Key;
use jie_core::ui::{Taste, tr};
use std::collections::VecDeque;
use std::io::{Read, Write};
use std::os::fd::{AsRawFd, OwnedFd, RawFd};
use std::os::linux::net::SocketAddrExt;
use std::os::unix::net::{SocketAddr, UnixStream};
use std::time::{Duration, Instant};

#[derive(Clone, PartialEq, Debug)]
pub enum Value {
    Byte(u8),
    Bool(bool),
    Int(i32),
    Uint(u32),
    /// Kinds Jie only ever skips over, by their number of bytes.
    Other(char, [u8; 8]),
    Str(String),
    Path(String),
    Sig(String),
    /// Signature of the elements, and the elements.
    Array(String, Vec<Value>),
    Struct(Vec<Value>),
    Entry(Box<Value>, Box<Value>),
    Variant(Box<Value>),
}

use Value::*;

pub fn text(s: impl Into<String>) -> Value {
    Str(s.into())
}

pub fn any(v: Value) -> Value {
    Variant(Box::new(v))
}

/// A table of named values, `a{sv}`.
pub fn table(rows: impl IntoIterator<Item = (&'static str, Value)>) -> Value {
    Array("{sv}".into(), rows.into_iter().map(|(k, v)| Entry(Box::new(text(k)), Box::new(any(v)))).collect())
}

impl Value {
    fn sig(&self) -> String {
        match self {
            Byte(_) => "y".into(),
            Bool(_) => "b".into(),
            Int(_) => "i".into(),
            Uint(_) => "u".into(),
            Other(c, _) => c.to_string(),
            Str(_) => "s".into(),
            Path(_) => "o".into(),
            Sig(_) => "g".into(),
            Array(s, _) => format!("a{s}"),
            Struct(v) => format!("({})", v.iter().map(Value::sig).collect::<String>()),
            Entry(k, v) => format!("{{{}{}}}", k.sig(), v.sig()),
            Variant(_) => "v".into(),
        }
    }

    pub fn str(&self) -> Option<&str> {
        match self {
            Str(s) | Path(s) | Sig(s) => Some(s),
            Variant(v) => v.str(),
            _ => None,
        }
    }

    pub fn int(&self) -> Option<i32> {
        match self {
            Int(i) => Some(*i),
            Uint(u) => Some(*u as i32),
            Variant(v) => v.int(),
            _ => None,
        }
    }

    pub fn items(&self) -> &[Value] {
        match self {
            Array(_, v) | Struct(v) => v,
            Variant(v) => v.items(),
            _ => &[],
        }
    }

    pub fn field(&self, name: &str) -> Option<&Value> {
        self.items().iter().find_map(|e| match e {
            Entry(k, v) if k.str() == Some(name) => Some(&**v),
            _ => None,
        })
    }
}

fn align(v: &mut Vec<u8>, n: usize) {
    while !v.len().is_multiple_of(n) {
        v.push(0);
    }
}

/// Alignment of a type by the first letter of its signature.
fn unit(c: char) -> usize {
    match c {
        'y' | 'g' | 'v' => 1,
        'n' | 'q' => 2,
        'x' | 't' | 'd' | '(' | '{' => 8,
        _ => 4,
    }
}

fn write(out: &mut Vec<u8>, v: &Value) {
    let put = |out: &mut Vec<u8>, n: u32| {
        align(out, 4);
        out.extend(n.to_le_bytes());
    };
    match v {
        Byte(b) => out.push(*b),
        Bool(b) => put(out, *b as u32),
        Int(i) => put(out, *i as u32),
        Uint(u) => put(out, *u),
        Other(c, d) => {
            align(out, unit(*c));
            out.extend(&d[..unit(*c)]);
        }
        Str(s) | Path(s) => {
            put(out, s.len() as u32);
            out.extend(s.as_bytes());
            out.push(0);
        }
        Sig(s) => {
            out.push(s.len() as u8);
            out.extend(s.as_bytes());
            out.push(0);
        }
        Array(s, items) => {
            put(out, 0);
            let at = out.len() - 4;
            align(out, unit(s.chars().next().unwrap_or('y')));
            let start = out.len();
            items.iter().for_each(|i| write(out, i));
            let n = (out.len() - start) as u32;
            out[at..at + 4].copy_from_slice(&n.to_le_bytes());
        }
        Struct(items) => {
            align(out, 8);
            items.iter().for_each(|i| write(out, i));
        }
        Entry(k, v) => {
            align(out, 8);
            write(out, k);
            write(out, v);
        }
        Variant(v) => {
            write(out, &Sig(v.sig()));
            write(out, v);
        }
    }
}

struct Reader<'a> {
    d: &'a [u8],
    at: usize,
    swap: bool,
}

/// Length of the first complete type in a signature.
fn first(sig: &str) -> usize {
    let b = sig.as_bytes();
    match b.first() {
        Some(b'a') => 1 + first(&sig[1..]),
        Some(b'(' | b'{') => {
            let mut deep = 0;
            b.iter()
                .position(|c| {
                    deep += matches!(c, b'(' | b'{') as i32 - matches!(c, b')' | b'}') as i32;
                    deep == 0
                })
                .map_or(b.len(), |p| p + 1)
        }
        Some(_) => 1,
        None => 0,
    }
}

impl Reader<'_> {
    fn bytes(&mut self, n: usize) -> Option<&[u8]> {
        let b = self.d.get(self.at..self.at.checked_add(n)?)?;
        self.at += n;
        Some(b)
    }

    fn u32(&mut self) -> Option<u32> {
        self.at = self.at.next_multiple_of(4);
        let swap = self.swap;
        let b: [u8; 4] = self.bytes(4)?.try_into().ok()?;
        Some(if swap { u32::from_be_bytes(b) } else { u32::from_le_bytes(b) })
    }

    fn string(&mut self, n: usize) -> Option<String> {
        let s = String::from_utf8_lossy(self.bytes(n)?).into_owned();
        self.at += 1;
        Some(s)
    }

    fn all(&mut self, mut sig: &str) -> Option<Vec<Value>> {
        let mut v = Vec::new();
        while !sig.is_empty() {
            let n = first(sig);
            v.push(self.one(&sig[..n])?);
            sig = &sig[n..];
        }
        Some(v)
    }

    fn one(&mut self, sig: &str) -> Option<Value> {
        let c = sig.chars().next()?;
        self.at = self.at.next_multiple_of(unit(c));
        Some(match c {
            'y' => Byte(self.bytes(1)?[0]),
            'b' => Bool(self.u32()? != 0),
            'i' => Int(self.u32()? as i32),
            'u' | 'h' => Uint(self.u32()?),
            's' | 'o' => {
                let n = self.u32()? as usize;
                let s = self.string(n)?;
                if c == 's' { Str(s) } else { Path(s) }
            }
            'g' => {
                let n = self.bytes(1)?[0] as usize;
                Sig(self.string(n)?)
            }
            'v' => {
                let n = self.bytes(1)?[0] as usize;
                let s = self.string(n)?;
                Variant(Box::new(self.one(&s)?))
            }
            'a' => {
                let n = self.u32()? as usize;
                let inner = &sig[1..];
                self.at = self.at.next_multiple_of(unit(inner.chars().next()?));
                let end = self.at + n;
                let mut v = Vec::new();
                while self.at < end {
                    v.push(self.one(inner)?);
                }
                Array(inner.into(), v)
            }
            '(' => Struct(self.all(&sig[1..sig.len() - 1])?),
            '{' => {
                let mut v = self.all(&sig[1..sig.len() - 1])?.into_iter();
                Entry(Box::new(v.next()?), Box::new(v.next()?))
            }
            _ => {
                let mut d = [0; 8];
                let n = unit(c);
                d[..n].copy_from_slice(self.bytes(n)?);
                Other(c, d)
            }
        })
    }
}

#[derive(Clone, Debug, Default)]
pub struct Message {
    /// 1 call, 2 answer, 3 error, 4 signal.
    pub kind: u8,
    pub serial: u32,
    pub answers: u32,
    pub path: String,
    pub interface: String,
    pub member: String,
    pub to: String,
    pub from: String,
    pub body: Vec<Value>,
    /// Nothing is to be started for this.
    pub quiet: bool,
}

impl Message {
    fn encode(&self) -> Vec<u8> {
        let mut body = Vec::new();
        self.body.iter().for_each(|v| write(&mut body, v));
        let sig: String = self.body.iter().map(Value::sig).collect();
        let mut fields = Vec::new();
        let mut field = |n: u8, v: Value| fields.push(Struct(vec![Byte(n), any(v)]));
        for (n, s) in [(2, &self.interface), (3, &self.member), (6, &self.to)] {
            if !s.is_empty() {
                field(n, text(s.clone()));
            }
        }
        if !self.path.is_empty() {
            field(1, Path(self.path.clone()));
        }
        if self.answers != 0 {
            field(5, Uint(self.answers));
        }
        let files = sig.matches('h').count() as u32;
        if !sig.is_empty() {
            field(8, Sig(sig));
        }
        if files > 0 {
            field(9, Uint(files));
        }
        let mut out = vec![b'l', self.kind, (self.quiet as u8) << 1, 1];
        out.extend((body.len() as u32).to_le_bytes());
        out.extend(self.serial.to_le_bytes());
        write(&mut out, &Array("(yv)".into(), fields));
        align(&mut out, 8);
        out.extend(body);
        out
    }

    /// The first message in `d` and how many bytes it took.
    fn decode(d: &[u8]) -> Option<(Message, usize)> {
        let mut r = Reader { d, at: 4, swap: *d.first()? == b'B' };
        let (size, serial, head) = (r.u32()? as usize, r.u32()?, r.u32()? as usize);
        let start = (16 + head).next_multiple_of(8);
        if d.len() < start + size {
            return None;
        }
        r.at = 12;
        let mut m = Message { kind: d[1], serial, ..Message::default() };
        let mut sig = String::new();
        for f in r.one("a(yv)")?.items() {
            let [Byte(n), v] = f.items() else { continue };
            let s = || v.str().unwrap_or_default().to_string();
            match n {
                1 => m.path = s(),
                2 => m.interface = s(),
                3 => m.member = s(),
                5 => m.answers = v.int()? as u32,
                6 => m.to = s(),
                7 => m.from = s(),
                8 => sig = s(),
                _ => {}
            }
        }
        let mut r = Reader { d: &d[start..start + size], at: 0, swap: d[0] == b'B' };
        m.body = r.all(&sig).unwrap_or_default();
        Some((m, start + size))
    }
}

pub struct Bus {
    sock: UnixStream,
    buf: Vec<u8>,
    serial: u32,
    pub name: String,
    pub waiting: VecDeque<Message>,
    /// Open files that came along.
    fds: VecDeque<OwnedFd>,
}

impl Bus {
    pub fn connect() -> Result<Bus> {
        let list = std::env::var("DBUS_SESSION_BUS_ADDRESS")
            .or_else(|_| std::env::var("XDG_RUNTIME_DIR").map(|d| format!("unix:path={d}/bus")))
            .map_err(|_| "no session bus")?;
        Bus::at(&list)
    }

    /// The bus with this address.
    pub fn at(list: &str) -> Result<Bus> {
        let sock = list
            .split(';')
            .filter_map(|a| a.strip_prefix("unix:"))
            .flat_map(|a| a.split(','))
            .find_map(|kv| match kv.split_once('=')? {
                ("path", p) => UnixStream::connect(p).ok(),
                ("abstract", p) => UnixStream::connect_addr(&SocketAddr::from_abstract_name(p).ok()?).ok(),
                _ => None,
            })
            .ok_or("no session bus")?;
        sock.set_read_timeout(Some(Duration::from_secs(5)))?;
        let mut b = Bus { sock, buf: Vec::new(), serial: 0, name: String::new(), waiting: VecDeque::new(), fds: VecDeque::new() };
        let who: String = unsafe { libc::getuid() }.to_string().bytes().map(|b| format!("{b:02x}")).collect();
        b.sock.write_all(format!("\0AUTH EXTERNAL {who}\r\n").as_bytes())?;
        let mut line = [0u8; 256];
        let n = b.sock.read(&mut line)?;
        if !line[..n].starts_with(b"OK") {
            return Err("the session bus refused us".into());
        }
        // Open files may go along.
        b.sock.write_all(b"NEGOTIATE_UNIX_FD\r\n")?;
        let _ = b.sock.read(&mut line)?;
        b.sock.write_all(b"BEGIN\r\n")?;
        let hello = b.call("org.freedesktop.DBus", "/org/freedesktop/DBus", "org.freedesktop.DBus", "Hello", vec![], 5)?;
        b.name = hello.first().and_then(|v| v.str()).unwrap_or_default().into();
        Ok(b)
    }

    pub fn fd(&self) -> RawFd {
        self.sock.as_raw_fd()
    }

    pub fn send(&mut self, mut m: Message) -> Result<u32> {
        self.serial += 1;
        m.serial = self.serial;
        self.sock.write_all(&m.encode())?;
        Ok(self.serial)
    }

    pub fn answer(&mut self, to: &Message, body: Vec<Value>) {
        let _ = self.send(Message { kind: 2, answers: to.serial, to: to.from.clone(), body, ..Message::default() });
    }

    pub fn refuse(&mut self, to: &Message) {
        let mut m = Message { kind: 3, answers: to.serial, to: to.from.clone(), ..Message::default() };
        m.body = vec![text("not offered")];
        // An error is named in field 4, which only errors have.
        self.serial += 1;
        m.serial = self.serial;
        let mut fields = vec![Struct(vec![Byte(4), any(text("org.freedesktop.DBus.Error.UnknownMethod"))])];
        fields.push(Struct(vec![Byte(5), any(Uint(m.answers))]));
        fields.push(Struct(vec![Byte(6), any(text(m.to.clone()))]));
        fields.push(Struct(vec![Byte(8), any(Sig("s".into()))]));
        let mut body = Vec::new();
        write(&mut body, &m.body[0]);
        let mut out = vec![b'l', 3, 0, 1];
        out.extend((body.len() as u32).to_le_bytes());
        out.extend(m.serial.to_le_bytes());
        write(&mut out, &Array("(yv)".into(), fields));
        align(&mut out, 8);
        out.extend(body);
        let _ = self.sock.write_all(&out);
    }

    /// Ask and wait for the answer; anything else that arrives is kept for later.
    pub fn call(&mut self, to: &str, path: &str, interface: &str, member: &str, body: Vec<Value>, secs: u64) -> Result<Vec<Value>> {
        let m = Message { kind: 1, to: to.into(), path: path.into(), interface: interface.into(), member: member.into(), body, ..Message::default() };
        self.ask(m, secs)
    }

    pub fn ask(&mut self, m: Message, secs: u64) -> Result<Vec<Value>> {
        let id = self.send(m)?;
        let end = Instant::now() + Duration::from_secs(secs);
        loop {
            let m = self.receive(end)?;
            match m.kind {
                2 if m.answers == id => return Ok(m.body),
                3 if m.answers == id => {
                    return Err(m.body.first().and_then(|v| v.str()).unwrap_or("the desktop refused").to_string().into());
                }
                _ => self.waiting.push_back(m),
            }
        }
    }

    pub fn receive(&mut self, end: Instant) -> Result<Message> {
        loop {
            if let Some((m, n)) = Message::decode(&self.buf) {
                self.buf.drain(..n);
                return Ok(m);
            }
            let left = end.saturating_duration_since(Instant::now()).max(Duration::from_millis(1));
            self.sock.set_read_timeout(Some(left))?;
            self.fill().map_err(|_| "the desktop did not answer")?;
        }
    }

    fn fill(&mut self) -> std::io::Result<()> {
        let mut d = [0u8; 8192];
        match super::wire::read_fds(self.sock.as_raw_fd(), &mut d, 0, &mut self.fds)? {
            0 => Err(std::io::ErrorKind::UnexpectedEof.into()),
            n => {
                self.buf.extend(&d[..n]);
                Ok(())
            }
        }
    }

    /// Everything that is there already, without waiting. None when the bus is gone.
    pub fn arrived(&mut self) -> Option<Vec<Message>> {
        let _ = self.sock.set_nonblocking(true);
        let gone = loop {
            match self.fill() {
                Ok(()) => {}
                Err(e) => break e.kind() != std::io::ErrorKind::WouldBlock,
            }
        };
        let _ = self.sock.set_nonblocking(false);
        if gone {
            return None;
        }
        let mut v: Vec<Message> = self.waiting.drain(..).collect();
        while let Some((m, n)) = Message::decode(&self.buf) {
            self.buf.drain(..n);
            v.push(m);
        }
        Some(v)
    }
}

/// How the desktop is set up to look, if it is there to answer: nothing is started for this.
pub fn taste() -> Option<Taste> {
    let (ours, gnome, needs) = ("org.freedesktop.appearance", "org.gnome.desktop.interface", "org.gnome.desktop.a11y.interface");
    let m = Message {
        kind: 1,
        quiet: true,
        to: PORTAL.into(),
        path: DESK.into(),
        interface: "org.freedesktop.portal.Settings".into(),
        member: "ReadAll".into(),
        body: vec![Array("s".into(), [ours, gnome, needs].map(text).to_vec())],
        ..Message::default()
    };
    let all = Bus::connect().ok()?.ask(m, 1).ok()?;
    let get = |of: &str, key: &str| all.first()?.field(of)?.field(key);
    let num = |key: &str| get(ours, key).and_then(|v| v.int());
    let is = |of: &str, key: &str| match get(of, key) {
        Some(Variant(v)) => {
            if let Bool(b) = **v {
                Some(b)
            } else {
                None
            }
        }
        _ => None,
    };
    let dark = num("color-scheme").map_or_else(|| get(gnome, "color-scheme").and_then(|v| v.str()).is_some_and(|v| v.contains("dark")), |n| n == 1);
    let strong = num("contrast") == Some(1) || is(needs, "high-contrast") == Some(true);
    let still = num("reduced-motion") == Some(1) || is(gnome, "enable-animations") == Some(false);
    Some(Taste { dark, strong, colours: None, still })
}

const PORTAL: &str = "org.freedesktop.portal.Desktop";
const DESK: &str = "/org/freedesktop/portal/desktop";

/// A way to the service that asks the person before a program may do something.
struct Portal {
    bus: Bus,
    asked: u32,
}

impl Portal {
    fn new() -> Result<Portal> {
        let mut bus = Bus::connect()?;
        let rule = "type='signal',interface='org.freedesktop.portal.Request',member='Response'";
        bus.call("org.freedesktop.DBus", "/org/freedesktop/DBus", "org.freedesktop.DBus", "AddMatch", vec![text(rule)], 5)?;
        // Newer desktops like to know who is asking; older ones have no such service.
        let who = vec![text("io.github.eggfine.jie"), table([])];
        let _ = bus.call(PORTAL, DESK, "org.freedesktop.host.portal.Registry", "Register", who, 2);
        Ok(Portal { bus, asked: 0 })
    }

    /// Ask, and wait for what the person answers; the last thing said is a table.
    fn ask(&mut self, part: &str, what: &str, mut body: Vec<Value>, mut how: Vec<(&'static str, Value)>, secs: u64) -> Result<Value> {
        self.asked += 1;
        how.push(("handle_token", text(format!("jie{}", self.asked))));
        body.push(table(how));
        let a = self.bus.call(PORTAL, DESK, part, what, body, 30)?;
        let request = a.first().and_then(|v| v.str()).unwrap_or_default().to_string();
        let end = Instant::now() + Duration::from_secs(secs);
        loop {
            let m = match self.bus.waiting.pop_front() {
                Some(m) => m,
                None => self.bus.receive(end)?,
            };
            if m.member == "Response" && m.path == request {
                let mut all = m.body.into_iter();
                return match all.next().and_then(|v| v.int()) {
                    Some(0) => Ok(all.next().unwrap_or(Bool(true))),
                    Some(2) => Err(tr("桌面没能让 Jie 看屏幕", "The desktop failed to show Jie the screen").into()),
                    _ => Err(tr("你没让 Jie 看屏幕", "Jie was not allowed to see the screen").into()),
                };
            }
        }
    }
}

/// A screen that the desktop shows us as a stream.
pub struct Cast {
    /// The way to where the pictures come from, and their number there.
    pub way: OwnedFd,
    pub node: u32,
    /// The pointer comes beside the pictures, not in them.
    pub loose: bool,
    /// Where the screen lies, in the desktop's own units.
    pub at: Option<(i32, i32)>,
    /// Ends the stream when it goes.
    _portal: Portal,
}

/// Ask for a screen. The person chooses once: `token` holds what the desktop wants to hear
/// the next time.
pub fn cast(pointer: bool, token: &mut String) -> Result<Cast> {
    const PART: &str = "org.freedesktop.portal.ScreenCast";
    let mut p = Portal::new()?;
    let none = || tr("这个桌面不让软件看着屏幕", "This desktop does not let programs watch the screen");
    let a = p.ask(PART, "CreateSession", vec![], vec![("session_handle_token", text("jie_cast"))], 10).map_err(|_| none())?;
    let session = a.field("session_handle").and_then(|s| s.str()).ok_or(none())?.to_string();
    let session = || Path(session.clone());
    let ask = vec![text(PART), text("AvailableCursorModes")];
    let modes = p.bus.call(PORTAL, DESK, "org.freedesktop.DBus.Properties", "Get", ask, 5).ok();
    let loose = modes.and_then(|m| m.first()?.int()).is_some_and(|m| m & 4 != 0);
    let mode = if loose { 4 } else { 1 + pointer as u32 };
    let mut how = vec![("types", Uint(1)), ("multiple", Bool(false)), ("cursor_mode", Uint(mode)), ("persist_mode", Uint(2))];
    if !token.is_empty() {
        how.push(("restore_token", text(token.clone())));
    }
    p.ask(PART, "SelectSources", vec![session()], how, 30)?;
    let a = p.ask(PART, "Start", vec![session(), text("")], vec![], 180)?;
    *token = a.field("restore_token").and_then(|t| t.str()).unwrap_or_default().into();
    let one = a.field("streams").and_then(|s| s.items().first()).ok_or(none())?.items().to_vec();
    let node = one.first().and_then(|n| n.int()).ok_or(none())? as u32;
    let at = one.get(1).and_then(|t| t.field("position")).and_then(|p| match p.items() {
        [x, y] => Some((x.int()?, y.int()?)),
        _ => None,
    });
    p.bus.call(PORTAL, DESK, PART, "OpenPipeWireRemote", vec![session(), table([])], 10)?;
    let way = p.bus.fds.pop_front().ok_or(none())?;
    Ok(Cast { way, node, loose, at, _portal: p })
}

/// Ask the desktop's own service for a picture of everything.
pub fn screenshot() -> Result<Image> {
    let how = vec![("interactive", Bool(false)), ("modal", Bool(false))];
    // The first time the person is asked whether Jie may: leave time to read.
    let a = Portal::new()?.ask("org.freedesktop.portal.Screenshot", "Screenshot", vec![text("")], how, 90)?;
    let uri = a.field("uri").and_then(|u| u.str()).ok_or("no picture came back")?;
    let path = unescape(uri.strip_prefix("file://").ok_or("no picture came back")?);
    let img = decode_png(&std::fs::read(&path)?);
    // Made for this one request; some desktops leave it in the pictures folder.
    let _ = std::fs::remove_file(&path);
    img
}

/// Let the desktop ask which program should open a file.
pub fn open_with(f: &std::path::Path) -> Result<()> {
    let mut b = Bus::connect()?;
    let file = std::fs::File::open(f)?;
    let m = Message {
        kind: 1,
        to: PORTAL.into(),
        path: DESK.into(),
        interface: "org.freedesktop.portal.OpenURI".into(),
        member: "OpenFile".into(),
        body: vec![text(""), Other('h', [0; 8]), table([("ask", Bool(true))])],
        ..Message::default()
    };
    b.serial += 1;
    let bytes = Message { serial: b.serial, ..m }.encode();
    super::wire::send_fds(b.fd(), &bytes, &[file.as_raw_fd()])?;
    let id = b.serial;
    let end = Instant::now() + Duration::from_secs(5);
    loop {
        let m = b.receive(end)?;
        match m.kind {
            2 if m.answers == id => return Ok(()),
            3 if m.answers == id => return Err("the desktop cannot ask".into()),
            _ => {}
        }
    }
}

/// A short message from the desktop itself, where Jie cannot place a window of its own.
pub fn notify(words: &str) -> Result<()> {
    let mut b = Bus::connect()?;
    let name = "org.freedesktop.Notifications";
    let none = || Array("s".into(), vec![]);
    let body = vec![text("Jie"), Uint(0), text(""), text(words), text(""), none(), table([("transient", Bool(true))]), Int(2500)];
    b.call(name, "/org/freedesktop/Notifications", name, "Notify", body, 2).map(|_| ())
}

/// Shortcuts that work everywhere, where only the desktop may listen to the keyboard.
pub struct Shortcuts {
    bus: Bus,
    session: String,
    keys: Vec<(u32, Hotkey)>,
}

const KEYS: &str = "org.freedesktop.portal.GlobalShortcuts";

impl Shortcuts {
    pub fn bind(keys: &[(u32, Hotkey)]) -> Result<Shortcuts> {
        let mut p = Portal::new()?;
        let rule = "type='signal',interface='org.freedesktop.portal.GlobalShortcuts',member='Activated'";
        p.bus.call("org.freedesktop.DBus", "/org/freedesktop/DBus", "org.freedesktop.DBus", "AddMatch", vec![text(rule)], 5)?;
        let a = p.ask(KEYS, "CreateSession", vec![], vec![("session_handle_token", text("jie"))], 5)?;
        let session = a.field("session_handle").and_then(|s| s.str()).ok_or("the desktop offers no shortcuts")?.to_string();
        let mut b = p.bus;
        let rows = keys.iter().map(|(id, h)| {
            let what = table([("description", text(describe(*id))), ("preferred_trigger", text(trigger(h)))]);
            Struct(vec![text(id.to_string()), what])
        });
        let rows = Array("(sa{sv})".into(), rows.collect());
        // The desktop may show a question first, so the answer is not waited for.
        let body = vec![Path(session.clone()), rows, text(""), table([("handle_token", text("jie_b"))])];
        b.call(PORTAL, DESK, KEYS, "BindShortcuts", body, 5)?;
        Ok(Shortcuts { bus: b, session, keys: keys.to_vec() })
    }

    pub fn same(&self, keys: &[(u32, Hotkey)]) -> bool {
        self.keys == keys
    }

    pub fn fd(&self) -> RawFd {
        self.bus.fd()
    }

    /// Shortcuts pressed since the last look. None when the bus is gone.
    pub fn read(&mut self) -> Option<Vec<u32>> {
        let all = self.bus.arrived()?;
        let hit = |m: &Message| m.member == "Activated" && m.body.first().and_then(|v| v.str()) == Some(&self.session);
        Some(all.iter().filter(|m| hit(m)).filter_map(|m| m.body.get(1)?.str()?.parse().ok()).collect())
    }
}

fn describe(id: u32) -> &'static str {
    match id {
        0 => tr("截图", "Screenshot"),
        1 => tr("把剪贴板贴在屏幕上", "Pin the clipboard"),
        2 => tr("长截图", "Scrolling capture"),
        3 => tr("识别文字", "Read text"),
        4 => tr("直接截整个屏幕", "Whole screen at once"),
        5 => tr("只选窗口", "Pick a window"),
        6 => tr("再截一次上次的区域", "The last area again"),
        8 => tr("录屏", "Record"),
        9 => tr("存下刚过去的一段", "Save what just happened"),
        _ => tr("打开历史", "Open the history"),
    }
}

fn trigger(h: &Hotkey) -> String {
    let mut s = String::new();
    for (on, name) in [(h.mods.ctrl, "CTRL+"), (h.mods.shift, "SHIFT+"), (h.mods.alt, "ALT+"), (h.meta, "LOGO+")] {
        if on {
            s.push_str(name);
        }
    }
    s + &match h.key {
        Key::Char(c) => c.to_string(),
        Key::F(n) => format!("F{n}"),
        Key::Print => "Print".into(),
        Key::Space => "space".into(),
        k => format!("{k:?}"),
    }
}

pub fn unescape(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        let hex = (b[i] == b'%').then(|| s.get(i + 1..i + 3).and_then(|h| u8::from_str_radix(h, 16).ok())).flatten();
        out.push(hex.unwrap_or(b[i]));
        i += if hex.is_some() { 3 } else { 1 };
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn messages_survive_the_trip() {
        let body = vec![
            text("你好"),
            table([("a", Uint(7)), ("b", Array("s".into(), vec![text("x"), text("yz")]))]),
            Struct(vec![Int(-3), any(Bool(true)), Array("(iiay)".into(), vec![Struct(vec![Int(1), Int(2), Array("y".into(), vec![Byte(9)])])])]),
            Array("{sv}".into(), vec![]),
        ];
        let m = Message { kind: 1, serial: 5, path: "/a".into(), member: "M".into(), to: "org.x".into(), body, ..Message::default() };
        let d = m.encode();
        let (back, n) = Message::decode(&d).unwrap();
        assert_eq!(n, d.len());
        assert_eq!((back.body, back.path, back.to), (m.body, m.path, m.to));
        assert!(Message::decode(&d[..d.len() - 1]).is_none());
        assert_eq!(unescape("/a%20b%E6%88%AA.png"), "/a b截.png");
    }
}
