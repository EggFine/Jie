//! The program itself: turns shortcuts, clicks and commands into screenshots,
//! pins and files. Knows nothing about any particular desktop.

use crate::platform::{Backend, Event, Result, Role, WinId, lacks_chinese, read_text};
use crate::store;
use jie_core::canvas::Canvas;
use jie_core::codec::{Effort, encode_jpeg, encode_png, read_qr};
use jie_core::config::{Choice, Config, JOBS, Job};
use jie_core::editor::{Editor, Reading, hex, is_link};
use jie_core::geom::{Point, Rect, pt, rect};
use jie_core::image::Image;
use jie_core::input::{Action, Button, Cursor, Input, Key, Mods};
use jie_core::panels::{Menu, ScrollCmd, ScrollPanel, Set, Settings, Toast};
use jie_core::stitch::{Step, Stitcher};
use jie_core::text::Fonts;
use jie_core::ui::{self, ACCENT, Icon, tr};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::mpsc::{Receiver, Sender, channel};

/// Set JIE_TRACE=1 to see where the time goes.
pub fn trace(what: &str, since: std::time::Instant) {
    use std::sync::OnceLock;
    static ON: OnceLock<bool> = OnceLock::new();
    if *ON.get_or_init(|| std::env::var_os("JIE_TRACE").is_some()) {
        eprintln!("{what}: {:.2} ms", since.elapsed().as_secs_f64() * 1000.0);
    }
}

/// Far enough to be off every screen.
const ASIDE: i32 = -20000;

const T_TOAST: u32 = 1;
const T_SCROLL: u32 = 2;
const T_DELAY: u32 = 3;
const T_START_SCROLL: u32 = 4;
const T_QUIT: u32 = 5;

const HK_SCROLL_DONE: u32 = 100;
const HK_SCROLL_CANCEL: u32 = 101;

/// The overlay, one window per monitor, or a single board window.
struct Session {
    editor: Editor,
    wins: Vec<(WinId, Rect)>,
}

struct Pin {
    win: WinId,
    img: Image,
    r: Rect,
    zoom: f32,
    opacity: f32,
    through: bool,
    hover: bool,
    grab: Option<(Point, Rect)>,
    /// Scaled copy of the picture, as shown.
    shown: Image,
}

struct Scrolling {
    area: Rect,
    marks: Vec<WinId>,
    panel: WinId,
    panel_at: Rect,
    view: ScrollPanel,
    stitch: Option<Stitcher>,
    still: u32,
    idle_steps: u32,
    step: i32,
    /// Quiet frames to see before turning the wheel again: many while the page has yet to
    /// answer the last turn, few once it has moved and come to rest.
    patience: u32,
    /// Frames in a row that fit nowhere.
    misses: u32,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Do {
    Shot,
    LateShot,
    ScrollShot,
    PinClipboard,
    Settings,
    Quit,
    SolidPins,
    ClosePins,
    PinCopy,
    PinSave,
    PinEdit,
    PinRead,
    PinTurn,
    PinFlip,
    PinThrough,
    PinSize,
    PinClose,
}

struct Popup {
    win: WinId,
    r: Rect,
    menu: Menu<Do>,
    pin: Option<WinId>,
}

enum Found {
    Text(u64, Vec<(Rect, String)>, usize, Option<String>),
}

/// What a command line asks for.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Ask {
    /// Started without a command while another Jie runs.
    pub open: bool,
    pub job: Option<Job>,
    pub color: bool,
    pub settings: bool,
    pub quit: bool,
    pub files: Vec<PathBuf>,
    pub edit: bool,
    pub out: Option<PathBuf>,
    pub delay: u32,
    pub solid: bool,
    pub unpin: bool,
}

pub struct App {
    pub config: Config,
    fonts: Rc<Fonts>,
    session: Option<Session>,
    pins: Vec<Pin>,
    scrolling: Option<Scrolling>,
    popup: Option<Popup>,
    #[allow(clippy::type_complexity)]
    settings: Option<(WinId, Rect, Settings, Option<(Point, Rect)>)>,
    toast: Option<WinId>,
    /// Stay in the background between screenshots.
    resident: bool,
    /// Something has been open since the last rest.
    warm: bool,
    quick: Option<Action>,
    out: Option<PathBuf>,
    pending: Option<Ask>,
    ticket: u64,
    found: (Sender<Found>, Receiver<Found>),
    copied: bool,
    quitting: bool,
}

impl App {
    pub fn new(config: Config, fonts: Fonts, resident: bool) -> App {
        App {
            config,
            fonts: Rc::new(fonts),
            session: None,
            pins: Vec::new(),
            scrolling: None,
            popup: None,
            settings: None,
            toast: None,
            resident,
            warm: true,
            quick: None,
            out: None,
            pending: None,
            ticket: 0,
            found: channel(),
            copied: false,
            quitting: false,
        }
    }

    pub fn start(&mut self, b: &mut dyn Backend) {
        self.apply_look();
        if self.resident {
            self.stay(b);
        }
    }

    fn stay(&mut self, b: &mut dyn Backend) {
        self.resident = true;
        b.tray(true);
        self.bind_keys(b);
    }

    fn apply_look(&self) {
        ui::set_english(match self.config.language {
            Choice::Auto => !store::system_is_chinese(),
            c => c == Choice::B,
        });
        ui::set_dark(match self.config.theme {
            Choice::Auto => store::system_is_dark(),
            c => c == Choice::B,
        });
    }

    fn bind_keys(&mut self, b: &mut dyn Backend) -> Vec<u32> {
        // One that is run for a single task leaves the shortcuts alone, save for the two that
        // end a long screenshot.
        let own = self.config.keys.iter().filter(|_| self.resident);
        let mut keys: Vec<_> = own.enumerate().filter_map(|(i, k)| k.map(|k| (i as u32, k))).collect();
        if self.scrolling.is_some() {
            for (id, s) in [(HK_SCROLL_DONE, Key::Enter), (HK_SCROLL_CANCEL, Key::Esc)] {
                keys.push((id, jie_core::config::Hotkey { mods: Mods::default(), meta: false, key: s }));
            }
        }
        b.hotkeys(&keys)
    }

    /// Call when no more events are waiting: draws everything that changed once.
    pub fn flush(&mut self, b: &mut dyn Backend) {
        self.repaint(b);
        self.maybe_leave(b);
    }

    /// Freehand drawing needs every pointer position, all else only the last.
    pub fn wants_every_move(&self) -> bool {
        self.session.as_ref().is_some_and(|s| s.editor.is_drawing())
    }

