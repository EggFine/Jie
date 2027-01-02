//! Wayland. Windows are layer surfaces where the desktop has them (Sway, Hyprland, KDE and
//! most others) and ordinary full-screen windows where it does not (GNOME).

use super::beside::Beside;
use super::dbus::Shortcuts;
use super::linux::{self, Clip, Hub};
use super::wire::{Arg, Ev, Kind, Shared, Wire};
use super::xkb::Keyboard;
use super::{Backend, Capture, Event, Paint, Result, Role, Skip, WinId};
use crate::app::{App, Ask};
use Arg::{F, Fd, I, S, U};
use jie_core::canvas::Canvas;
use jie_core::codec::{Effort, decode_png, encode_png};
use jie_core::config::{Hotkey, JOBS};
use jie_core::editor::Shot;
use jie_core::geom::{Point, Rect, pt, rect};
use jie_core::image::Image;
use jie_core::input::{Button, Cursor, Input, Key};
use std::collections::HashMap;
use std::io::{Read, Write};
use std::os::fd::{FromRawFd, OwnedFd};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Key repeat is up to each program here.
const T_REPEAT: u32 = 901;

#[derive(Default, Clone)]
struct Output {
    id: u32,
    name: u32,
    at: Point,
    /// Size in the desktop's own units, from xdg-output.
    size: (i32, i32),
    mode: (i32, i32),
    turn: i32,
    scale: i32,
    /// Patch of the pixel plane all of Jie's coordinates live on.
    px: Rect,
    k: f64,
}

/// One of the two pictures a window takes turns showing.
struct Buf {
    id: u32,
    mem: Shared,
    busy: bool,
    stale: Vec<Rect>,
}

struct Win {
    role: Role,
    r: Rect,
    out: usize,
    /// Layer surface, or the xdg surface under `top`.
    shell: u32,
    top: u32,
    viewport: u32,
    px: Vec<u32>,
    bufs: Vec<Buf>,
    /// Changed since the last commit, in window pixels.
    fresh: Vec<Rect>,
    frame: u32,
    opacity: f32,
    configured: bool,
    /// Size the desktop gave a full-screen window.
    given: (i32, i32),
    /// What the pointer looks like over it.
    cursor: Cursor,
    /// The pin a menu hangs from.
    parent: u32,
}

#[derive(Default)]
struct Globals {
    compositor: u32,
    shm: u32,
    wm: u32,
    layers: (u32, u32),
    viewporter: u32,
    screencopy: u32,
    sources: u32,
    copier: u32,
    shapes: u32,
    text: u32,
    relative: u32,
    vpointers: u32,
    /// Clipboard access without focus, when the desktop has it, else the ordinary kind.
    data: u32,
    data_free: bool,
    /// The ordinary kind, which also carries files.
    dnd: u32,
    xdg_out: u32,
    warper: u32,
}

/// A capture on its way.
#[derive(Default)]
struct Grab {
    id: u32,
    format: u32,
    size: (i32, i32),
    stride: i32,
    told: bool,
    flipped: bool,
    turn: Option<i32>,
    done: Option<bool>,
}

struct Wl {
    w: Wire,
    hub: Hub,
    g: Globals,
    seat: u32,
    pointer: u32,
    keyboard: u32,
    shape: u32,
    typing_id: u32,
    vpointer: u32,
    device: u32,
    outs: Vec<Output>,
    wins: HashMap<WinId, Win>,
    keys: Keyboard,
    /// Surface under the pointer, and where on the plane.
    over: u32,
    at: Point,
    serial: u32,
    enter: u32,
    focus: u32,
    click: (Instant, Point, u8, Button),
    held: u32,
    /// A window being moved: the pointer's own movement counts, not where it is on the window.
    pull: Option<(f64, f64)>,
    wheel: f64,
    notched: bool,
    repeat: (i32, i32, u32),
    typing: Option<(WinId, Rect)>,
    text_serial: u32,
    text_on: u32,
    preedit: (String, usize),
    commit: String,
    offer: Option<(u32, Vec<String>)>,
    offers: HashMap<u32, Vec<String>>,
    clip: Option<(u32, Arc<Clip>)>,
    grab: Grab,
    /// A file on its way to another program: its address, whether it was let go, and how
    /// it ended.
    carry: (String, bool, Option<bool>),
    /// Of the last press of a button.
    pressed: u32,
    /// Windows to take away at the end of the turn, when others need their focus until then.
    dying: Vec<WinId>,
    synced: Option<u32>,
    /// For small windows, where the desktop would place ours.
    beside: Option<Beside>,
    tray: Option<super::tray::Tray>,
    shortcuts: Option<Shortcuts>,
    /// Memory that a capture was copied into, with what it is like.
    #[allow(clippy::type_complexity)]
    spare: Option<((i32, i32, i32, u32), Shared, u32)>,
    watching: bool,
}

/// Looks at one area of the screen again and again.
pub struct Watch {
    x: Wl,
    r: Rect,
    pointer: bool,
}

pub fn watch(r: Rect, pointer: bool) -> Result<Box<dyn linux::film::Camera>> {
    let mut x = Wl::new(Hub::new(false))?;
    let none = x.g.screencopy == 0 && (x.g.copier == 0 || x.g.sources == 0);
    if none || (cfg!(debug_assertions) && std::env::var_os("JIE_CAST").is_some()) {
        let outs: Vec<_> = x.outs.iter().map(|o| ((o.at.x, o.at.y), o.px)).collect();
        return Ok(Box::new(super::cast::watch(r, pointer, &outs)?));
    }
    x.watching = true;
    Ok(Box::new(Watch { x, r, pointer }))
}

impl linux::film::Camera for Watch {
    fn shoot(&mut self, into: &mut Vec<u32>) -> Result<()> {
        self.x.pump(false)?;
        let n = self.x.out_at(self.r.center());
        let p = self.x.outs[n].px;
        let img = self.x.shoot(n, self.pointer)?;
        *into = if self.r == p { img.px } else { img.crop(self.r.offset(-p.x, -p.y)).px };
        Ok(())
    }

    fn follow(&mut self, x: i32, y: i32) {
        let p = self.x.outs[self.x.out_at(self.r.center())].px;
        (self.r.x, self.r.y) = (x.clamp(p.x, (p.right() - self.r.w).max(p.x)), y.clamp(p.y, (p.bottom() - self.r.h).max(p.y)));
    }
}

pub fn run(mut app: App, ask: Ask, listen: bool) -> Result<()> {
    let mut x = Wl::new(Hub::new(listen))?;
    app.start(&mut x);
    if ask != Ask::default() {
        app.ask(&mut x, ask);
        app.flush(&mut x);
    }
    loop {
        x.turn_end()?;
        if x.hub.quit {
            break;
        }
        x.pump(false)?;
        x.read_beside(&app);
        if x.hub.queue.is_empty() {
            let beside = x.beside.as_ref().map_or(-1, |b| b.fd());
            let fds = [x.w.fd(), x.tray.as_ref().map_or(-1, |t| t.fd()), x.shortcuts.as_ref().map_or(-1, |s| s.fd()), beside];
            x.w.flush()?;
            let ready = x.hub.wait(&fds);
            if ready[0] {
                x.pump(false)?;
            }
            if ready[1]
                && let Some(t) = &mut x.tray
            {
                t.read(&mut x.hub.queue);
            }
            if ready[2]
                && let Some(s) = &mut x.shortcuts
            {
                match s.read() {
                    Some(hits) => x.hub.queue.extend(hits.into_iter().map(Event::Hotkey)),
                    None => x.shortcuts = None,
                }
            }
        }
        while let Some(e) = x.next(&app) {
            app.on(&mut x, e);
        }
        app.flush(&mut x);
    }
    let Some((_, clip)) = &x.clip else { return Ok(()) };
    if x.g.data_free {
        linux::leave_clipboard(clip);
    } else if !x.hub.ended {
        // Nobody may take over the clipboard here: stay, with nothing else left of us, until
        // something new is copied.
        (x.tray, x.shortcuts) = (None, None);
        for id in x.wins.keys().copied().collect::<Vec<_>>() {
            x.destroy(id);
        }
        x.hub.retire();
        while x.clip.is_some() {
            x.pump(true)?;
        }
    }
    Ok(())
}

/// The keyboard as the desktop has it, letters and all.
pub fn keyboard() -> Result<Keyboard> {
    let mut x = Wl::new(Hub::quiet())?;
    x.sync()?;
    Ok(std::mem::replace(&mut x.keys, Keyboard::new()))
}

/// Hold the clipboard until somebody else copies something.
pub fn serve(clip: Clip, ready: impl FnOnce()) -> Result<()> {
    let mut x = Wl::new(Hub::new(false))?;
    x.own(clip)?;
    x.sync()?;
    ready();
    while x.clip.is_some() {
        x.pump(true)?;
    }
    Ok(())
}

impl Wl {
    fn read_beside(&mut self, app: &App) {
        if let Some(b) = &mut self.beside {
            match b.read(app) {
                Ok(all) => self.hub.queue.extend(all),
                Err(_) => self.beside = None,
            }
        }
    }

    /// The way to X, if this window is better off there.
    fn better_beside(&mut self, role: Role) -> Option<&mut Beside> {
        if self.g.layers.0 != 0 || !matches!(role, Role::Panel | Role::Mark | Role::Ghost | Role::Corner) {
            return None;
        }
        if self.beside.is_none() && std::env::var_os("DISPLAY").is_some() {
            self.beside = Beside::new(self.outs.iter().map(|o| o.px).collect()).ok();
        }
        self.beside.as_mut()
    }

    fn beside_has(&mut self, id: WinId) -> Option<&mut Beside> {
        self.beside.as_mut().filter(|b| b.has(id))
    }

    fn new(hub: Hub) -> Result<Wl> {
        let mut x = Wl {
            w: Wire::connect()?,
            hub,
            g: Globals::default(),
            seat: 0,
            pointer: 0,
            keyboard: 0,
            shape: 0,
            typing_id: 0,
            vpointer: 0,
            device: 0,
            outs: Vec::new(),
            wins: HashMap::new(),
            keys: Keyboard::new(),
            over: 0,
            at: pt(0, 0),
            serial: 0,
            enter: 0,
            focus: 0,
            click: (Instant::now(), pt(-99, -99), 0, Button::Left),
            held: 0,
            pull: None,
            wheel: 0.0,
            notched: false,
            repeat: (25, 600, 0),
            typing: None,
            text_serial: 0,
            text_on: 0,
            preedit: Default::default(),
            commit: String::new(),
            offer: None,
            offers: HashMap::new(),
            clip: None,
            grab: Grab::default(),
            carry: Default::default(),
            pressed: 0,
            dying: Vec::new(),
            synced: None,
            beside: None,
            tray: None,
            shortcuts: None,
            spare: None,
            watching: false,
        };
        let registry = x.w.object(Kind::Registry);
        x.w.send(1, 1, [U(registry)]);
        x.sync()?;
        if x.g.compositor == 0 || x.g.shm == 0 || x.outs.is_empty() {
            return Err("this desktop lacks the basics of Wayland".into());
        }
        x.late_globals();
        // Twice: the outputs answer first, then what hangs on them.
        x.sync()?;
        x.sync()?;
        x.lay_out();
        if let Some(o) = x.outs.first() {
            x.at = o.px.center();
        }
        Ok(x)
    }

    fn late_globals(&mut self) {
        if self.seat != 0 {
            if self.g.data != 0 {
                self.device = self.w.object(Kind::Device);
                self.w.send(self.g.data, 1, [U(self.device), U(self.seat)]);
            }
            if self.g.text != 0 {
                self.typing_id = self.w.object(Kind::TextInput);
                self.w.send(self.g.text, 1, [U(self.typing_id), U(self.seat)]);
            }
            if self.g.vpointers != 0 {
                self.vpointer = self.w.object(Kind::Quiet);
                self.w.send(self.g.vpointers, 0, [U(self.seat), U(self.vpointer)]);
            }
        }
        for i in 0..self.outs.len() {
            self.name_output(i);
        }
    }

    fn name_output(&mut self, i: usize) {
        if self.g.xdg_out != 0 {
            let id = self.w.object(Kind::XdgOutput);
            self.w.send(self.g.xdg_out, 1, [U(id), U(self.outs[i].id)]);
            // Its events say which one they are for by this pairing.
            self.w.adopt(id, Kind::XdgOutput);
            self.outs[i].scale = self.outs[i].scale.max(1);
            XDG.with_borrow_mut(|m| m.insert(id, self.outs[i].id));
        }
    }

    /// Work out every output's place on the pixel plane.
    fn lay_out(&mut self) {
        for o in &mut self.outs {
            let real = if o.turn % 2 == 1 { (o.mode.1, o.mode.0) } else { o.mode };
            if o.size.0 <= 0 {
                let s = o.scale.max(1);
                o.size = (real.0 / s, real.1 / s);
            }
            o.k = if o.size.0 > 0 { real.0 as f64 / o.size.0 as f64 } else { 1.0 };
            o.px = rect(0, 0, real.0, real.1);
        }
        let top = self.outs.iter().map(|o| o.k).fold(1.0, f64::max);
        for o in &mut self.outs {
            (o.px.x, o.px.y) = ((o.at.x as f64 * top).round() as i32, (o.at.y as f64 * top).round() as i32);
        }
    }

    fn out_at(&self, p: Point) -> usize {
        let near = |o: &Output| {
            let c = pt(p.x.clamp(o.px.x, o.px.right() - 1), p.y.clamp(o.px.y, o.px.bottom() - 1));
            (c.x - p.x).abs() + (c.y - p.y).abs()
        };
        (0..self.outs.len()).min_by_key(|&i| near(&self.outs[i])).unwrap_or(0)
    }

    // ---- talking to the desktop ----------------------------------------------------------

    /// Wait until the desktop has dealt with everything said so far.
    fn sync(&mut self) -> Result<()> {
        let id = self.w.object(Kind::Callback);
        self.w.send(1, 0, [U(id)]);
        self.synced = None;
        while self.synced != Some(id) {
            self.pump(true)?;
        }
        Ok(())
    }

    fn pump(&mut self, wait: bool) -> Result<()> {
        self.w.flush()?;
        self.w.read(wait)?;
        while let Some(e) = self.w.next() {
            self.handle(e)?;
        }
        Ok(())
    }

    fn turn_end(&mut self) -> Result<()> {
        for id in std::mem::take(&mut self.dying) {
            self.destroy(id);
        }
        self.w.flush()
    }