    // ---- events ------------------------------------------------------------------------

    pub fn on(&mut self, b: &mut dyn Backend, e: Event) {
        #[cfg(debug_assertions)]
        if std::env::var_os("JIE_EVENTS").is_some() {
            eprintln!("{e:?}");
        }
        match e {
            Event::Input(w, i) => self.on_input(b, w, i),
            Event::MetaKey(w, k, m) => {
                if let Some((id, _, s, _)) = &mut self.settings
                    && *id == w
                    && s.record(k, m, true)
                {
                    self.settings_changed(b);
                }
            }
            Event::Leave(w) => self.on_leave(b, w),
            Event::Timer(t) => self.on_timer(b, t),
            Event::Hotkey(HK_SCROLL_DONE) => self.end_scroll(b, true),
            Event::Hotkey(HK_SCROLL_CANCEL) => self.end_scroll(b, false),
            Event::Hotkey(i) => {
                if let Some(j) = JOBS.get(i as usize) {
                    self.ask(b, Ask { job: Some(*j), ..Ask::default() });
                }
            }
            Event::Tray(menu, at) => {
                if menu {
                    self.tray_menu(b, at);
                } else {
                    self.ask(b, Ask { job: Some(Job::Shot), ..Ask::default() });
                }
            }
            Event::Command(args) => match crate::cli::parse(&args) {
                Ok(a) => self.ask(b, a),
                Err(e) => self.tell(b, Icon::Close, &e),
            },
            Event::Wake => self.collect(b),
        }
    }

    /// A one-off run ends when nothing of it is left on screen.
    fn maybe_leave(&mut self, b: &mut dyn Backend) {
        let busy = self.session.is_some()
            || !self.pins.is_empty()
            || self.scrolling.is_some()
            || self.popup.is_some()
            || self.settings.is_some()
            || self.toast.is_some()
            || self.pending.is_some();
        self.warm |= busy;
        if self.warm && !busy {
            // Back to waiting: hold on to nothing that the last screenshot needed.
            self.warm = false;
            self.fonts.forget();
            b.rest();
        }
        if !self.resident && !busy && !self.quitting {
            self.quitting = true;
            b.quit();
        }
    }

    pub fn ask(&mut self, b: &mut dyn Backend, a: Ask) {
        if a.delay > 0 {
            let secs = a.delay;
            self.pending = Some(Ask { delay: 0, ..a });
            b.after(secs * 1000, T_DELAY);
            if secs >= 3 {
                // Time to open a menu that closes when a key is pressed.
                self.tell(b, Icon::Clock, &format!("{secs}{}", tr(" 秒后截图", " seconds to go")));
            }
            return;
        }
        if a.quit {
            self.quitting = true;
            return b.quit();
        }
        if a.open {
            // Someone who starts a program that is there already wants to use it.
            let job = Some(Job::Shot);
            return if self.resident { self.ask(b, Ask { job, ..Ask::default() }) } else { self.stay(b) };
        }
        if a.settings {
            return self.open_settings(b);
        }
        if a.solid {
            return self.solid_pins(b);
        }
        if a.unpin {
            return self.close_pins(b);
        }
        self.out = a.out.clone();
        if !a.files.is_empty() {
            for f in &a.files {
                match std::fs::read(f).map_err(Into::into).and_then(|d| jie_core::codec::decode_png(&d)) {
                    Ok(img) if a.edit => self.open_board(b, img),
                    Ok(img) => self.pin(b, img, None),
                    Err(e) => self.tell(b, Icon::Close, &format!("{}: {e}", f.display())),
                }
            }
            return;
        }
        match a.job {
            Some(Job::PinClipboard) => self.pin_clipboard(b),
            Some(Job::Screen) => self.whole_screen(b),
            Some(j) => {
                self.quick = match j {
                    Job::Scroll => Some(Action::Scroll),
                    Job::Ocr => Some(Action::Ocr),
                    _ => None,
                };
                if let Some(s) = &mut self.session {
                    // Already choosing: the key says what it is for.
                    let Some(q) = self.quick.take() else { return };
                    if s.editor.is_choosing() {
                        s.editor.quick = Some(q);
                    } else {
                        self.carry_out(b, q);
                    }
                    return;
                }
                self.open_overlay(b);
            }
            None => {}
        }
    }

    // ---- taking a screenshot ---------------------------------------------------------------

    fn open_overlay(&mut self, b: &mut dyn Backend) {
        if self.session.is_some() || self.scrolling.is_some() {
            return;
        }
        self.close_popup(b);
        self.close_toast(b);
        self.apply_look();
        let t = std::time::Instant::now();
        let cap = match b.capture() {
            Ok(c) => c,
            Err(e) => return self.tell(b, Icon::Close, &format!("{} {e}", tr("截不了屏：", "Cannot capture:"))),
        };
        trace("capture", t);
        for s in &cap.shots {
            s.find_edges();
        }
        let areas: Vec<Rect> = cap.shots.iter().map(|s| s.rect).collect();
        let mut editor = Editor::new(cap.shots, cap.wins, cap.pointer, self.fonts.clone(), self.config.prefs.clone());
        editor.quick = self.quick.take();
        editor.last_area = self.config.last_area;
        if !self.config.seen_help {
            editor.say(tr(
                "拖动框选，单击选中高亮的区块，按 F1 看全部用法",
                "Drag to choose, click to take the highlighted block, F1 shows everything",
            ));
        }
        self.session = Some(Session { editor, wins: Vec::new() });
        self.show_session(b, areas);
        trace("overlay visible", t);
    }

    fn show_session(&mut self, b: &mut dyn Backend, areas: Vec<Rect>) {
        let Some(s) = &mut self.session else { return };
        for r in areas {
            match b.open(Role::Overlay, r) {
                Ok(w) => {
                    b.cursor(w, s.editor.cursor());
                    s.wins.push((w, r));
                }
                Err(e) => eprintln!("jie: {e}"),
            }
        }
        if s.wins.is_empty() {
            self.session = None;
            return;
        }
        s.editor.repaint_all();
        self.repaint(b);
    }

    pub fn open_board(&mut self, b: &mut dyn Backend, img: Image) {
        self.close_session(b);
        let p = b.pointer();
        let (screen, scale) = b.screen_at(p);
        let editor = Editor::board(img, screen, scale, self.fonts.clone(), self.config.prefs.clone());
        self.session = Some(Session { editor, wins: Vec::new() });
        self.show_session(b, vec![screen]);
    }