    fn handle(&mut self, mut e: Ev) -> Result<()> {
        let Some(kind) = self.w.kind(e.id) else { return Ok(()) };
        match (kind, e.op) {
            (Kind::Display, 0) => {
                let (who, _, what) = (e.u(), e.u(), e.s());
                return Err(format!("the desktop refused a request: {} ({who})", what.unwrap_or_default()).into());
            }
            (Kind::Display, 1) => {
                let id = e.u();
                self.w.forget(id);
            }
            (Kind::Registry, 0) => {
                let (name, what, version) = (e.u(), e.s().unwrap_or_default(), e.u());
                self.global(e.id, name, &what, version);
            }
            (Kind::Registry, 1) => {
                let name = e.u();
                self.outs.retain(|o| o.name != name);
                self.lay_out();
            }
            (Kind::Callback, _) => {
                if let Some((&id, w)) = self.wins.iter_mut().find(|w| w.1.frame == e.id) {
                    w.frame = 0;
                    self.show(id);
                } else {
                    self.synced = Some(e.id);
                }
            }
            (Kind::Buffer, _) => {
                let hit = self.wins.iter_mut().find_map(|(id, w)| w.bufs.iter_mut().find(|b| b.id == e.id).map(|b| (*id, b)));
                if let Some((id, b)) = hit {
                    b.busy = false;
                    self.show(id);
                }
            }
            (Kind::Output, op) => {
                let Some(o) = self.outs.iter_mut().find(|o| o.id == e.id) else { return Ok(()) };
                match op {
                    0 => {
                        o.at = pt(e.i(), e.i());
                        for _ in 0..3 {
                            e.i();
                        }
                        e.s();
                        e.s();
                        o.turn = e.i();
                    }
                    1 if e.u() & 1 != 0 => o.mode = (e.i(), e.i()),
                    2 => self.lay_out(),
                    3 => o.scale = e.i(),
                    _ => {}
                }
            }
            (Kind::XdgOutput, op) => {
                let of = XDG.with_borrow(|m| m.get(&e.id).copied());
                if let Some(o) = self.outs.iter_mut().find(|o| Some(o.id) == of) {
                    match op {
                        0 => o.at = pt(e.i(), e.i()),
                        1 => o.size = (e.i(), e.i()),
                        2 => self.lay_out(),
                        _ => {}
                    }
                }
            }
            (Kind::Seat, 0) => {
                let has = e.u();
                // One that was unplugged is dead for good, even when another one comes.
                if has & 1 == 0 && self.pointer != 0 {
                    if self.shape != 0 {
                        self.w.send(std::mem::take(&mut self.shape), 0, []);
                    }
                    self.w.send(std::mem::take(&mut self.pointer), 1, []);
                }
                if has & 2 == 0 && self.keyboard != 0 {
                    self.w.send(std::mem::take(&mut self.keyboard), 0, []);
                    (self.focus, self.repeat.2) = (0, 0);
                }
                if has & 1 != 0 && self.pointer == 0 {
                    self.pointer = self.w.object(Kind::Pointer);
                    self.w.send(self.seat, 0, [U(self.pointer)]);
                    if self.g.shapes != 0 {
                        self.shape = self.w.object(Kind::Quiet);
                        self.w.send(self.g.shapes, 1, [U(self.shape), U(self.pointer)]);
                    }
                    if self.g.relative != 0 {
                        let id = self.w.object(Kind::Relative);
                        self.w.send(self.g.relative, 1, [U(id), U(self.pointer)]);
                    }
                }
                if has & 2 != 0 && self.keyboard == 0 {
                    self.keyboard = self.w.object(Kind::Keyboard);
                    self.w.send(self.seat, 1, [U(self.keyboard)]);
                }
            }
            (Kind::Pointer, op) => self.pointer_event(op, &mut e),
            (Kind::Relative, 0) => {
                e.u();
                e.u();
                let (dx, dy) = (e.f(), e.f());
                let k = self.outs.get(self.out_at(self.at)).map_or(1.0, |o| o.k);
                if let Some(p) = &mut self.pull {
                    (p.0, p.1) = (p.0 + dx * k, p.1 + dy * k);
                    self.at = pt(p.0.round() as i32, p.1.round() as i32);
                    self.hub.queue.push_back(Event::Input(self.over, Input::Move(self.at, self.keys.mods())));
                }
            }
            (Kind::Keyboard, op) => self.keyboard_event(op, &mut e),
            (Kind::WmBase, 0) => {
                let s = e.u();
                self.w.send(self.g.wm, 3, [U(s)]);
            }
            (Kind::Layer, 0) => {
                let s = e.u();
                self.w.send(e.id, 6, [U(s)]);
                let size = (e.i(), e.i());
                self.configured(e.id, Some(size));
            }
            (Kind::XdgSurface, 0) => {
                let s = e.u();
                self.w.send(e.id, 4, [U(s)]);
                self.configured(e.id, None);
            }
            (Kind::Toplevel, 0) => {
                let size = (e.i(), e.i());
                if let Some(w) = self.wins.values_mut().find(|w| w.top == e.id) {
                    w.given = size;
                }
            }
            (Kind::Popup, 0) => {
                let at = (e.i() as f64, e.i() as f64);
                let of = self.wins.values().find(|w| w.top == e.id).and_then(|w| self.wins.get(&w.parent)).map(|p| (p.r, p.out));
                if let (Some((p, out)), Some(w)) = (of, self.wins.values_mut().find(|w| w.top == e.id)) {
                    let k = self.outs[out.min(self.outs.len() - 1)].k;
                    (w.r.x, w.r.y) = (p.x + (at.0 * k) as i32, p.y + (at.1 * k) as i32);
                }
            }
            (Kind::Layer | Kind::Toplevel | Kind::Popup, 1) => {
                if let Some((id, _)) = self.wins.iter().find(|w| w.1.shell == e.id || w.1.top == e.id) {
                    self.hub.queue.push_back(Event::Leave(*id));
                }
            }
            (Kind::Frame, op) if e.id == self.grab.id => match op {
                0 => {
                    self.grab.format = e.u();
                    self.grab.size = (e.i(), e.i());
                    self.grab.stride = e.i();
                    self.grab.told = true;
                }
                1 => self.grab.flipped = e.u() & 1 != 0,
                2 => self.grab.done = Some(true),
                3 => self.grab.done = Some(false),
                _ => {}
            },
            (Kind::CopySession, op) => match op {
                0 => {
                    self.grab.size = (e.i(), e.i());
                    self.grab.stride = self.grab.size.0 * 4;
                }
                1 => {
                    let f = e.u();
                    if f <= 1 || !self.grab.told && self.grab.format == 0xFFFF_FFFF {
                        self.grab.format = f;
                    }
                }
                4 => self.grab.told = true,
                5 => self.grab.done = Some(false),
                _ => {}
            },
            (Kind::CopyFrame, op) => match op {
                0 => self.grab.turn = Some(e.i()),
                3 => self.grab.done = Some(true),
                4 => self.grab.done = Some(false),
                _ => {}
            },
            (Kind::TextInput, op) => self.text_event(op, &mut e),
            (Kind::Device, op) => {
                // The ordinary clipboard has drag and drop in between.
                let selection = if self.g.data_free { 1 } else { 5 };
                if op == 0 {
                    let id = e.u();
                    self.w.adopt(id, Kind::Offer);
                    self.offers.insert(id, Vec::new());
                } else if op == selection {
                    let id = e.u();
                    self.offer = self.offers.remove(&id).map(|m| (id, m));
                    self.offers.clear();
                }
            }
            (Kind::Offer, 0) => {
                if let (Some(v), Some(m)) = (self.offers.get_mut(&e.id), e.s()) {
                    v.push(m);
                }
            }
            (Kind::Carry, 1) => {
                let Some(fd) = self.w.take_fd() else { return Ok(()) };
                let _ = std::fs::File::from(fd).write_all(self.carry.0.as_bytes());
            }
            // Some send this one after the other.
            (Kind::Carry, 2) => self.carry.2 = self.carry.2.or(Some(false)),
            (Kind::Carry, 3) => self.carry.1 = true,
            (Kind::Carry, 4) => self.carry.2 = Some(true),
            (Kind::Source, op) => {
                let (send, gone) = if self.g.data_free { (0, 1) } else { (1, 2) };
                if op == send {
                    let gnome = e.s().is_some_and(|k| k.contains("gnome"));
                    let Some(fd) = self.w.take_fd() else { return Ok(()) };
                    if let Some((id, clip)) = &self.clip
                        && *id == e.id
                    {
                        let clip = clip.clone();
                        // The reader may be slow: never wait for it here.
                        std::thread::spawn(move || {
                            let _ = std::fs::File::from(fd).write_all(&match &*clip {
                                Clip::Png(d) => std::borrow::Cow::Borrowed(d.as_slice()),
                                Clip::Text(t) => t.as_bytes().into(),
                                Clip::File(u) => linux::file_words(u, gnome).into(),
                            });
                        });
                    }
                } else if op == gone {
                    if self.clip.as_ref().is_some_and(|c| c.0 == e.id) {
                        self.clip = None;
                    }
                    self.w.send(e.id, 1, []);
                }
            }
            _ => {}
        }
        Ok(())
    }

    fn global(&mut self, registry: u32, name: u32, what: &str, version: u32) {
        let plain = std::env::var_os("JIE_PLAIN").is_some();
        let bind = |w: &mut Wire, kind: Kind, most: u32| {
            let id = w.object(kind);
            let v = version.min(most);
            let head = [U(name), S(what), U(v), U(id)];
            w.send_with(registry, 0, head);
            id
        };
        let w = &mut self.w;
        let g = &mut self.g;
        match what {
            "wl_compositor" => g.compositor = bind(w, Kind::Quiet, 4),
            "wl_shm" => g.shm = bind(w, Kind::Quiet, 1),
            "xdg_wm_base" => g.wm = bind(w, Kind::WmBase, 2),
            "wp_viewporter" => g.viewporter = bind(w, Kind::Quiet, 1),
            "wp_cursor_shape_manager_v1" => g.shapes = bind(w, Kind::Quiet, 1),
            "zwp_text_input_manager_v3" => g.text = bind(w, Kind::Quiet, 1),
            "zwp_relative_pointer_manager_v1" => g.relative = bind(w, Kind::Quiet, 1),
            "zxdg_output_manager_v1" => g.xdg_out = bind(w, Kind::Quiet, 2),
            "wp_pointer_warp_v1" => g.warper = bind(w, Kind::Quiet, 1),
            "wl_seat" if self.seat == 0 => self.seat = bind(w, Kind::Seat, 5),
            "wl_output" => {
                let id = bind(w, Kind::Output, 2);
                self.outs.push(Output { id, name, scale: 1, k: 1.0, ..Output::default() });
            }
            "wl_data_device_manager" => {
                g.dnd = bind(w, Kind::Quiet, 3);
                if !g.data_free {
                    g.data = g.dnd;
                }
            }
            _ if plain => {}
            "zwlr_layer_shell_v1" => g.layers = (bind(w, Kind::Quiet, 4), version.min(4)),
            "zwlr_screencopy_manager_v1" => g.screencopy = bind(w, Kind::Quiet, 1),
            "ext_output_image_capture_source_manager_v1" => g.sources = bind(w, Kind::Quiet, 1),
            "ext_image_copy_capture_manager_v1" => g.copier = bind(w, Kind::Quiet, 1),
            "zwlr_virtual_pointer_manager_v1" => g.vpointers = bind(w, Kind::Quiet, 1),
            "ext_data_control_manager_v1" | "zwlr_data_control_manager_v1" if !g.data_free => {
                g.data = bind(w, Kind::Quiet, 1);
                g.data_free = true;
            }
            _ => {}
        }
    }

    // ---- pointer and keyboard -----------------------------------------------------------------

    fn spot(&self, surface: u32, x: f64, y: f64) -> Point {
        let Some(w) = self.wins.get(&surface) else { return self.at };
        let k = self.outs[w.out.min(self.outs.len() - 1)].k;
        pt(w.r.x + (x * k).floor() as i32, w.r.y + (y * k).floor() as i32)
    }

    fn pointer_event(&mut self, op: u16, e: &mut Ev) {
        let mods = self.keys.mods();
        match op {
            0 => {
                self.enter = e.u();
                self.over = e.u();
                self.at = self.spot(self.over, e.f(), e.f());
                if let Some(c) = self.wins.get(&self.over).map(|w| w.cursor) {
                    self.shape(c);
                }
                self.hub.queue.push_back(Event::Input(self.over, Input::Move(self.at, mods)));
            }
            1 => {
                e.u();
                e.u();
                if self.wins.get(&self.over).is_some_and(|w| matches!(w.role, Role::Pin | Role::Corner)) && self.pull.is_none() {
                    self.hub.queue.push_back(Event::Leave(self.over));
                }
            }
            2 if self.pull.is_none() => {
                e.u();
                self.at = self.spot(self.over, e.f(), e.f());
                self.hub.queue.push_back(Event::Input(self.over, Input::Move(self.at, mods)));
            }
            3 => {
                self.serial = e.u();
                let (_, code, down) = (e.u(), e.u(), e.u() == 1);
                let button = match code {
                    0x110 => Button::Left,
                    0x111 => Button::Right,
                    0x112 => Button::Middle,
                    _ => return,
                };
                let at = self.at;
                if !down {
                    self.held = self.held.saturating_sub(1);
                    if self.held == 0 {
                        self.pull = None;
                    }
                    return self.hub.queue.push_back(Event::Input(self.over, Input::Up { at, button, mods }));
                }
                self.held += 1;
                self.pressed = self.serial;
                let (t, p, n, b) = self.click;
                let near = (p.x - at.x).abs() <= 4 && (p.y - at.y).abs() <= 4;
                let clicks = if b == button && near && t.elapsed() < Duration::from_millis(400) { n + 1 } else { 1 };
                self.click = (Instant::now(), at, clicks, button);
                self.hub.queue.push_back(Event::Input(self.over, Input::Down { at, button, clicks, mods }));
            }
            4 => {
                let (_, axis, v) = (e.u(), e.u(), e.f());
                if axis == 0 && !self.notched {
                    // A touchpad: count its movement in notches of a wheel.
                    self.wheel += v / 15.0;
                    self.turn_wheel();
                }
                self.notched = false;
            }
            8 => {
                let (axis, n) = (e.u(), e.i());
                if axis == 0 {
                    self.notched = true;
                    self.wheel += n as f64;
                    self.turn_wheel();
                }
            }
            _ => {}
        }
    }

    fn turn_wheel(&mut self) {
        let n = self.wheel.trunc();
        if n != 0.0 {
            self.wheel -= n;
            let i = Input::Wheel { at: self.at, steps: -n as f32, mods: self.keys.mods() };
            self.hub.queue.push_back(Event::Input(self.over, i));
        }
    }

    fn keyboard_event(&mut self, op: u16, e: &mut Ev) {
        match op {
            0 => {
                let (format, size) = (e.u(), e.u() as usize);
                let Some(fd) = self.w.take_fd() else { return };
                if format != 1 {
                    return;
                }
                use std::os::fd::AsRawFd;
                unsafe {
                    let p = libc::mmap(std::ptr::null_mut(), size, libc::PROT_READ, libc::MAP_PRIVATE, fd.as_raw_fd(), 0);
                    if p != libc::MAP_FAILED {
                        self.keys.set_map(std::slice::from_raw_parts(p.cast::<u8>(), size));
                        libc::munmap(p, size);
                    }
                }
            }
            1 => {
                self.serial = e.u();
                self.focus = e.u();
            }
            2 => {
                (self.focus, self.repeat.2) = (0, 0);
            }
            3 => {
                self.serial = e.u();
                let (_, code, down) = (e.u(), e.u(), e.u() == 1);
                if down {
                    self.repeat.2 = code;
                    if self.repeat.0 > 0 {
                        self.hub.after(self.repeat.1.max(1) as u32, T_REPEAT);
                    }
                    self.press(code);
                } else {
                    if self.repeat.2 == code {
                        self.repeat.2 = 0;
                    }
                    let key = self.keys.key(code);
                    if self.typing.is_none() && self.focus != 0 && matches!(key, Key::Space | Key::Alt) {
                        self.hub.queue.push_back(Event::Input(self.focus, Input::Lift(key)));
                    }
                }
            }
            4 => {
                e.u();
                let (held, latched, locked, group) = (e.u(), e.u(), e.u(), e.u());
                self.keys.set_mods(held, latched, locked, group);
            }
            5 => (self.repeat.0, self.repeat.1) = (e.i(), e.i()),
            _ => {}
        }
    }

    fn press(&mut self, code: u32) {
        if self.focus == 0 {
            return;
        }
        let (k, m, id) = (self.keys.key(code), self.keys.mods(), self.focus);
        if self.keys.meta() {
            return self.hub.queue.push_back(Event::MetaKey(id, k, m));
        }
        self.hub.queue.push_back(Event::Input(id, Input::Key(k, m)));
        if !m.ctrl
            && !m.alt
            && self.typing.is_some()
            && let Some(t) = self.keys.text(code)
        {
            self.hub.queue.push_back(Event::Input(id, Input::Text(t)));
        }
    }

    fn next(&mut self, app: &App) -> Option<Event> {
        loop {
            let e = self.hub.queue.pop_front()?;
            if matches!(e, Event::Timer(T_REPEAT)) {
                if self.repeat.2 != 0 && self.repeat.0 > 0 {
                    self.hub.after((1000 / self.repeat.0).max(5) as u32, T_REPEAT);
                    self.press(self.repeat.2);
                }
                continue;
            }
            // Only the newest pointer position matters, except while drawing.
            if matches!((&e, self.hub.queue.front()), (Event::Input(a, Input::Move(..)), Some(Event::Input(b, Input::Move(..)))) if a == b)
                && !app.wants_every_move()
            {
                continue;
            }
            return Some(e);
        }
    }

    // ---- input method -------------------------------------------------------------------------

    fn text_event(&mut self, op: u16, e: &mut Ev) {
        match op {
            0 => {
                self.text_on = e.u();
                self.tell_input_method();
            }
            1 => self.text_on = 0,
            2 => {
                let (t, at) = (e.s().unwrap_or_default(), e.i());
                let at = (at.max(0) as usize).min(t.len());
                self.preedit = (t, at);
            }
            3 => self.commit = e.s().unwrap_or_default(),
            5 => {
                let id = self.text_on;
                let (commit, (pre, at)) = (std::mem::take(&mut self.commit), std::mem::take(&mut self.preedit));
                if !commit.is_empty() {
                    self.hub.queue.push_back(Event::Input(id, Input::Preedit(String::new(), 0)));
                    self.hub.queue.push_back(Event::Input(id, Input::Text(commit)));
                }
                self.hub.queue.push_back(Event::Input(id, Input::Preedit(pre, at)));
            }
            _ => {}
        }
    }

    fn tell_input_method(&mut self) {
        let t = self.typing_id;
        if t == 0 || self.text_on == 0 {
            return;
        }
        match self.typing {
            Some((id, c)) if id == self.text_on => {
                let Some(w) = self.wins.get(&id) else { return };
                let k = self.outs[w.out.min(self.outs.len() - 1)].k;
                let s = |v: i32| (v as f64 / k).round() as i32;
                self.w.send(t, 1, []);
                self.w.send(t, 5, [U(0), U(0)]);
                self.w.send(t, 6, [I(s(c.x - w.r.x)), I(s(c.y - w.r.y)), I(s(c.w).max(1)), I(s(c.h).max(1))]);
            }
            _ => self.w.send(t, 2, []),
        }
        self.w.send(t, 7, []);
        self.text_serial += 1;
    }

    // ---- windows ----------------------------------------------------------------------------------

    fn buffer(&mut self, w: i32, h: i32) -> Result<Buf> {
        let bytes = (w * h * 4) as usize;
        let (mem, fd) = Shared::new(bytes)?;
        let pool = self.w.object(Kind::Quiet);
        self.w.send(self.g.shm, 0, [U(pool), Fd(fd), I(bytes as i32)]);
        let id = self.w.object(Kind::Buffer);
        // Format 0 is colour with transparency.
        self.w.send(pool, 0, [U(id), I(0), I(w), I(h), I(w * 4), U(0)]);
        self.w.send(pool, 1, []);
        Ok(Buf { id, mem, busy: false, stale: vec![rect(0, 0, w, h)] })
    }

    fn configured(&mut self, shell: u32, size: Option<(i32, i32)>) {
        if let Some(w) = self.wins.values_mut().find(|w| w.shell == shell) {
            w.configured = true;
            if let Some(s) = size {
                w.given = s;
            }
        }
    }