    fn repaint(&mut self, b: &mut dyn Backend) {
        let Some(s) = &mut self.session else { return };
        let dmg = s.editor.take_damage();
        if dmg.is_empty() {
            return;
        }
        let t = std::time::Instant::now();
        let e = &s.editor;
        for (w, r) in &s.wins {
            let d = e.origin().map_or(pt(0, 0), |o| o - pt(r.x, r.y));
            let here: Vec<Rect> = dmg.iter().map(|x| x.offset(-d.x, -d.y).intersect(r)).filter(|x| !x.is_empty()).collect();
            if !here.is_empty() {
                b.paint(*w, &here, &mut |c| {
                    c.bounds = c.bounds.offset(d.x, d.y);
                    c.clip = c.clip.offset(d.x, d.y);
                    e.paint(c);
                });
            }
        }
        trace("repaint", t);
    }

    fn close_session(&mut self, b: &mut dyn Backend) {
        if let Some(s) = self.session.take() {
            for (w, _) in s.wins {
                b.close(w);
            }
            self.config.prefs = s.editor.prefs.clone();
            if s.editor.origin().is_none() && !s.editor.is_choosing() {
                self.config.last_area = Some(s.editor.selection());
            }
            self.config.seen_help = true;
            store::save(&self.config);
        }
    }

    fn on_input(&mut self, b: &mut dyn Backend, w: WinId, i: Input) {
        if self.popup.as_ref().is_some_and(|p| p.win == w) {
            return self.popup_input(b, i);
        }
        if self.settings.as_ref().is_some_and(|s| s.0 == w) {
            return self.settings_input(b, i);
        }
        if self.scrolling.as_ref().is_some_and(|s| s.panel == w) {
            return self.scroll_input(b, i);
        }
        if let Some(n) = self.pins.iter().position(|p| p.win == w) {
            return self.pin_input(b, n, i);
        }
        let Some(s) = &mut self.session else { return };
        let Some((_, r)) = s.wins.iter().find(|x| x.0 == w).copied() else { return };
        let shift = s.editor.origin().map_or(pt(0, 0), |o| o - pt(r.x, r.y));
        let i = match i {
            Input::Move(p, m) => Input::Move(p + shift, m),
            Input::Down { at, button, clicks, mods } => Input::Down { at: at + shift, button, clicks, mods },
            Input::Up { at, button, mods } => Input::Up { at: at + shift, button, mods },
            Input::Wheel { at, steps, mods } => Input::Wheel { at: at + shift, steps, mods },
            i => i,
        };
        let t = std::time::Instant::now();
        let a = s.editor.input(i);
        trace("input", t);
        let cur = s.editor.cursor();
        let caret = s.editor.caret().map(|c| {
            let o = s.editor.origin().map_or(pt(0, 0), |o| pt(r.x, r.y) - o);
            c.offset(o.x, o.y)
        });
        for (w, _) in &s.wins {
            b.cursor(*w, cur);
        }
        b.text_input(w, caret);
        if let Some(a) = a {
            self.carry_out(b, a);
        }
    }

    fn carry_out(&mut self, b: &mut dyn Backend, a: Action) {
        let Some(s) = &mut self.session else { return };
        match a {
            Action::Close => self.close_session(b),
            Action::Copy => {
                let img = s.editor.render();
                self.close_session(b);
                self.deliver(b, img);
            }
            Action::Save => {
                let img = s.editor.render();
                self.close_session(b);
                self.save(b, &img, None);
            }
            Action::SaveAs => {
                let img = s.editor.render();
                // The dialog would open underneath. Cancel there comes back to the drawing.
                let at: Vec<Rect> = s.wins.drain(..).map(|(w, r)| (b.close(w), r).1).collect();
                match b.ask_path(&store::new_file(&self.config)) {
                    Some(to) => {
                        self.close_session(b);
                        self.save(b, &img, Some(to));
                    }
                    None => self.show_session(b, at),
                }
            }
            Action::Pin => {
                let img = s.editor.render();
                let board = s.editor.origin().is_some();
                let at = s.editor.selection();
                self.close_session(b);
                self.pin(b, img, (!board).then_some(at));
            }
            Action::Scroll => {
                let area = s.editor.selection();
                self.close_session(b);
                self.begin_scroll(b, area);
            }
            Action::Ocr => {
                let (img, at) = (s.editor.plain(), s.editor.selection());
                s.editor.quick = None;
                s.editor.say(tr("正在识别…", "Reading…"));
                self.ticket += 1;
                self.read_later(b, img, pt(at.x, at.y), self.ticket);
                self.repaint(b);
            }
            Action::CopyText(t) => {
                let ok = b.copy_text(&t).is_ok();
                self.copied |= ok;
                let Some(s) = &mut self.session else { return };
                if s.editor.is_choosing() || t.lines().count() > 1 {
                    self.close_session(b);
                    let short: String = t.chars().take(24).collect();
                    let text =
                        if t.contains('\n') { tr("文字已复制", "Text copied").into() } else { format!("{} {short}", tr("已复制", "Copied")) };
                    self.tell(b, Icon::Check, &text);
                } else {
                    s.editor.say(tr("已复制这一行", "Line copied"));
                    self.repaint(b);
                }
            }
            Action::OpenLink(u) => {
                self.close_session(b);
                if is_link(&u) {
                    b.open_link(&u);
                }
            }
            Action::PasteText => {
                if let Some(t) = b.paste_text() {
                    s.editor.input(Input::Text(t));
                    self.repaint(b);
                }
            }
            Action::Warp(p) => b.warp(p),
        }
    }

    /// Finished picture: to the clipboard, and to a file when asked.
    fn deliver(&mut self, b: &mut dyn Backend, img: Image) {
        if self.out.is_some() {
            return self.save(b, &img, None);
        }
        match b.copy_image(&img) {
            Ok(()) => {
                self.copied = true;
                if self.config.save_copies {
                    self.save(b, &img, None);
                }
            }
            Err(e) => self.tell(b, Icon::Close, &format!("{} {e}", tr("复制失败：", "Copy failed:"))),
        }
    }