    fn layer(&mut self, surface: u32, out: usize, r: Option<Rect>, keys: u32) -> u32 {
        let id = self.w.object(Kind::Layer);
        let o = self.outs[out].clone();
        self.w.send_with(self.g.layers.0, 0, [U(id), U(surface), U(o.id), U(3), S("jie")]);
        match r {
            None => {
                self.w.send(id, 0, [U(0), U(0)]);
                self.w.send(id, 1, [U(15)]);
            }
            Some(r) => {
                self.size_layer(id, &o, r);
                self.w.send(id, 1, [U(1 | 4)]);
            }
        }
        self.w.send(id, 2, [I(-1)]);
        let keys = if keys == 2 && self.g.layers.1 < 4 { 0 } else { keys };
        self.w.send(id, 4, [U(keys)]);
        id
    }

    fn size_layer(&mut self, id: u32, o: &Output, r: Rect) {
        let s = |v: i32| (v as f64 / o.k).round() as i32;
        self.w.send(id, 0, [I(s(r.w).max(1)), I(s(r.h).max(1))]);
        self.w.send(id, 3, [I(s(r.y - o.px.y)), I(0), I(0), I(s(r.x - o.px.x))]);
    }

    fn attach(&mut self, role: Role, r: Rect, out: usize, surface: u32) -> Result<(u32, u32)> {
        let parent = self.wins.values().find(|w| w.role == Role::Pin && w.r.contains(pt(r.x, r.y))).map(|w| (w.shell, w.r));
        let hang = role == Role::Menu && parent.is_some() && self.g.wm != 0;
        if self.g.layers.0 != 0 && !hang {
            let keys = match role {
                Role::Overlay | Role::Menu => 1,
                Role::Pin | Role::Window => 2,
                Role::Panel | Role::Mark | Role::Corner | Role::Ghost => 0,
            };
            let whole = role == Role::Overlay && r == self.outs[out].px;
            let id = self.layer(surface, out, (!whole).then_some(r), keys);
            if role == Role::Ghost && self.g.layers.1 >= 2 && self.wins.values().any(|w| w.role == Role::Panel && w.r.intersects(&r)) {
                self.w.send(id, 8, [U(2)]);
            }
            return Ok((id, 0));
        }
        if self.g.wm == 0 {
            return Err("this desktop cannot open windows".into());
        }
        let shell = self.w.object(Kind::XdgSurface);
        self.w.send(self.g.wm, 2, [U(shell), U(surface)]);
        let k = self.outs[out].k;
        let s = |v: i32| (v as f64 / k).round() as i32;
        if let (true, Some((over, pr))) = (hang, parent) {
            let pos = self.w.object(Kind::Quiet);
            self.w.send(self.g.wm, 1, [U(pos)]);
            self.w.send(pos, 1, [I(s(r.w)), I(s(r.h))]);
            self.w.send(pos, 2, [I(s(r.x - pr.x).max(0)), I(s(r.y - pr.y).max(0)), I(1), I(1)]);
            // Hang from the top left corner, down and to the right, sliding to fit.
            self.w.send(pos, 3, [U(5)]);
            self.w.send(pos, 4, [U(8)]);
            self.w.send(pos, 5, [U(3)]);
            let top = self.w.object(Kind::Popup);
            let layered = self.g.layers.0 != 0;
            self.w.send(shell, 2, [U(top), U(if layered { 0 } else { over }), U(pos)]);
            if layered {
                self.w.send(over, 5, [U(top)]);
            }
            self.w.end(pos, 0);
            // The desktop tells when something else is clicked.
            self.w.send(top, 1, [U(self.seat), U(self.serial)]);
            return Ok((shell, top));
        }
        let top = self.w.object(Kind::Toplevel);
        self.w.send(shell, 1, [U(top)]);
        self.w.send_with(top, 3, [S("io.github.eggfine.jie")]);
        self.w.send_with(top, 2, [S("Jie")]);
        if role == Role::Overlay {
            self.w.send(top, 11, [U(self.outs[out].id)]);
        } else {
            self.w.send(top, 7, [I(s(r.w)), I(s(r.h))]);
            self.w.send(top, 8, [I(s(r.w)), I(s(r.h))]);
        }
        Ok((shell, top))
    }

    /// Commit what has changed, if the desktop is ready to look.
    fn show(&mut self, id: WinId) {
        let Some(w) = self.wins.get_mut(&id) else { return };
        if !w.configured || w.frame != 0 || w.fresh.is_empty() || w.px.is_empty() {
            return;
        }
        let (bw, bh) = (w.r.w.max(1), w.r.h.max(1));
        let n = match w.bufs.iter().position(|b| !b.busy) {
            Some(n) => n,
            // Two are in use: the next release calls again.
            None if w.bufs.len() >= 2 => return,
            None => {
                let Ok(b) = self.buffer(bw, bh) else { return };
                let w = self.wins.get_mut(&id).unwrap();
                w.bufs.push(b);
                w.bufs.len() - 1
            }
        };
        let w = self.wins.get_mut(&id).unwrap();
        let alpha = (w.opacity * 256.0) as u32;
        let b = &mut w.bufs[n];
        let (to, stride) = (b.mem.px(), bw as usize);
        for a in b.stale.drain(..) {
            for y in a.y as usize..a.bottom() as usize {
                let span = y * stride + a.x as usize..y * stride + a.right() as usize;
                if alpha >= 256 {
                    to[span.clone()].copy_from_slice(&w.px[span]);
                } else {
                    for (d, s) in to[span.clone()].iter_mut().zip(&w.px[span]) {
                        let (rb, ag) = ((s & 0xFF00FF) * alpha, (s >> 8 & 0xFF00FF) * alpha);
                        *d = rb >> 8 & 0xFF00FF | ag & 0xFF00FF00;
                    }
                }
            }
        }
        b.busy = true;
        let (buf, fresh, view) = (b.id, std::mem::take(&mut w.fresh), w.viewport);
        let (k, given, top) = (self.outs[w.out.min(self.outs.len() - 1)].k, w.given, w.role == Role::Overlay);
        let frame = self.w.object(Kind::Callback);
        self.wins.get_mut(&id).unwrap().frame = frame;
        self.w.send(id, 1, [U(buf), I(0), I(0)]);
        for d in fresh {
            self.w.send(id, 9, [I(d.x), I(d.y), I(d.w), I(d.h)]);
        }
        let size = if top && given.0 > 0 { given } else { ((bw as f64 / k).round() as i32, (bh as f64 / k).round() as i32) };
        if view != 0 {
            self.w.send(view, 2, [I(size.0.max(1)), I(size.1.max(1))]);
        } else {
            self.w.send(id, 8, [I(k.round() as i32)]);
        }
        self.w.send(id, 3, [U(frame)]);
        self.w.send(id, 6, []);
    }

    fn destroy(&mut self, id: WinId) {
        let Some(w) = self.wins.remove(&id) else { return };
        if w.top != 0 {
            self.w.end(w.top, 0);
            self.w.end(w.shell, 0);
        } else {
            self.w.end(w.shell, 7);
        }
        if w.viewport != 0 {
            self.w.end(w.viewport, 0);
        }
        self.w.end(id, 0);
        for b in &w.bufs {
            self.w.end(b.id, 0);
        }
        if self.focus == id {
            self.focus = 0;
        }
        if w.role == Role::Overlay && !self.wins.values().any(|w| w.role == Role::Overlay) {
            self.sink_pins(false);
        }
    }

    fn surface(&mut self) -> (u32, u32) {
        let s = self.w.object(Kind::Quiet);
        self.w.send(self.g.compositor, 0, [U(s)]);
        let mut v = 0;
        if self.g.viewporter != 0 {
            v = self.w.object(Kind::Quiet);
            self.w.send(self.g.viewporter, 1, [U(v), U(s)]);
        }
        (s, v)
    }

    fn shape(&mut self, c: Cursor) {
        let n = match c {
            Cursor::Arrow | Cursor::Hidden => 1,
            Cursor::Hand => 4,
            Cursor::Cross => 8,
            Cursor::Text => 9,
            Cursor::Move => 13,
            Cursor::SizeWE => 26,
            Cursor::SizeNS => 27,
            Cursor::SizeNESW => 28,
            Cursor::SizeNWSE => 29,
        };
        if self.shape != 0 {
            self.w.send(self.shape, 1, [U(self.enter), U(n)]);
        }
    }

    /// Who is in front within a layer is up to the desktop: while a screenshot is being
    /// taken the pins, which are part of the picture, go one layer down.
    fn sink_pins(&mut self, down: bool) {
        if self.g.layers.1 < 2 {
            return;
        }
        for (id, w) in &self.wins {
            if w.role == Role::Pin && w.top == 0 {
                self.w.send(w.shell, 8, [U(if down { 2 } else { 3 })]);
                self.w.send(*id, 6, []);
            }
        }
    }