    fn save(&mut self, b: &mut dyn Backend, img: &Image, to: Option<PathBuf>) {
        let asked = self.out.take();
        // Whoever named the file, often a script, needs no message about it.
        let quiet = asked.is_some();
        let path = to.or(asked).unwrap_or_else(|| store::new_file(&self.config));
        match write_image(&path, img) {
            Ok(()) if quiet => {}
            Ok(()) => {
                let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                self.tell(b, Icon::Check, &format!("{} {name}", tr("已保存", "Saved")));
            }
            Err(e) => self.tell(b, Icon::Close, &format!("{} {e}", tr("保存失败：", "Could not save:"))),
        }
    }

    fn whole_screen(&mut self, b: &mut dyn Backend) {
        match b.capture() {
            Ok(c) => {
                // The monitor with the pointer; a file gets the whole desktop.
                let all = self.out.is_some();
                let r = c.shots.iter().map(|s| s.rect).filter(|r| all || r.contains(c.pointer)).fold(Rect::EMPTY, |a, r| a.union(&r));
                let mut img = Image::filled(r.w, r.h, 0xFF000000);
                for s in &c.shots {
                    img.blit(&s.img, s.rect.x - r.x, s.rect.y - r.y);
                }
                self.deliver(b, img);
                if self.copied && self.toast.is_none() {
                    self.tell(b, Icon::Check, tr("整个屏幕已复制", "Screen copied"));
                }
            }
            Err(e) => self.tell(b, Icon::Close, &format!("{} {e}", tr("截不了屏：", "Cannot capture:"))),
        }
    }

    // ---- reading text ------------------------------------------------------------------------

    fn read_later(&mut self, b: &mut dyn Backend, img: Image, at: Point, ticket: u64) {
        let (tx, wake) = (self.found.0.clone(), b.waker());
        std::thread::spawn(move || {
            let mut lines = read_qr(&img);
            let n = lines.len();
            let mut err = lacks_chinese().map(String::from);
            match read_text(&img) {
                // The squares of a code also read as letters.
                Ok(t) => t
                    .into_iter()
                    .filter(|t| !lines[..n].iter().any(|c| c.0.contains(t.0.center())))
                    .collect::<Vec<_>>()
                    .into_iter()
                    .for_each(|t| lines.push(t)),
                Err(e) => err = Some(e.to_string()),
            }
            for l in &mut lines {
                l.0 = l.0.offset(at.x, at.y);
            }
            let _ = tx.send(Found::Text(ticket, lines, n, err));
            wake();
        });
    }

    fn collect(&mut self, b: &mut dyn Backend) {
        while let Ok(Found::Text(ticket, lines, codes, err)) = self.found.1.try_recv() {
            if ticket != self.ticket {
                continue;
            }
            if let Some(s) = &mut self.session {
                if err.is_none() || !lines.is_empty() {
                    s.editor.show_reading(Reading { lines, codes });
                }
                if let Some(e) = err {
                    s.editor.say(e);
                }
                self.repaint(b);
            }
        }
    }

    // ---- long screenshots -----------------------------------------------------------------------

    fn begin_scroll(&mut self, b: &mut dyn Backend, area: Rect) {
        if area.w < 40 || area.h < 60 {
            return self.tell(b, Icon::Close, tr("选大一点的区域再长截图", "Choose a larger area first"));
        }
        if !b.can_watch() {
            return self.tell(b, Icon::Close, tr("这个桌面不让软件盯着屏幕，没法长截图", "This desktop does not let programs watch the screen"));
        }
        let (screen, scale) = b.screen_at(area.center());
        let w = (3.0 * scale) as i32;
        let o = area.grow(w);
        let mut marks = Vec::new();
        for r in [rect(o.x, o.y, o.w, w), rect(o.x, area.bottom(), o.w, w), rect(o.x, area.y, w, area.h), rect(area.right(), area.y, w, area.h)] {
            if let Ok(id) = b.open(Role::Mark, r) {
                b.paint(id, &[r], &mut |c| c.fill_rect(r, ACCENT));
                marks.push(id);
            }
        }
        let can_auto = b.can_scroll();
        let view = ScrollPanel { scale, preview: Image::new(1, 1), height: area.h, auto: false, lost: false, can_auto, hover: None };
        let (pw, ph) = view.size();
        let gap = (14.0 * scale) as i32;
        let x = if area.right() + gap + pw <= screen.right() {
            area.right() + gap
        } else if area.x - gap - pw >= screen.x {
            area.x - gap - pw
        } else {
            screen.right() - pw - gap
        };
        let y = area.y.clamp(screen.y + gap, (screen.bottom() - ph - gap).max(screen.y + gap));
        let panel_at = rect(x, y, pw, ph);
        let Ok(panel) = b.open(Role::Panel, panel_at) else {
            marks.into_iter().for_each(|m| b.close(m));
            return;
        };
        // A pin lying on the page would not move with it.
        for p in self.pins.iter().filter(|p| p.r.intersects(&area)) {
            b.place(p.win, p.r.offset(0, ASIDE));
        }
        self.scrolling =
            Some(Scrolling { area, marks, panel, panel_at, view, stitch: None, still: 0, idle_steps: 0, step: 0, patience: 2, misses: 0 });
        self.paint_scroll(b);
        self.bind_keys(b);
        // Give the overlay a moment to disappear from the screen.
        b.after(120, T_START_SCROLL);
    }

    fn paint_scroll(&mut self, b: &mut dyn Backend) {
        let Some(s) = &self.scrolling else { return };
        let f = self.fonts.clone();
        b.paint(s.panel, &[s.panel_at], &mut |c| s.view.paint(c, &f));
    }