    fn no_input(&mut self, surface: u32) {
        let r = self.w.object(Kind::Quiet);
        self.w.send(self.g.compositor, 1, [U(r)]);
        self.w.send(surface, 5, [U(r)]);
        self.w.send(r, 0, []);
    }

    // ---- pictures -----------------------------------------------------------------------------------

    fn shoot(&mut self, n: usize, pointer: bool) -> Result<Image> {
        let o = self.outs[n].clone();
        self.grab = Grab { format: 0xFFFF_FFFF, ..Grab::default() };
        let mut extra = Vec::new();
        if self.g.screencopy != 0 {
            self.grab.id = self.w.object(Kind::Frame);
            self.w.send(self.g.screencopy, 0, [U(self.grab.id), I(pointer as i32), U(o.id)]);
        } else if self.g.copier != 0 && self.g.sources != 0 {
            let src = self.w.object(Kind::Quiet);
            self.w.send(self.g.sources, 0, [U(src), U(o.id)]);
            let session = self.w.object(Kind::CopySession);
            self.w.send(self.g.copier, 0, [U(session), U(src), U(pointer as u32)]);
            extra = vec![(session, 1), (src, 0)];
        } else {
            return Err("no way to see the screen".into());
        }
        while !self.grab.told && self.grab.done.is_none() {
            self.pump(true)?;
        }
        let ((w, h), stride) = (self.grab.size, self.grab.stride);
        if self.grab.done.is_some() || w <= 0 || h <= 0 || stride < w * 4 {
            return Err("the desktop refused to show the screen".into());
        }
        let bytes = (stride * h) as usize;
        let like = (w, h, stride, self.grab.format);
        // Who watches the screen uses the same piece of memory again.
        let (mem, buf) = match self.spare.take() {
            Some((old, mem, buf)) if old == like => (mem, buf),
            other => {
                if let Some((_, _, buf)) = other {
                    self.w.end(buf, 0);
                }
                let (mem, fd) = Shared::new(bytes)?;
                let (pool, buf) = (self.w.object(Kind::Quiet), self.w.object(Kind::Quiet));
                self.w.send(self.g.shm, 0, [U(pool), Fd(fd), I(bytes as i32)]);
                self.w.send(pool, 0, [U(buf), I(0), I(w), I(h), I(stride), U(self.grab.format)]);
                self.w.send(pool, 1, []);
                (mem, buf)
            }
        };
        if extra.is_empty() {
            self.w.send(self.grab.id, 0, [U(buf)]);
            extra.push((self.grab.id, 1));
        } else {
            let f = self.w.object(Kind::CopyFrame);
            self.w.send(extra[0].0, 0, [U(f)]);
            self.w.send(f, 1, [U(buf)]);
            self.w.send(f, 2, [I(0), I(0), I(w), I(h)]);
            self.w.send(f, 3, []);
            extra.insert(0, (f, 0));
        }
        while self.grab.done.is_none() {
            self.pump(true)?;
        }
        for (id, op) in extra {
            self.w.end(id, op);
        }
        if self.grab.done != Some(true) {
            self.w.end(buf, 0);
            return Err("the desktop could not copy the screen".into());
        }
        let convert = reader(self.grab.format).ok_or("the screen uses a colour format Jie does not know")?;
        let mut img = Image::new(w, h);
        for y in 0..h {
            let from = if self.grab.flipped { h - 1 - y } else { y };
            let line = &mem.px()[(from * stride / 4) as usize..][..w as usize];
            for (d, s) in img.row_mut(y).iter_mut().zip(line) {
                *d = convert(*s);
            }
        }
        if self.watching {
            self.spare = Some((like, mem, buf));
        } else {
            self.w.end(buf, 0);
        }
        Ok(upright(img, self.grab.turn.unwrap_or(o.turn)))
    }

    /// Through the desktop's own service: one picture of everything, in real pixels.
    fn ask_portal(&mut self) -> Result<Vec<Image>> {
        let all = super::dbus::screenshot()?;
        let (x0, y0) = (self.outs.iter().map(|o| o.at.x).min().unwrap_or(0), self.outs.iter().map(|o| o.at.y).min().unwrap_or(0));
        let wide = self.outs.iter().map(|o| o.at.x + o.size.0).max().unwrap_or(1) - x0;
        let k = all.w as f64 / wide.max(1) as f64;
        let part = |o: &Output| {
            let s = |v: i32| (v as f64 * k).round() as i32;
            let p = all.crop(rect(s(o.at.x - x0), s(o.at.y - y0), s(o.size.0), s(o.size.1)));
            // Screens with different scales share one picture at the largest.
            if (p.w, p.h) == (o.px.w, o.px.h) { p } else { p.resized(o.px.w, o.px.h) }
        };
        Ok(self.outs.iter().map(part).collect())
    }

    /// What is on the screens now.
    fn look(&mut self) -> Result<Capture> {
        let direct = self.g.screencopy != 0 || self.g.copier != 0;
        let imgs = if direct { (0..self.outs.len()).map(|n| self.shoot(n, false)).collect::<Result<Vec<_>>>()? } else { self.ask_portal()? };
        let shots = imgs.into_iter().zip(&self.outs).map(|(i, o)| {
            let i = if (i.w, i.h) == (o.px.w, o.px.h) { i } else { i.resized(o.px.w, o.px.h) };
            Shot::new(i, pt(o.px.x, o.px.y), o.k as f32)
        });
        // Wayland tells nobody where windows are. Blocks are found by looking at the picture.
        Ok(Capture { shots: shots.collect(), wins: Vec::new(), pointer: self.at })
    }

    /// Carry a file with the pointer, which is pressed on the window `from`.
    fn carry(&mut self, from: WinId, f: &Path, small: &Image) -> Result<bool> {
        if self.g.dnd == 0 || self.seat == 0 {
            return Err("this desktop cannot carry files".into());
        }
        let device = if self.g.data_free {
            let d = self.w.object(Kind::Quiet);
            self.w.send(self.g.dnd, 1, [U(d), U(self.seat)]);
            d
        } else {
            self.device
        };
        self.carry = (format!("file://{}\r\n", linux::escape(&f.display().to_string())), false, None);
        let source = self.w.object(Kind::Carry);
        self.w.send(self.g.dnd, 0, [U(source)]);
        self.w.send_with(source, 0, [S("text/uri-list")]);
        // Copying is all it may do.
        self.w.send(source, 2, [U(1)]);
        let k = self.wins.get(&from).map_or(1.0, |w| self.outs[w.out.min(self.outs.len() - 1)].k);
        let fit = (96.0 * k as f32 / small.w.max(small.h) as f32).min(1.0);
        let img = small.resized(((small.w as f32 * fit) as i32).max(1), ((small.h as f32 * fit) as i32).max(1));
        let (icon, view) = self.surface();
        let buf = self.buffer(img.w, img.h)?;
        buf.mem.px()[..img.px.len()].copy_from_slice(&img.px);
        self.w.send(device, 0, [U(source), U(from), U(icon), U(self.pressed)]);
        if view != 0 {
            let s = |v: i32| I(((v as f64 / k).round() as i32).max(1));
            self.w.send(view, 2, [s(img.w), s(img.h)]);
        }
        self.w.send(icon, 1, [U(buf.id), I(0), I(0)]);
        self.w.send(icon, 9, [I(0), I(0), I(img.w), I(img.h)]);
        self.w.send(icon, 6, []);
        while self.carry.2.is_none() && !self.carry.1 {
            self.pump(true)?;
        }
        // Let go: now the other program reads, and says when it is done.
        let end = Instant::now() + Duration::from_secs(4);
        while self.carry.2.is_none() && Instant::now() < end {
            self.pump(false)?;
            std::thread::sleep(Duration::from_millis(4));
        }
        self.w.end(source, 1);
        if view != 0 {
            self.w.end(view, 0);
        }
        self.w.end(icon, 0);
        self.w.end(buf.id, 0);
        if self.g.data_free {
            self.w.end(device, 2);
        }
        self.held = 0;
        Ok(self.carry.2.unwrap_or(true))
    }

    // ---- clipboard ------------------------------------------------------------------------------------

    fn own(&mut self, clip: Clip) -> Result<()> {
        if self.device == 0 {
            return Err("this desktop has no clipboard".into());
        }
        let id = self.w.object(Kind::Source);
        self.w.send(self.g.data, 0, [U(id)]);
        let kinds: &[&str] = match &clip {
            Clip::Png(_) => &["image/png"],
            Clip::File(_) => &["text/uri-list", "x-special/gnome-copied-files"],
            Clip::Text(_) => &["text/plain;charset=utf-8", "text/plain", "UTF8_STRING", "STRING", "TEXT"],
        };
        for k in kinds {
            self.w.send_with(id, 0, [S(k)]);
        }
        if self.g.data_free {
            self.w.send(self.device, 0, [U(id)]);
        } else {
            self.w.send(self.device, 1, [U(id), U(self.serial)]);
        }
        self.clip = Some((id, Arc::new(clip)));
        self.w.flush()
    }