    fn scroll_tick(&mut self, b: &mut dyn Backend) {
        let Some(s) = &mut self.scrolling else { return };
        // The panel may have to sit on the area on a full-screen page: leave it out.
        let mut area = s.area;
        if s.panel_at.intersects(&area) && s.panel_at.x > area.x + 80 {
            area.w = s.panel_at.x - area.x;
        }
        let Ok(frame) = b.grab(area) else { return b.after(60, T_SCROLL) };
        #[cfg(debug_assertions)]
        if let Some(d) = std::env::var_os("JIE_DUMP") {
            thread_local!(static N: std::cell::Cell<u32> = const { std::cell::Cell::new(0) });
            let n = N.replace(N.get() + 1);
            let _ = std::fs::write(PathBuf::from(d).join(format!("{n:04}.png")), encode_png(&frame, Effort::Instant).unwrap());
        }
        let mut changed = false;
        match &mut s.stitch {
            None => {
                s.stitch = Some(Stitcher::new(&frame));
                changed = true;
            }
            Some(st) => match st.push(&frame) {
                Step::Still => {
                    s.still += 1;
                    s.misses = 0;
                    changed = std::mem::take(&mut s.view.lost);
                }
                Step::Gliding => s.still = 0,
                Step::Moved(_) => {
                    (s.still, s.idle_steps, s.misses, s.patience, s.view.lost) = (0, 0, 0, 2, false);
                    changed = true;
                }
                Step::Lost => {
                    s.still = 0;
                    s.misses += 1;
                    changed |= !s.view.lost;
                    s.view.lost = true;
                }
            },
        }
        let st = s.stitch.as_ref().unwrap();
        if changed {
            let (w, h) = s.view.preview_size();
            s.view.preview = st.preview(w, h);
            s.view.height = st.height();
        }
        // Turn the wheel once the page has settled; stop when it won't move.
        if s.view.auto && s.misses > 0 && s.misses.is_multiple_of(15) {
            // Went too far: back until the page is known again, then on in smaller steps.
            if s.misses > 600 {
                return self.end_scroll(b, true);
            }
            s.step = (s.step - 1).max(1);
            let c = s.area.center();
            b.scroll(c, -1);
        }
        if s.view.auto && s.still >= s.patience {
            (s.still, s.patience) = (0, 20);
            if s.idle_steps >= 3 {
                return self.end_scroll(b, true);
            }
            s.idle_steps += 1;
            if s.step == 0 {
                s.step = (s.area.h / 320).clamp(1, 5);
            }
            let c = s.area.center();
            b.scroll(c, s.step);
        }
        if s.view.height > 60_000 {
            return self.end_scroll(b, true);
        }
        if changed {
            self.paint_scroll(b);
        }
        b.after(16, T_SCROLL);
    }

    fn scroll_input(&mut self, b: &mut dyn Backend, i: Input) {
        let Some(s) = &mut self.scrolling else { return };
        let o = pt(s.panel_at.x, s.panel_at.y);
        match i {
            Input::Move(p, _) => {
                let h = s.view.at(p - o);
                if h != s.view.hover {
                    s.view.hover = h;
                    b.cursor(s.panel, if h.is_some() { Cursor::Hand } else { Cursor::Arrow });
                    self.paint_scroll(b);
                }
            }
            Input::Down { at, button: Button::Left, .. } => match s.view.at(at - o) {
                Some(ScrollCmd::Done) => self.end_scroll(b, true),
                Some(ScrollCmd::Cancel) => self.end_scroll(b, false),
                Some(ScrollCmd::Auto) => {
                    s.view.auto ^= true;
                    (s.still, s.idle_steps, s.patience) = (2, 0, 2);
                    self.paint_scroll(b);
                }
                None => {}
            },
            _ => {}
        }
    }

    fn end_scroll(&mut self, b: &mut dyn Backend, keep: bool) {
        let Some(s) = self.scrolling.take() else { return };
        for w in s.marks {
            b.close(w);
        }
        b.close(s.panel);
        for p in self.pins.iter().filter(|p| p.r.intersects(&s.area)) {
            b.place(p.win, p.r);
        }
        self.bind_keys(b);
        if let (true, Some(st)) = (keep, s.stitch) {
            let img = st.finish();
            if self.out.is_some() {
                return self.save(b, &img, None);
            }
            self.open_board(b, img);
        }
    }

    // ---- pins ------------------------------------------------------------------------------------

    fn pin(&mut self, b: &mut dyn Backend, img: Image, at: Option<Rect>) {
        let p = b.pointer();
        let (screen, _) = b.screen_at(at.map_or(p, |r| r.center()));
        let mut zoom = 1.0f32;
        let r = match at {
            // A picture with a backdrop is larger than the area it came from.
            Some(a) => rect(a.center().x - img.w / 2, a.center().y - img.h / 2, img.w, img.h),
            None => {
                let fit = (screen.w as f32 * 0.9 / img.w as f32).min(screen.h as f32 * 0.9 / img.h as f32);
                zoom = fit.min(1.0);
                let (w, h) = ((img.w as f32 * zoom) as i32, (img.h as f32 * zoom) as i32);
                rect(p.x - w / 2, p.y - h / 2, w.max(1), h.max(1)).clamp_into(&screen)
            }
        };
        let shown = img.resized(r.w, r.h);
        match b.open(Role::Pin, r) {
            Ok(win) => {
                b.cursor(win, Cursor::Move);
                self.pins.push(Pin { win, img, r, zoom, opacity: 1.0, through: false, hover: r.contains(b.pointer()), grab: None, shown });
                self.paint_pin(b, self.pins.len() - 1);
            }
            Err(e) => self.tell(b, Icon::Close, &format!("{} {e}", tr("贴图失败：", "Could not pin:"))),
        }
    }

    fn pin_clipboard(&mut self, b: &mut dyn Backend) {
        if let Some(img) = b.paste_image() {
            return self.pin(b, img, None);
        }
        match b.paste_text() {
            Some(t) if !t.trim().is_empty() => {
                let p = b.pointer();
                let scale = b.screen_at(p).1;
                let img = text_card(&self.fonts, t.trim_end(), scale);
                self.pin(b, img, None);
            }
            _ => self.tell(b, Icon::Pin, tr("剪贴板里没有图片或文字", "The clipboard holds no picture or text")),
        }
    }

    fn paint_pin(&mut self, b: &mut dyn Backend, n: usize) {
        let p = &self.pins[n];
        let (r, hover, img) = (p.r, p.hover, &p.shown);
        b.paint(p.win, &[r], &mut |c: &mut Canvas| {
            if img.px.first().is_some_and(|p| p >> 24 == 255) {
                c.blit(img, pt(r.x, r.y));
            } else {
                c.clear(r, 0xFFFFFFFF);
                c.blend(img, pt(r.x, r.y), 255);
            }
            c.frame(r, 1, if hover { ACCENT } else { 0x66808080 });
        });
    }

    fn pin_input(&mut self, b: &mut dyn Backend, n: usize, i: Input) {
        let p = &mut self.pins[n];
        match i {
            Input::Move(at, _) => {
                if let Some((from, r)) = p.grab {
                    let to = r.offset(at.x - from.x, at.y - from.y);
                    if to != p.r {
                        p.r = to;
                        b.place(p.win, to);
                    }
                } else if !p.hover {
                    p.hover = true;
                    self.paint_pin(b, n);
                }
            }
            Input::Down { at, button: Button::Left, clicks, .. } => {
                if clicks >= 2 {
                    return self.pin_do(b, n, Do::PinClose);
                }
                if !b.drag(p.win) {
                    p.grab = Some((at, p.r));
                }
            }
            Input::Up { button: Button::Left, .. } => p.grab = None,
            Input::Down { at, button: Button::Right, .. } => self.pin_menu(b, n, at),
            Input::Down { button: Button::Middle, .. } => self.pin_do(b, n, Do::PinClose),
            Input::Wheel { at, steps, mods } => {
                if mods.ctrl {
                    p.opacity = (p.opacity + steps.signum() * 0.1).clamp(0.2, 1.0);
                    return b.opacity(p.win, p.opacity);
                }
                let min = 24.0 / p.img.w.min(p.img.h).max(1) as f32;
                let z = (p.zoom * 1.1f32.powf(steps)).clamp(min.min(1.0), 8.0);
                // Stop at real size on the way past.
                let z = if (p.zoom < 0.99 && z > 1.0) || (p.zoom > 1.01 && z < 1.0) || (z - 1.0).abs() < 0.04 { 1.0 } else { z };
                self.pin_zoom(b, n, z, at);
            }
            Input::Key(k, m) => {
                let what = match k {
                    Key::Esc | Key::Delete => Do::PinClose,
                    Key::Char('c') => Do::PinCopy,
                    Key::Char('s') => Do::PinSave,
                    Key::Char('e') | Key::Space => Do::PinEdit,
                    Key::Char('1') => Do::PinTurn,
                    Key::Char('2') => Do::PinFlip,
                    Key::Char('0') => Do::PinSize,
                    Key::Left | Key::Right | Key::Up | Key::Down => {
                        let d = if m.shift { 10 } else { 1 };
                        let (x, y) = match k {
                            Key::Left => (-d, 0),
                            Key::Right => (d, 0),
                            Key::Up => (0, -d),
                            _ => (0, d),
                        };
                        p.r = p.r.offset(x, y);
                        return b.place(p.win, p.r);
                    }
                    _ => return,
                };
                self.pin_do(b, n, what);
            }
            _ => {}
        }
    }

    fn pin_zoom(&mut self, b: &mut dyn Backend, n: usize, z: f32, at: Point) {
        let p = &mut self.pins[n];
        let (w, h) = (((p.img.w as f32 * z).round() as i32).max(1), ((p.img.h as f32 * z).round() as i32).max(1));
        // Keep the spot under the pointer where it is.
        let fx = (at.x - p.r.x) as f32 / p.r.w as f32;
        let fy = (at.y - p.r.y) as f32 / p.r.h as f32;
        p.r = rect(at.x - (fx * w as f32) as i32, at.y - (fy * h as f32) as i32, w, h);
        p.zoom = z;
        p.shown = if z >= 3.0 { p.img.resized_nearest(w, h) } else { p.img.resized(w, h) };
        b.place(p.win, p.r);
        self.paint_pin(b, n);
    }

    fn pin_do(&mut self, b: &mut dyn Backend, n: usize, what: Do) {
        let p = &mut self.pins[n];
        match what {
            Do::PinClose => {
                let p = self.pins.remove(n);
                b.close(p.win);
            }
            Do::PinCopy => {
                let img = p.img.clone();
                if b.copy_image(&img).is_ok() {
                    self.copied = true;
                    self.tell(b, Icon::Check, tr("已复制", "Copied"));
                }
            }
            Do::PinSave => {
                let img = p.img.clone();
                self.save(b, &img, None);
            }
            Do::PinEdit => {
                let p = self.pins.remove(n);
                b.close(p.win);
                self.open_board(b, p.img);
            }
            Do::PinRead => {
                let img = p.img.clone();
                self.open_board(b, img);
                self.carry_out(b, Action::Ocr);
            }
            Do::PinTurn | Do::PinFlip => {
                p.img = if what == Do::PinTurn { p.img.rotate_cw() } else { p.img.flip_h() };
                let c = p.r.center();
                let z = p.zoom;
                if what == Do::PinTurn {
                    p.r = rect(c.x - p.r.h / 2, c.y - p.r.w / 2, p.r.h, p.r.w);
                }
                self.pin_zoom(b, n, z, c);
            }
            Do::PinSize => {
                let c = p.r.center();
                self.pin_zoom(b, n, 1.0, c);
            }
            Do::PinThrough => {
                p.through = true;
                let w = p.win;
                b.click_through(w, true);
                let way = if self.resident {
                    tr("要再点它，从托盘菜单里恢复", "Use the tray menu to click it again")
                } else {
                    tr("要再点它，运行 jie solid", "Run jie solid to click it again")
                };
                self.tell(b, Icon::Pin, way);
            }
            _ => {}
        }
    }

    fn close_pins(&mut self, b: &mut dyn Backend) {
        for p in std::mem::take(&mut self.pins) {
            b.close(p.win);
        }
    }

    fn solid_pins(&mut self, b: &mut dyn Backend) {
        for p in self.pins.iter_mut().filter(|p| p.through) {
            p.through = false;
            b.click_through(p.win, false);
        }
    }

    // ---- menus ---------------------------------------------------------------------------------------

    fn pin_menu(&mut self, b: &mut dyn Backend, n: usize, at: Point) {
        let scale = b.screen_at(at).1;
        let p = &self.pins[n];
        let mut m = Menu::new(scale);
        m.add(Icon::Copy, tr("复制", "Copy"), "C", Do::PinCopy);
        m.add(Icon::Save, tr("保存", "Save"), "S", Do::PinSave);
        m.add(Icon::Pen, tr("标注", "Draw on it"), "E", Do::PinEdit);
        m.add(Icon::Ocr, tr("识别文字和二维码", "Read text and QR codes"), "", Do::PinRead);
        m.add(Icon::Turn, tr("右转 90 度", "Turn right"), "1", Do::PinTurn).split = true;
        m.add(Icon::Flip, tr("左右翻转", "Mirror"), "2", Do::PinFlip);
        let zoom = format!("{} {}%", tr("恢复原大小，现在", "Actual size, now"), (p.zoom * 100.0).round());
        m.add(Icon::Actual, &zoom, "0", Do::PinSize);
        m.add(Icon::Through, tr("鼠标穿透", "Let clicks through"), "", Do::PinThrough);
        m.add(Icon::Close, tr("关闭", "Close"), "Esc", Do::PinClose).split = true;
        let win = p.win;
        self.open_popup(b, m, at, Some(win));
    }