    fn fetch(&mut self, wanted: &[&str]) -> Option<Vec<u8>> {
        self.sync().ok()?;
        let (id, kinds) = self.offer.as_ref()?;
        let kind = wanted.iter().find(|w| kinds.iter().any(|k| k == **w))?;
        let mut p = [0; 2];
        let (mut from, to) = unsafe {
            if libc::pipe2(p.as_mut_ptr(), libc::O_CLOEXEC) != 0 {
                return None;
            }
            (std::fs::File::from_raw_fd(p[0]), OwnedFd::from_raw_fd(p[1]))
        };
        let op = if self.g.data_free { 0 } else { 1 };
        self.w.send_with(*id, op, [S(kind), Fd(to)]);
        self.w.flush().ok()?;
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let mut d = Vec::new();
            let _ = from.read_to_end(&mut d);
            let _ = tx.send(d);
        });
        rx.recv_timeout(Duration::from_secs(3)).ok().filter(|d| !d.is_empty())
    }

    fn now(&self) -> u32 {
        let mut t = libc::timespec { tv_sec: 0, tv_nsec: 0 };
        unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut t) };
        (t.tv_sec as u64 * 1000 + t.tv_nsec as u64 / 1_000_000) as u32
    }
}

thread_local! {
    /// Which output each xdg-output speaks for.
    static XDG: std::cell::RefCell<HashMap<u32, u32>> = std::cell::RefCell::default();
}

/// How to read one pixel of a format into ours.
fn reader(format: u32) -> Option<fn(u32) -> u32> {
    let swap = |p: u32| 0xFF00_0000 | (p & 0xFF) << 16 | p & 0xFF00 | p >> 16 & 0xFF;
    let ten = |p: u32| 0xFF00_0000 | (p >> 22 & 0xFF) << 16 | (p >> 12 & 0xFF) << 8 | p >> 2 & 0xFF;
    let ten_swap = |p: u32| 0xFF00_0000 | (p >> 2 & 0xFF) << 16 | (p >> 12 & 0xFF) << 8 | p >> 22 & 0xFF;
    Some(match format {
        0 | 1 => |p| p | 0xFF00_0000,
        0x34324241 | 0x34324258 => swap,
        0x30335241 | 0x30335258 => ten,
        0x30334241 | 0x30334258 => ten_swap,
        _ => return None,
    })
}

/// A turned monitor hands over its picture the way the panel scans it.
fn upright(img: Image, turn: i32) -> Image {
    let img = if turn >= 4 { img.flip_h() } else { img };
    match turn % 4 {
        1 => img.rotate_cw(),
        2 => img.rotate_cw().rotate_cw(),
        3 => img.rotate_cw().rotate_cw().rotate_cw(),
        _ => img,
    }
}

impl Backend for Wl {
    fn capture(&mut self, skip: Skip) -> Result<Capture> {
        self.sync()?;
        let own: Vec<(WinId, f32)> = if skip.own { self.wins.iter().map(|w| (*w.0, w.1.opacity)).collect() } else { Vec::new() };
        if !own.is_empty() {
            own.iter().for_each(|w| self.opacity(w.0, 0.0));
            // Until the desktop has shown it that way.
            let end = Instant::now() + Duration::from_millis(60);
            while Instant::now() < end {
                self.pump(false)?;
                std::thread::sleep(Duration::from_millis(4));
            }
        }
        let c = self.look();
        own.iter().for_each(|w| self.opacity(w.0, w.1));
        c
    }

    fn grab(&mut self, r: Rect) -> Result<Image> {
        let n = self.out_at(r.center());
        let p = self.outs[n].px;
        let img = if self.g.screencopy != 0 || self.g.copier != 0 { self.shoot(n, false)? } else { self.ask_portal()?.swap_remove(n) };
        Ok(img.crop(r.offset(-p.x, -p.y)))
    }

    fn screen_at(&mut self, p: Point) -> (Rect, f32) {
        let o = &self.outs[self.out_at(p)];
        (o.px, o.k as f32)
    }

    fn pointer(&mut self) -> Point {
        self.at
    }

    fn open(&mut self, role: Role, r: Rect) -> Result<WinId> {
        if let Some(b) = self.better_beside(role) {
            return b.open(role, r);
        }
        if self.g.layers.0 == 0 && matches!(role, Role::Mark | Role::Ghost) {
            return Err("this desktop has no place for it".into());
        }
        let out = self.out_at(r.center());
        if role == Role::Overlay {
            self.sink_pins(true);
        }
        let (id, viewport) = self.surface();
        let parent = self.wins.iter().find(|w| w.1.role == Role::Pin && w.1.r.contains(pt(r.x, r.y))).map_or(0, |w| *w.0);
        let (shell, top) = self.attach(role, r, out, id)?;
        if matches!(role, Role::Mark | Role::Ghost) {
            self.no_input(id);
        }
        let w = Win {
            role,
            r,
            out,
            shell,
            top,
            viewport,
            px: Vec::new(),
            bufs: Vec::new(),
            fresh: Vec::new(),
            frame: 0,
            opacity: 1.0,
            configured: false,
            given: (0, 0),
            cursor: Cursor::Arrow,
            parent,
        };
        self.wins.insert(id, w);
        // The first commit without a picture asks for the size.
        self.w.send(id, 6, []);
        while !self.wins.get(&id).is_some_and(|w| w.configured) {
            self.pump(true)?;
        }
        Ok(id)
    }

    fn close(&mut self, id: WinId) {
        if let Some(b) = self.beside_has(id) {
            return b.close(id);
        }
        if self.typing.is_some_and(|t| t.0 == id) {
            self.text_input(id, None);
        }
        self.dying.push(id);
    }

    fn place(&mut self, id: WinId, r: Rect) {
        if let Some(b) = self.beside_has(id) {
            return b.place(id, r);
        }
        // While a button is held some desktops say where the pointer is from where the window
        // was, others from where it is: from now on only how far it goes counts.
        if self.held > 0 && self.over == id && self.g.relative != 0 && self.pull.is_none() {
            self.pull = Some((self.at.x as f64, self.at.y as f64));
        }
        let out = self.out_at(r.center());
        let Some(w) = self.wins.get_mut(&id) else { return };
        let resized = (w.r.w, w.r.h) != (r.w, r.h);
        w.r = r;
        if resized {
            w.px.clear();
            for b in std::mem::take(&mut w.bufs) {
                self.w.end(b.id, 0);
            }
        }
        let (shell, moved, role) = (w.shell, std::mem::replace(&mut w.out, out) != out, w.role);
        if self.g.layers.0 == 0 {
            return;
        }
        if moved {
            // A surface belongs to one output: make a new role for it on the other.
            self.w.end(shell, 7);
            self.w.send(id, 1, [U(0), I(0), I(0)]);
            self.w.send(id, 6, []);
            let Ok((shell, _)) = self.attach(role, r, out, id) else { return };
            let w = self.wins.get_mut(&id).unwrap();
            (w.shell, w.configured, w.frame) = (shell, false, 0);
            let all = rect(0, 0, r.w, r.h);
            w.fresh = vec![all];
            for b in &mut w.bufs {
                (b.busy, b.stale) = (false, vec![all]);
            }
            self.w.send(id, 6, []);
            while !self.wins.get(&id).is_some_and(|w| w.configured) {
                if self.pump(true).is_err() {
                    return;
                }
            }
            return self.show(id);
        }
        let o = self.outs[out].clone();
        self.size_layer(shell, &o, r);
        if !resized {
            self.w.send(id, 6, []);
        }
    }

    fn paint(&mut self, id: WinId, areas: &[Rect], f: Paint) {
        if let Some(b) = self.beside_has(id) {
            return b.paint(id, areas, f);
        }
        let Some(w) = self.wins.get_mut(&id) else { return };
        let rad = 10.0 * self.outs[w.out.min(self.outs.len() - 1)].k as f32;
        let (bw, bh) = (w.r.w.max(1), w.r.h.max(1));
        w.px.resize((bw * bh) as usize, 0);
        for a in areas {
            let a = a.intersect(&w.r);
            if a.is_empty() {
                continue;
            }
            let mut c = Canvas::new(&mut w.px, bw as usize, w.r);
            c.clip = a;
            f(&mut c);
            let a = a.offset(-w.r.x, -w.r.y);
            if matches!(w.role, Role::Menu | Role::Panel | Role::Window | Role::Corner) {
                linux::round_corners(&mut w.px, bw, bh, rad, a);
            }
            w.fresh.push(a);
            for b in &mut w.bufs {
                b.stale.push(a);
            }
        }
        self.show(id);
    }