    fn tray_menu(&mut self, b: &mut dyn Backend, at: Point) {
        self.apply_look();
        let scale = b.screen_at(at).1;
        let key = |i: usize| self.config.keys[i].map_or(String::new(), |k| k.show());
        let mut m = Menu::new(scale);
        m.add(Icon::Camera, tr("截图", "Screenshot"), &key(0), Do::Shot);
        m.add(Icon::Clock, tr("3 秒后截图", "Screenshot in 3 seconds"), "", Do::LateShot);
        m.add(Icon::Scroll, tr("长截图", "Scrolling capture"), &key(2), Do::ScrollShot);
        m.add(Icon::Pin, tr("贴剪贴板", "Pin the clipboard"), &key(1), Do::PinClipboard);
        let mut split = true;
        if self.pins.iter().any(|p| p.through) {
            m.add(Icon::Through, tr("让贴图能点", "Make pins clickable"), "", Do::SolidPins).split = split;
            split = false;
        }
        if !self.pins.is_empty() {
            m.add(Icon::Trash, tr("关掉所有贴图", "Close all pins"), "", Do::ClosePins).split = split;
        }
        m.add(Icon::Sliders, tr("设置", "Settings"), "", Do::Settings).split = true;
        m.add(Icon::Power, tr("退出", "Quit"), "", Do::Quit);
        self.open_popup(b, m, at, None);
    }

    fn open_popup(&mut self, b: &mut dyn Backend, menu: Menu<Do>, at: Point, pin: Option<WinId>) {
        self.close_popup(b);
        let (w, h) = menu.size(&self.fonts);
        let screen = b.screen_at(at).0;
        let x = if at.x + w <= screen.right() { at.x } else { at.x - w };
        let y = if at.y + h <= screen.bottom() { at.y } else { at.y - h };
        let r = rect(x, y, w, h).clamp_into(&screen);
        if let Ok(win) = b.open(Role::Menu, r) {
            b.cursor(win, Cursor::Hand);
            self.popup = Some(Popup { win, r, menu, pin });
            self.paint_popup(b);
        }
    }

    fn paint_popup(&mut self, b: &mut dyn Backend) {
        if let Some(p) = &self.popup {
            let f = self.fonts.clone();
            b.paint(p.win, &[p.r], &mut |c| p.menu.paint(c, &f));
        }
    }

    fn close_popup(&mut self, b: &mut dyn Backend) {
        if let Some(p) = self.popup.take() {
            b.close(p.win);
        }
    }

    fn popup_input(&mut self, b: &mut dyn Backend, i: Input) {
        let Some(p) = &mut self.popup else { return };
        let n = p.menu.items.len();
        let mut pick = None;
        match i {
            Input::Move(at, _) => {
                let h = if p.r.contains(at) { p.menu.at(at - pt(p.r.x, p.r.y)) } else { None };
                if h != p.menu.hover {
                    p.menu.hover = h;
                    self.paint_popup(b);
                }
                return;
            }
            Input::Up { at, .. } if p.r.contains(at) => pick = p.menu.at(at - pt(p.r.x, p.r.y)),
            Input::Down { at, .. } if p.r.contains(at) => return,
            Input::Down { .. } => {}
            Input::Key(Key::Down | Key::Up, _) => {
                let d = if matches!(i, Input::Key(Key::Down, _)) { 1 } else { n - 1 };
                p.menu.hover = Some(p.menu.hover.map_or(if d == 1 { 0 } else { n - 1 }, |h| (h + d) % n));
                return self.paint_popup(b);
            }
            Input::Key(Key::Enter, _) => pick = p.menu.hover,
            Input::Key(Key::Esc, _) => {}
            _ => return,
        }
        let what = pick.map(|i| (p.menu.items[i].what, p.pin));
        self.close_popup(b);
        let Some((what, pin)) = what else { return };
        match what {
            Do::Shot => self.ask(b, Ask { job: Some(Job::Shot), ..Ask::default() }),
            Do::LateShot => self.ask(b, Ask { job: Some(Job::Shot), delay: 3, ..Ask::default() }),
            Do::ScrollShot => self.ask(b, Ask { job: Some(Job::Scroll), ..Ask::default() }),
            Do::PinClipboard => self.pin_clipboard(b),
            Do::Settings => self.open_settings(b),
            Do::Quit => {
                self.quitting = true;
                b.quit();
            }
            Do::SolidPins => self.solid_pins(b),
            Do::ClosePins => self.close_pins(b),
            _ => {
                if let Some(n) = self.pins.iter().position(|p| Some(p.win) == pin) {
                    self.pin_do(b, n, what);
                }
            }
        }
    }

    // ---- settings ----------------------------------------------------------------------------------------

    pub fn open_settings(&mut self, b: &mut dyn Backend) {
        // Asked for again: it may be buried under other windows, so it comes up afresh.
        self.close_settings(b);
        self.apply_look();
        let p = b.pointer();
        let (screen, scale) = b.screen_at(p);
        let failed = self.bind_keys(b);
        let mut s = Settings {
            scale,
            config: self.config.clone(),
            folder: store::folder(&self.config).display().to_string(),
            listening: None,
            hover: None,
            taken: [false; 5],
            by_desktop: b.desktop_has_keys(),
            note: String::new(),
        };
        for f in failed {
            if let Some(t) = s.taken.get_mut(f as usize) {
                *t = true;
            }
        }
        let (w, h) = s.size();
        let r = rect(screen.center().x - w / 2, screen.center().y - h / 2, w, h).clamp_into(&screen);
        if let Ok(win) = b.open(Role::Window, r) {
            self.settings = Some((win, r, s, None));
            self.paint_settings(b);
        }
    }

    fn paint_settings(&mut self, b: &mut dyn Backend) {
        if let Some((w, r, s, _)) = &self.settings {
            let f = self.fonts.clone();
            b.paint(*w, &[*r], &mut |c| s.paint(c, &f));
        }
    }

    fn settings_changed(&mut self, b: &mut dyn Backend) {
        let Some((_, _, s, _)) = &self.settings else { return };
        let old = std::mem::replace(&mut self.config, s.config.clone());
        store::save(&self.config);
        self.apply_look();
        if old.autostart != self.config.autostart
            && let Err(e) = b.autostart(self.config.autostart)
            && let Some((_, _, s, _)) = &mut self.settings
        {
            s.note = e.to_string();
        }
        let failed = self.bind_keys(b);
        if let Some((_, _, s, _)) = &mut self.settings {
            s.folder = store::folder(&self.config).display().to_string();
            s.taken = std::array::from_fn(|i| failed.contains(&(i as u32)));
        }
        self.paint_settings(b);
    }