    fn cursor(&mut self, id: WinId, c: Cursor) {
        if let Some(b) = self.beside_has(id) {
            return b.cursor(id, c);
        }
        let new = self.wins.get_mut(&id).is_some_and(|w| std::mem::replace(&mut w.cursor, c) != c);
        if new && id == self.over {
            self.shape(c);
        }
    }

    fn text_input(&mut self, id: WinId, caret: Option<Rect>) {
        let new = caret.map(|c| (id, c));
        if self.typing != new {
            self.typing = new;
            self.tell_input_method();
        }
    }

    fn focus(&mut self, id: WinId, on: bool) {
        if let Some(b) = self.beside_has(id) {
            return b.focus(id, on);
        }
        if let Some(shell) = self.wins.get(&id).map(|w| w.shell).filter(|_| self.g.layers.0 != 0) {
            self.w.send(shell, 4, [U(on as u32)]);
            self.w.send(id, 6, []);
        }
    }

    fn opacity(&mut self, id: WinId, a: f32) {
        if let Some(b) = self.beside_has(id) {
            return b.opacity(id, a);
        }
        if let Some(w) = self.wins.get_mut(&id) {
            w.opacity = a;
            let all = rect(0, 0, w.r.w, w.r.h);
            w.fresh = vec![all];
            w.bufs.iter_mut().for_each(|b| b.stale = vec![all]);
            self.show(id);
        }
    }

    fn click_through(&mut self, id: WinId, on: bool) {
        if let Some(b) = self.beside_has(id) {
            return b.click_through(id, on);
        }
        if on {
            self.no_input(id);
        } else {
            self.w.send(id, 5, [U(0)]);
        }
        self.w.send(id, 6, []);
    }

    fn drag(&mut self, id: WinId) -> bool {
        // Without layers only the desktop itself can move a window.
        let Some(w) = self.wins.get(&id).filter(|w| w.top != 0) else { return false };
        self.w.send(w.top, 5, [U(self.seat), U(self.serial)]);
        true
    }

    fn warp(&mut self, p: Point) {
        let o = self.outs[self.out_at(p)].clone();
        let (x, y) = ((p.x - o.px.x) as f64 / o.k, (p.y - o.px.y) as f64 / o.k);
        if self.vpointer != 0 {
            let (x0, y0) = (self.outs.iter().map(|o| o.at.x).min().unwrap(), self.outs.iter().map(|o| o.at.y).min().unwrap());
            let w = self.outs.iter().map(|o| o.at.x + o.size.0).max().unwrap() - x0;
            let h = self.outs.iter().map(|o| o.at.y + o.size.1).max().unwrap() - y0;
            // In 64ths, to land on the right pixel with a fractional scale.
            let fine = |v: f64| ((v + 0.25) * 64.0) as u32;
            let (x, y) = (fine(x + (o.at.x - x0) as f64), fine(y + (o.at.y - y0) as f64));
            self.w.send(self.vpointer, 1, [U(self.now()), U(x), U(y), I(w * 64), I(h * 64)]);
            self.w.send(self.vpointer, 4, []);
        } else if self.g.warper != 0
            && let Some(w) = self.wins.get(&self.over)
        {
            let (x, y) = ((p.x - w.r.x) as f64 / o.k, (p.y - w.r.y) as f64 / o.k);
            self.w.send(self.g.warper, 1, [U(self.over), U(self.pointer), F(x), F(y), U(self.enter)]);
        }
    }

    fn copy_image(&mut self, img: &Image) -> Result<()> {
        self.own(Clip::Png(encode_png(img, Effort::Instant)?))
    }

    fn copy_text(&mut self, s: &str) -> Result<()> {
        self.own(Clip::Text(s.into()))
    }

    fn copy_file(&mut self, f: &Path) -> Result<()> {
        self.own(linux::file_clip(f))
    }

    fn paste_text(&mut self) -> Option<String> {
        match self.clip.as_ref().map(|c| &*c.1) {
            Some(Clip::Text(t)) => Some(t.clone()),
            Some(_) => None,
            None => self.fetch(&["text/plain;charset=utf-8", "UTF8_STRING", "text/plain"]).map(|d| String::from_utf8_lossy(&d).into_owned()),
        }
    }

    fn paste_image(&mut self) -> Option<Image> {
        match self.clip.as_ref().map(|c| &*c.1) {
            Some(Clip::Png(d)) => decode_png(d).ok(),
            Some(_) => None,
            None => self.fetch(&["image/png"]).and_then(|d| decode_png(&d).ok()),
        }
    }

    fn scroll(&mut self, at: Point, steps: i32, sideways: bool) -> bool {
        if self.vpointer == 0 {
            return false;
        }
        self.warp(at);
        let (v, t) = (self.vpointer, self.now());
        self.w.send(v, 5, [U(0)]);
        self.w.send(v, 7, [U(t), U(sideways as u32), F(15.0 * steps as f64), I(steps)]);
        self.w.send(v, 4, []);
        self.w.flush().is_ok()
    }

    fn can_scroll(&mut self) -> bool {
        self.vpointer != 0
    }

    fn ask_path(&mut self, p: &Path) -> Option<PathBuf> {
        let _ = self.turn_end();
        linux::ask_path(p, false)
    }

    fn ask_folder(&mut self, p: &Path) -> Option<PathBuf> {
        let _ = self.turn_end();
        linux::ask_path(p, true)
    }

    fn ask_picture(&mut self) -> Option<PathBuf> {
        let _ = self.turn_end();
        linux::ask_picture()
    }

    fn open_link(&mut self, url: &str) {
        linux::open_link(url);
    }

    fn open_file(&mut self, f: &Path) {
        linux::open_link(&f.display().to_string());
    }

    fn drag_out(&mut self, id: WinId, f: &Path, small: &Image) -> bool {
        if let Some(b) = self.beside_has(id) {
            return b.drag_out(id, f, small);
        }
        self.carry(id, f, small).unwrap_or(false)
    }

    fn share(&mut self, _: WinId, f: &Path) {
        linux::share(f);
    }

    fn wallpaper(&mut self) -> Option<PathBuf> {
        linux::wallpaper()
    }

    fn file_menu(&mut self, on: bool) -> Result<()> {
        linux::file_menu(on)
    }

    fn hotkeys(&mut self, keys: &[(u32, Hotkey)]) -> Vec<u32> {
        // The keys that end a long screenshot come and go; those need no desktop.
        let keys: Vec<(u32, Hotkey)> = keys.iter().filter(|k| k.0 < JOBS.len() as u32).copied().collect();
        if self.shortcuts.as_ref().is_some_and(|s| s.same(&keys)) {
            return Vec::new();
        }
        self.shortcuts = if keys.is_empty() { None } else { Shortcuts::bind(&keys).ok() };
        if self.shortcuts.is_some() { Vec::new() } else { keys.iter().map(|k| k.0).collect() }
    }

    fn desktop_has_keys(&self) -> bool {
        self.shortcuts.is_none()
    }

    fn can_watch(&mut self) -> bool {
        self.g.layers.0 != 0 && (self.g.screencopy != 0 || self.g.copier != 0)
    }

    fn notify(&mut self, words: &str) -> bool {
        self.g.layers.0 == 0 && super::dbus::notify(words).is_ok()
    }

    fn tray(&mut self, on: bool) {
        self.tray = on.then(super::tray::Tray::new).flatten();
    }

    fn filming(&mut self, clock: Option<&str>, keeps: bool) {
        if let Some(t) = &mut self.tray {
            t.filming(clock, keeps);
        }
    }

    fn autostart(&mut self, on: bool) -> Result<()> {
        linux::autostart(on)
    }

    fn after(&mut self, ms: u32, token: u32) {
        self.hub.after(ms, token);
    }

    fn waker(&self) -> Box<dyn Fn() + Send> {
        self.hub.waker()
    }

    fn reader(&mut self) -> bool {
        self.hub.reader().is_some()
    }

    fn describe(&mut self, all: Vec<super::Spoken>) {
        if let Some(r) = self.hub.reader() {
            r.describe(all);
        }
    }

    fn announce(&mut self, words: &str) {
        if let Some(r) = self.hub.reader() {
            r.announce(words);
        }
    }

    fn rest(&mut self) {
        self.hub.rest();
        self.beside.take_if(|b| b.is_empty());
        linux::rest();
    }

    fn quit(&mut self) {
        self.hub.quit = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_and_turns() {
        assert_eq!(reader(0x34324258).unwrap()(0x00112233), 0xFF332211);
        assert_eq!(reader(0x30335258).unwrap()(0x3FF << 20), 0xFFFF0000);
        let img = Image { w: 2, h: 1, px: vec![1, 2] };
        assert_eq!(upright(img.clone(), 1).px, img.rotate_cw().px);
        assert_eq!(upright(upright(img.clone(), 1), 3).px, img.px);
    }
}