    fn settings_input(&mut self, b: &mut dyn Backend, i: Input) {
        let f = self.fonts.clone();
        let Some((w, r, s, grab)) = &mut self.settings else { return };
        let o = pt(r.x, r.y);
        match i {
            Input::Move(p, _) => {
                if let Some((from, start)) = *grab {
                    *r = start.offset(p.x - from.x, p.y - from.y);
                    return b.place(*w, *r);
                }
                let h = s.at(p - o, &f);
                if h != s.hover {
                    s.hover = h;
                    b.cursor(*w, s.cursor());
                    self.paint_settings(b);
                }
            }
            Input::Up { .. } => *grab = None,
            Input::Down { at, button: Button::Left, .. } => {
                let hit = s.at(at - o, &f);
                s.listening = None;
                s.note.clear();
                match hit {
                    Some(Set::Close) => return self.close_settings(b),
                    Some(Set::Key(i)) => {
                        s.listening = Some(i);
                        // Pause the shortcuts, so that pressing one can be recorded.
                        b.hotkeys(&[]);
                    }
                    Some(Set::ClearKey(i)) => s.config.keys[i] = None,
                    Some(Set::Folder) => {
                        let now = store::folder(&self.config);
                        if let Some(p) = b.ask_folder(&now) {
                            s.config.folder = p.display().to_string();
                        }
                    }
                    Some(Set::Jpeg(v)) => s.config.jpeg = v,
                    Some(Set::Copies) => s.config.save_copies ^= true,
                    Some(Set::Autostart) => s.config.autostart ^= true,
                    Some(Set::Language(v)) => s.config.language = v,
                    Some(Set::Theme(v)) => s.config.theme = v,
                    None => {
                        if s.title_bar().contains(at - o) && !b.drag(*w) {
                            *grab = Some((at, *r));
                        }
                    }
                }
                if s.listening.is_some() {
                    return self.paint_settings(b);
                }
                self.settings_changed(b);
            }
            Input::Key(k, m) => {
                if s.listening.is_some() {
                    if s.record(k, m, false) || s.listening.is_none() {
                        self.settings_changed(b);
                    } else {
                        self.paint_settings(b);
                    }
                } else if k == Key::Esc || (m.ctrl && k == Key::Char('w')) {
                    self.close_settings(b);
                }
            }
            _ => {}
        }
    }

    fn close_settings(&mut self, b: &mut dyn Backend) {
        if let Some((w, ..)) = self.settings.take() {
            b.close(w);
            self.bind_keys(b);
        }
    }

    // ---- small things --------------------------------------------------------------------------------------

    pub fn tell(&mut self, b: &mut dyn Backend, icon: Icon, text: &str) {
        self.close_toast(b);
        if b.notify(text) {
            return;
        }
        let p = b.pointer();
        let (screen, scale) = b.screen_at(p);
        let t = Toast { text: text.into(), scale, icon };
        let (w, h) = t.size(&self.fonts);
        let r = rect(screen.center().x - w / 2, screen.bottom() - h - (72.0 * scale) as i32, w.min(screen.w), h);
        if let Ok(id) = b.open(Role::Panel, r) {
            let f = self.fonts.clone();
            b.click_through(id, true);
            b.paint(id, &[r], &mut |c| t.paint(c, &f));
            self.toast = Some(id);
            b.after(1800, T_TOAST);
        }
    }

    fn close_toast(&mut self, b: &mut dyn Backend) {
        if let Some(t) = self.toast.take() {
            b.close(t);
        }
    }

    fn on_leave(&mut self, b: &mut dyn Backend, w: WinId) {
        if self.popup.as_ref().is_some_and(|p| p.win == w) {
            self.close_popup(b);
        } else if self.settings.as_ref().is_some_and(|s| s.0 == w) {
            self.close_settings(b);
        } else if let Some(n) = self.pins.iter().position(|p| p.win == w)
            && self.pins[n].hover
        {
            self.pins[n].hover = false;
            self.paint_pin(b, n);
        }
    }

    fn on_timer(&mut self, b: &mut dyn Backend, t: u32) {
        match t {
            T_TOAST => self.close_toast(b),
            T_START_SCROLL | T_SCROLL => self.scroll_tick(b),
            T_DELAY => {
                if let Some(a) = self.pending.take() {
                    self.ask(b, a);
                }
            }
            T_QUIT => b.quit(),
            _ => {}
        }
    }
}

pub fn write_image(path: &std::path::Path, img: &Image) -> Result<()> {
    let ext = path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    let data = if ext == "jpg" || ext == "jpeg" { encode_jpeg(img, 92)? } else { encode_png(img, Effort::Small)? };
    if path.as_os_str() == "-" {
        use std::io::Write;
        std::io::stdout().write_all(&data)?;
        return Ok(());
    }
    if let Some(d) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(d)?;
    }
    std::fs::write(path, data)?;
    Ok(())
}

/// Clipboard text as a note to pin; a colour value becomes a colour card.
fn text_card(f: &Fonts, text: &str, s: f32) -> Image {
    let t = ui::theme();
    let px = 15.0 * s;
    let pad = (16.0 * s) as i32;
    let one = text.trim();
    let color = one.strip_prefix('#').filter(|h| h.len() == 6).and_then(|h| u32::from_str_radix(h, 16).ok()).map(|c| c | 0xFF000000);
    if let Some(c) = color {
        let (w, h) = ((150.0 * s) as i32, (120.0 * s) as i32);
        let mut img = Image::filled(w, h, c);
        f.put_centered(&mut Canvas::on(&mut img, pt(0, 0)), &hex(c), rect(0, 0, w, h), px, ui::contrast(c));
        return img;
    }
    let text: String = text.replace('\t', "    ").chars().take(6000).collect();
    let mut lines = f.wrap(&text, px, Some(640.0 * s));
    lines.truncate(80);
    let (base, lh) = f.metrics(px);
    let w = lines.iter().fold(0.0f32, |a, l| a.max(l.width)).ceil() as i32 + 2 * pad;
    let h = lines.len() as i32 * lh as i32 + 2 * pad;
    let mut img = Image::filled(w, h, t.panel);
    let mut c = Canvas::on(&mut img, pt(0, 0));
    for (i, l) in lines.iter().enumerate() {
        f.draw(&mut c, l, pad as f32, pad + i as i32 * lh as i32 + base as i32, px, t.text);
    }
    img
}
