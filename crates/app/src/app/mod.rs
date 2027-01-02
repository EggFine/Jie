//! The program itself: turns shortcuts, clicks and commands into screenshots,
//! pins and files. Knows nothing about any particular desktop.

pub mod apart;
mod camera;
mod corner;
mod cutter;
mod cutting;
mod film;
mod history;
mod pins;
mod scroll;
mod take;
mod talk;
mod tools;
mod walk;
mod windows;

use crate::platform::{Backend, Event, Result, Role, Skip, Spoken, WinId};
use crate::store::{self, About};
use apart::Said;
use camera::{Camera, LensNews};
use corner::Corner;
use cutter::{CutNews, Cutting};
use film::{Filming, Replay};
use jie_core::canvas::Canvas;
use jie_core::config::{Choice, Config, Hotkey, JOBS, Job};
use jie_core::editor::{Editor, Reading, Told, hex, is_link};
use jie_core::formats::Format;
use jie_core::gallery::Gallery;
use jie_core::geom::{Point, Rect, pt, rect};
use jie_core::image::Image;
use jie_core::input::{Action, Button, Cursor, Input, Key, Mods, WinInfo};
use jie_core::look::{Dress, Ground, Look, Paper};
use jie_core::panels::{Menu, ScrollCmd, ScrollPanel, Toast};
use jie_core::settings::{Page, Settings, Wish};
use jie_core::shelf::{Book, Info};
use jie_core::stitch::{Step, Stitcher};
use jie_core::text::Fonts;
use jie_core::ui::{self, ACCENT, Icon, fill, tr};
use jie_core::{secrets, words};
use std::collections::HashMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread::JoinHandle;
use talk::{For, Hold, PageNews, TalkNews};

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
const T_FILM: u32 = 6;
/// With the number of the corner picture it is for.
const T_CORNER: u32 = 1 << 16;

const HK_SCROLL_DONE: u32 = 100;
const HK_SCROLL_CANCEL: u32 = 101;
/// The system's own screenshot keys.
const HK_SHOT: u32 = 110;
const HK_SCREEN: u32 = 111;

/// The overlay, one window per monitor, or a single board window.
struct Session {
    editor: Editor,
    wins: Vec<(WinId, Rect)>,
    /// The picture of the history that is on the board.
    from: Option<u64>,
    about: About,
    /// The finished look belongs to it: not so for pins and files, which may have one already.
    dress: bool,
    /// "Windows only" holds just for this once; what it was before.
    only: Option<bool>,
}

/// A finished screenshot.
struct Done {
    /// Everything in one picture, in its finished look.
    pic: Image,
    /// Each area by itself, if there are several.
    pics: Vec<Image>,
    /// How much brighter than white they were: first `pic`, then `pics`. Mostly empty.
    glows: Vec<Option<Image>>,
    /// As the history keeps them: the drawings can still be changed.
    books: Arc<Vec<Book>>,
    about: About,
}

impl Done {
    fn glow(&self, n: usize) -> Option<&Image> {
        self.glows.get(n)?.as_ref()
    }
}

/// A window that is moved by its top.
struct Win<T> {
    id: WinId,
    r: Rect,
    view: T,
    grab: Option<(Point, Rect)>,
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
    /// Its translation while that is shown, else the original; and what it is made of.
    other: Option<Image>,
    told: Option<Box<Told>>,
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
    about: About,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Do {
    Job(Job),
    LateShot,
    Open,
    Settings,
    Quit,
    EndReplay,
    SolidPins,
    ClosePins,
    PinCopy,
    PinSave,
    PinEdit,
    PinRead,
    PinTalk,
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

/// News from the threads that do the slow things.
enum Found {
    Text(u64, Said),
    /// The same, to cover what is private.
    Private(u64, Said),
    /// Text of a file, for the clipboard.
    Copy(Said),
    Small(u64, Option<Image>),
    /// The picture behind a screenshot.
    Paper(Option<Image>),
    /// The history has changed.
    Kept,
    /// A line from the process that records, or from the one that watches the hands; with
    /// the number of the recording.
    Film(u32, String),
    Lens(u32, LensNews),
    /// From the processes behind the cutting window.
    Cut(u32, CutNews),
    Talk(For, TalkNews),
    TalkPage(PageNews),
    /// What the system writes besides the formats of our own.
    Formats(Vec<Format>),
}

/// What a command line asks for.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Ask {
    /// Started without a command while another Jie runs.
    pub open: bool,
    pub job: Option<Job>,
    pub settings: bool,
    pub quit: bool,
    pub files: Vec<PathBuf>,
    pub edit: bool,
    pub out: Option<PathBuf>,
    pub delay: u32,
    /// After the delay from the settings.
    pub later: bool,
    /// Ask for a picture to draw on.
    pub choose: bool,
    pub solid: bool,
    pub unpin: bool,
    /// Keep the last while no longer.
    pub forget: bool,
}

impl Ask {
    pub fn job(j: Job) -> Ask {
        Ask { job: Some(j), ..Ask::default() }
    }
}

pub struct App {
    pub config: Config,
    fonts: Rc<Fonts>,
    session: Option<Session>,
    pins: Vec<Pin>,
    scrolling: Option<Scrolling>,
    filming: Option<Filming>,
    replay: Option<Replay>,
    /// What the tray says: for how long something is recorded, and whether the last while is kept.
    clock: (Option<String>, bool),
    /// How many recordings there have been.
    films: u32,
    popup: Option<Popup>,
    settings: Option<Win<Settings>>,
    gallery: Option<Win<Gallery>>,
    cutting: Option<Cutting>,
    corner: Option<Corner>,
    corners: u32,
    toast: Option<WinId>,
    /// Stay in the background between screenshots.
    resident: bool,
    /// Something has been open since the last rest.
    warm: bool,
    quick: Option<Action>,
    /// Recognised text goes to the clipboard at once.
    copy_read: bool,
    out: Option<PathBuf>,
    pending: Option<Ask>,
    ticket: u64,
    found: (Sender<Found>, Receiver<Found>),
    threads: Vec<JoinHandle<()>>,
    copied: bool,
    quitting: bool,
    /// For whom a translation is being made now, and what ends that.
    talking: (Option<For>, Hold),
    /// What the Tab key is on.
    walk: Option<walk::Walk>,
    /// The last thing a screen reader was told beside what is in the windows.
    said: String,
    /// Keys that this computer has no place to keep, for as long as Jie runs; by host.
    keys: HashMap<String, String>,
    /// How to say how much to think, by model.
    efforts: HashMap<String, usize>,
}

/// Which window a screenshot shows.
fn about(e: &Editor) -> About {
    let (app, title) = e.subject().map(|w| (crate::platform::app_name(&w.app), w.title.clone())).unwrap_or_default();
    About { app, title, scale: e.scale() }
}

impl App {
    pub fn new(config: Config, fonts: Fonts, resident: bool) -> App {
        App {
            config,
            fonts: Rc::new(fonts),
            session: None,
            pins: Vec::new(),
            scrolling: None,
            filming: None,
            replay: None,
            clock: (None, false),
            films: 0,
            popup: None,
            settings: None,
            gallery: None,
            cutting: None,
            corner: None,
            corners: 0,
            toast: None,
            resident,
            warm: true,
            quick: None,
            copy_read: false,
            out: None,
            pending: None,
            ticket: 0,
            found: channel(),
            threads: Vec::new(),
            copied: false,
            walk: None,
            said: String::new(),
            quitting: false,
            talking: Default::default(),
            keys: HashMap::new(),
            efforts: HashMap::new(),
        }
    }

    pub fn start(&mut self, b: &mut dyn Backend) {
        self.apply_look();
        if self.resident {
            self.stay(b);
            if !self.config.guided && !self.config.seen_help {
                self.open_settings(b, Page::Welcome);
            }
            self.config.guided = true;
            let c = self.config.clone();
            self.spawn(move || {
                store::sweep();
                history::prune_now(&c);
                apart::offer_tasks();
            });
        }
    }

    fn stay(&mut self, b: &mut dyn Backend) {
        self.resident = true;
        b.tray(true);
        self.bind_keys(b);
    }

    fn apply_look(&self) {
        let before = ui::lang();
        store::speak(&self.config);
        if ui::lang() != before {
            // Each writes some of the same letters its own way.
            self.fonts.renew(crate::platform::fonts());
        }
        let t = store::taste();
        ui::set_taste(match self.config.theme {
            Choice::Auto => t,
            c => ui::Taste { dark: c == Choice::B, colours: None, ..t },
        });
    }

    fn bind_keys(&mut self, b: &mut dyn Backend) -> Vec<u32> {
        // One that is run for a single task leaves the shortcuts alone, save for the two that
        // end a long screenshot.
        let own = self.config.keys.iter().filter(|_| self.resident);
        let mut keys: Vec<_> = own.enumerate().filter_map(|(i, k)| k.map(|k| (i as u32, k))).collect();
        let plain = |key| Hotkey { mods: Mods::default(), meta: false, key };
        if self.resident && self.config.print_key {
            if cfg!(target_os = "macos") {
                let mac = |c| Hotkey { mods: Mods { ctrl: true, shift: true, alt: false }, meta: false, key: Key::Char(c) };
                keys.extend([(HK_SCREEN, mac('3')), (HK_SHOT, mac('4')), (HK_SHOT + 2, mac('5'))]);
            } else if !self.config.keys.contains(&Some(plain(Key::Print))) {
                keys.push((HK_SHOT, plain(Key::Print)));
            }
        }
        if self.scrolling.is_some() {
            keys.extend([(HK_SCROLL_DONE, plain(Key::Enter)), (HK_SCROLL_CANCEL, plain(Key::Esc))]);
        }
        b.hotkeys(&keys)
    }

    /// Call when no more events are waiting: draws everything that changed once.
    pub fn flush(&mut self, b: &mut dyn Backend) {
        self.repaint(b);
        self.speak(b);
        self.maybe_leave(b);
    }

    /// Freehand drawing needs every pointer position, all else only the last.
    pub fn wants_every_move(&self) -> bool {
        self.session.as_ref().is_some_and(|s| s.editor.is_drawing())
    }

    fn spawn(&mut self, f: impl FnOnce() + Send + 'static) {
        self.threads.retain(|t| !t.is_finished());
        self.threads.push(std::thread::spawn(f));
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
                if let Some(s) = &mut self.settings
                    && s.id == w
                    && s.view.listening.is_some()
                {
                    let wish = s.view.record(k, m, true);
                    self.grant(b, wish);
                }
            }
            Event::Reach(w, n, press) => self.reach(b, w, n, press),
            Event::Slide(w, n, to) => self.slide(b, w, n, to),
            Event::Leave(w) => self.on_leave(b, w),
            Event::Timer(t) => self.on_timer(b, t),
            Event::Hotkey(HK_SCROLL_DONE) => self.end_scroll(b, true),
            Event::Hotkey(HK_SCROLL_CANCEL) => self.end_scroll(b, false),
            Event::Hotkey(HK_SCREEN) => self.ask(b, Ask::job(Job::Screen)),
            Event::Hotkey(i) if i >= HK_SHOT => self.ask(b, Ask::job(Job::Shot)),
            Event::Hotkey(i) => {
                if let Some(j) = JOBS.get(i as usize) {
                    self.ask(b, Ask::job(*j));
                }
            }
            Event::Tray(menu, at) => {
                if menu {
                    self.tray_menu(b, at);
                } else if self.is_filming() {
                    self.next_film(b);
                } else {
                    self.ask(b, Ask::job(Job::Shot));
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
            || self.filming.is_some()
            || self.replay.is_some()
            || self.popup.is_some()
            || self.settings.is_some()
            || self.gallery.is_some()
            || self.cutting.is_some()
            || self.corner.is_some()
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
            self.quit(b);
        }
    }

    fn quit(&mut self, b: &mut dyn Backend) {
        self.quitting = true;
        // What is still being written to the history.
        for t in std::mem::take(&mut self.threads) {
            let _ = t.join();
        }
        b.quit();
    }

    pub fn ask(&mut self, b: &mut dyn Backend, a: Ask) {
        if a.later {
            return self.ask(b, Ask { later: false, delay: self.config.delay as u32, ..a });
        }
        if a.choose {
            if let Some(f) = b.ask_picture() {
                self.ask(b, Ask { files: vec![f], edit: true, ..Ask::default() });
            }
            return;
        }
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
            return self.quit(b);
        }
        if a.open {
            // Someone who starts a program that is there already wants to use it.
            return if self.resident { self.ask(b, Ask::job(Job::Shot)) } else { self.stay(b) };
        }
        if a.settings {
            return self.open_settings(b, Page::Keys);
        }
        if a.solid {
            return self.solid_pins(b);
        }
        if a.forget {
            self.end_replay(b);
        }
        if a.unpin {
            return self.close_pins(b);
        }
        self.out = a.out.clone();
        if !a.files.is_empty() {
            for f in &a.files {
                if Self::is_film(f) {
                    self.open_cutter(b, f.clone(), About::default(), None, false);
                    continue;
                }
                match apart::open(f) {
                    Ok(img) if a.edit => self.open_board(b, img, None, false),
                    Ok(img) if a.job == Some(Job::Ocr) => self.read_file(b, img),
                    Ok(img) if a.job == Some(Job::Translate) => {
                        self.open_board(b, img, None, false);
                        self.carry_out(b, Action::Translate);
                    }
                    Ok(img) => self.pin(b, img, None),
                    Err(e) => self.tell(b, Icon::Close, &format!("{}: {e}", f.display())),
                }
            }
            return;
        }
        self.copy_read = a.job == Some(Job::Ocr);
        match a.job {
            Some(Job::PinClipboard) => self.pin_clipboard(b),
            Some(Job::Screen) => self.whole_screen(b),
            Some(Job::History) => self.open_gallery(b),
            Some(Job::Record) if self.filming.is_some() => self.next_film(b),
            Some(Job::Replay) => self.replay(b),
            Some(j) => {
                self.quick = match j {
                    Job::Scroll => Some(Action::Scroll),
                    Job::Ocr => Some(Action::Ocr),
                    Job::Record => Some(Action::Record),
                    Job::Translate => Some(Action::Translate),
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
                self.open_overlay(b, j);
            }
            None => {}
        }
    }

    // ---- taking a screenshot ---------------------------------------------------------------

    fn skip(&self) -> Skip {
        Skip { icons: self.config.hide_icons, own: self.config.hide_self, bright: self.config.bright }
    }

    fn open_overlay(&mut self, b: &mut dyn Backend, job: Job) {
        if self.session.is_some() || self.scrolling.is_some() {
            return;
        }
        self.close_popup(b);
        self.close_toast(b);
        self.close_corner(b);
        self.apply_look();
        let t = std::time::Instant::now();
        let cap = match b.capture(self.skip()) {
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
        editor.look = self.config.look.clone();
        editor.looks = self.config.looks.clone();
        let mut only = None;
        match job {
            Job::Window => only = Some(std::mem::replace(&mut editor.prefs.window_only, true)),
            Job::Last => {
                editor.input(Input::Key(Key::Char('r'), Mods::default()));
            }
            _ => {}
        }
        if !self.config.seen_help {
            editor.say(tr(
                "拖动框选，单击选中高亮的区块，按 F1 看全部用法",
                "Drag to choose, click to take the highlighted block, F1 shows everything",
            ));
        }
        self.session = Some(Session { editor, wins: Vec::new(), from: None, about: About::default(), dress: true, only });
        self.show_session(b, areas);
        trace("overlay visible", t);
        self.fetch_paper(b);
    }

    /// The backdrop chosen last time may be a picture: load it while they choose an area.
    fn fetch_paper(&mut self, b: &mut dyn Backend) {
        let Some(s) = self.session.as_ref().filter(|s| s.editor.needs().is_some()) else { return };
        let look = &s.editor.look;
        let file = if look.ground == Ground::Wallpaper { b.wallpaper() } else { Some(PathBuf::from(&look.picture)) };
        let (tx, wake) = (self.found.0.clone(), b.waker());
        self.spawn(move || {
            let _ = tx.send(Found::Paper(file.and_then(|f| apart::open(&f).ok())));
            wake();
        });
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

    /// A picture on a board of its own, `about` saying where it is from.
    pub fn open_board(&mut self, b: &mut dyn Backend, img: Image, about: Option<About>, dress: bool) {
        self.close_session(b);
        self.close_corner(b);
        let p = b.pointer();
        let (screen, scale) = b.screen_at(p);
        let about = about.unwrap_or(About { scale: 1.0, ..About::default() });
        let mut editor = Editor::board(img, screen, scale, self.fonts.clone(), self.config.prefs.clone());
        editor.look = if dress { self.config.look.clone() } else { Look { dress: Dress::Plain, ..self.config.look.clone() } };
        editor.looks = self.config.looks.clone();
        self.session = Some(Session { editor, wins: Vec::new(), from: None, about, dress, only: None });
        self.show_session(b, vec![screen]);
        self.fetch_paper(b);
    }

    /// Take a picture of the history up again where it was left.
    fn open_book(&mut self, b: &mut dyn Backend, book: &Book) {
        let about = About { app: book.info.app.clone(), title: book.info.title.clone(), scale: book.info.scale as f32 / 100.0 };
        self.open_board(b, book.bare(), Some(about), true);
        if let Some(s) = &mut self.session {
            s.from = Some(book.info.id);
            s.editor.restore(&book.marks);
            self.repaint(b);
        }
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
        if let Some(For::Shot(_)) = self.talking.0 {
            self.talking.1.drop();
        }
        if let Some(mut s) = self.session.take() {
            for (w, _) in s.wins {
                b.close(w);
            }
            if let Some(o) = s.only {
                s.editor.prefs.window_only = o;
            }
            self.config.prefs = s.editor.prefs.clone();
            if s.dress {
                self.config.look = s.editor.look.clone();
            }
            if s.editor.origin().is_none() && !s.editor.is_choosing() {
                self.config.last_area = Some(s.editor.selection());
            }
            self.config.seen_help = true;
            store::save(&self.config);
        }
    }

    fn on_input(&mut self, b: &mut dyn Backend, w: WinId, i: Input) {
        if !self.walk(b, w, &i) {
            self.put_in(b, w, i);
        }
        self.see_ring(b);
    }

    fn put_in(&mut self, b: &mut dyn Backend, w: WinId, i: Input) {
        if self.popup.as_ref().is_some_and(|p| p.win == w) {
            return self.popup_input(b, i);
        }
        if self.settings.as_ref().is_some_and(|s| s.id == w) {
            return self.settings_input(b, i);
        }
        if self.cutting.as_ref().is_some_and(|s| s.win.id == w) {
            return self.cutter_input(b, i);
        }
        if self.gallery.as_ref().is_some_and(|s| s.id == w) {
            return self.gallery_input(b, i);
        }
        if self.corner.as_ref().is_some_and(|s| s.win == w) {
            return self.corner_input(b, i);
        }
        if self.scrolling.as_ref().is_some_and(|s| s.panel == w) {
            return self.scroll_input(b, i);
        }
        if let Some(f) = &self.filming {
            if f.bar_win() == Some(w) {
                return self.bar_input(b, i);
            }
            if f.count_win() == Some(w) {
                return self.count_input(b, i);
            }
            if f.board_win() == Some(w) {
                return self.board_input(b, i);
            }
            if f.camera.as_ref().is_some_and(|c| c.win() == Some(w)) {
                return self.camera_input(b, i);
            }
        }
        if let Some(n) = self.pins.iter().position(|p| p.win == w) {
            return self.pin_input(b, n, i);
        }
        let Some(s) = &mut self.session else { return };
        let Some((_, r)) = s.wins.iter().find(|x| x.0 == w).copied() else { return };
        let shift = s.editor.origin().map_or(pt(0, 0), |o| o - pt(r.x, r.y));
        let i = shifted(i, shift);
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

    /// Everything a finished screenshot leaves behind, before its windows close.
    fn done(&mut self) -> Option<Done> {
        let s = self.session.as_mut()?;
        let e = &s.editor;
        if e.origin().is_none() {
            s.about = about(e);
        }
        let about = s.about.clone();
        let pic = e.render();
        let areas = e.areas();
        let pics = if areas.len() > 1 { e.pictures() } else { Vec::new() };
        let mut glows = vec![if pics.is_empty() { e.glow(areas[0], &pic) } else { None }];
        glows.extend(areas.iter().zip(&pics).map(|(r, p)| e.glow(*r, p)));
        let from = s.from;
        let scale = (about.scale * 100.0) as u16;
        let book = |k: jie_core::editor::Kept| {
            let id = from.unwrap_or_else(history::new_id);
            let info = Info { id, w: k.pic.w, h: k.pic.h, scale, app: about.app.clone(), title: about.title.clone(), ..Info::default() };
            Book { info, pic: k.pic, marks: k.marks, under: k.under }
        };
        Some(Done { pic, pics, glows, books: Arc::new(e.keep().into_iter().map(book).collect()), about })
    }

    /// Put it into the history, unless it is off or the program is one to leave out.
    fn keep(&mut self, b: &dyn Backend, d: &Done) {
        let app = d.about.app.to_lowercase();
        let skip = self.config.skip.iter().any(|s| !app.is_empty() && app.contains(&s.to_lowercase()));
        if !self.config.history || skip || self.out.is_some() {
            return;
        }
        let (books, c) = (d.books.clone(), self.config.clone());
        let (tx, wake) = (self.found.0.clone(), b.waker());
        self.spawn(move || {
            let t = std::time::Instant::now();
            for k in books.iter() {
                let words = if c.find_text && k.info.film.is_empty() { apart::read(&k.pic).text() } else { String::new() };
                let stored = if words.is_empty() {
                    history::add(k, &c)
                } else {
                    history::add(
                        &Book { info: Info { words, ..k.info.clone() }, pic: k.pic.clone(), marks: k.marks.clone(), under: k.under.clone() },
                        &c,
                    )
                };
                if let Err(e) = stored {
                    eprintln!("jie: {e}");
                }
            }
            trace("kept", t);
            let _ = tx.send(Found::Kept);
            wake();
        });
    }

    fn carry_out(&mut self, b: &mut dyn Backend, a: Action) {
        let Some(s) = &mut self.session else { return };
        match a {
            Action::Close => self.close_session(b),
            Action::Copy => {
                let Some(d) = self.done() else { return };
                self.close_session(b);
                self.keep(b, &d);
                self.deliver(b, d);
            }
            Action::Save => {
                let Some(d) = self.done() else { return };
                self.close_session(b);
                self.keep(b, &d);
                self.save_done(b, d, None);
            }
            Action::SaveAs => {
                let Some(d) = self.done() else { return };
                let Some(s) = &mut self.session else { return };
                // The dialog would open underneath. Cancel there comes back to the drawing.
                let at: Vec<Rect> = s.wins.drain(..).map(|(w, r)| (b.close(w), r).1).collect();
                match b.ask_path(&store::new_file(&self.config, &d.about, &d.pic)) {
                    Some(to) => {
                        self.close_session(b);
                        self.keep(b, &d);
                        self.save_done(b, d, Some(to));
                    }
                    None => self.show_session(b, at),
                }
            }
            Action::Pin => {
                let board = s.editor.origin().is_some();
                let at = s.editor.selection();
                let Some(d) = self.done() else { return };
                self.close_session(b);
                self.keep(b, &d);
                self.pin(b, d.pic, (!board).then_some(at));
            }
            Action::Scroll => {
                let (area, about) = (s.editor.selection(), about(&s.editor));
                self.close_session(b);
                self.begin_scroll(b, area, about);
            }
            Action::Record => {
                let (area, about, window) = (s.editor.selection(), about(&s.editor), s.editor.followed().cloned());
                self.close_session(b);
                self.begin_film(b, area, about, window);
            }
            Action::Ocr | Action::Cover => {
                let (img, at) = (s.editor.plain(false), s.editor.selection());
                s.editor.quick = None;
                s.editor.say(if a == Action::Ocr { tr("正在识别…", "Reading…") } else { tr("正在找…", "Looking…") });
                self.ticket += 1;
                let (tx, wake, ticket) = (self.found.0.clone(), b.waker(), self.ticket);
                self.spawn(move || {
                    let said = apart::read(&img).offset(at.x, at.y);
                    let _ = tx.send(if a == Action::Ocr { Found::Text(ticket, said) } else { Found::Private(ticket, said) });
                    wake();
                });
                self.repaint(b);
            }
            Action::Translate => self.translate(b, None),
            Action::Into(to) => {
                // What was chosen once is chosen for the next time too.
                if self.config.talks.to() != to {
                    if self.config.talks.second() == to {
                        self.config.talks.second = self.config.talks.to().into();
                    }
                    self.config.talks.to = to.into();
                    store::save(&self.config);
                }
                self.translate(b, Some(to));
            }
            Action::Word(old, new) => {
                let words = &mut self.config.talks.words;
                words.retain(|w| w.0 != old);
                words.push((old, new));
                store::save(&self.config);
                s.editor.say(tr("记住了，以后都这样译", "Remembered for every translation"));
                self.repaint(b);
            }
            Action::TalkSettings => {
                self.close_session(b);
                self.open_settings(b, Page::Talk);
            }
            Action::CopyText(t, ends) => {
                let ok = b.copy_text(&t).is_ok();
                self.copied |= ok;
                let Some(s) = &mut self.session else { return };
                if ends {
                    self.close_session(b);
                    let short: String = t.chars().take(24).collect();
                    let text =
                        if t.contains('\n') { tr("文字已复制", "Text copied").into() } else { format!("{} {short}", tr("已复制", "Copied")) };
                    self.tell(b, Icon::Check, &text);
                } else {
                    s.editor.say(tr("已复制", "Copied"));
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
            Action::PasteImage => {
                match b.paste_image() {
                    Some(img) => s.editor.append(&img),
                    None => s.editor.say(tr("剪贴板里没有图片", "The clipboard holds no picture")),
                }
                self.repaint(b);
            }
            Action::Paper(pick) => self.load_paper(b, pick),
            Action::Warp(p) => b.warp(p),
        }
    }

    /// The picture behind a finished screenshot: the wallpaper, or a file of theirs.
    fn load_paper(&mut self, b: &mut dyn Backend, pick: bool) {
        let Some(s) = &mut self.session else { return };
        let look = s.editor.look.clone();
        let file = if look.ground == Ground::Wallpaper {
            b.wallpaper()
        } else if pick || look.picture.is_empty() {
            let at: Vec<Rect> = s.wins.drain(..).map(|(w, r)| (b.close(w), r).1).collect();
            let f = b.ask_picture();
            self.show_session(b, at);
            f
        } else {
            Some(PathBuf::from(&look.picture))
        };
        let Some(s) = &mut self.session else { return };
        let paper = file.as_deref().and_then(|f| apart::open(f).ok()).map(|i| Rc::new(Paper::new(i)));
        if let (Ground::Picture, Some(f), true) = (look.ground, &file, paper.is_some()) {
            s.editor.look.picture = f.display().to_string();
        }
        let missing = paper.is_none() && look.ground == Ground::Wallpaper;
        s.editor.set_paper(paper);
        if missing {
            s.editor.say(tr("问不到壁纸在哪，选一张图片吧", "The wallpaper cannot be found; choose a picture instead"));
        }
        self.repaint(b);
    }

    /// Finished picture: to the clipboard, and to a file when asked.
    fn deliver(&mut self, b: &mut dyn Backend, d: Done) {
        if self.out.is_some() {
            return self.save_done(b, d, None);
        }
        match b.copy_image(&d.pic) {
            Ok(()) => {
                self.copied = true;
                if self.config.save_copies {
                    return self.save_done(b, d, None);
                }
                self.show_corner(b, d, tr("已复制", "Copied").into(), None, false);
            }
            Err(e) => self.tell(b, Icon::Close, &format!("{} {e}", tr("复制失败：", "Copy failed:"))),
        }
    }

    fn save_done(&mut self, b: &mut dyn Backend, d: Done, to: Option<PathBuf>) {
        let asked = self.out.take();
        // Whoever named the file, often a script, needs no message about it.
        let quiet = asked.is_some();
        let one = to.or(asked);
        let mut last = PathBuf::new();
        let all: Vec<&Image> = if d.pics.is_empty() || one.is_some() { vec![&d.pic] } else { d.pics.iter().collect() };
        for (i, pic) in all.iter().enumerate() {
            let glow = d.glow(if d.pics.is_empty() || one.is_some() { 0 } else { i + 1 });
            last = one.clone().unwrap_or_else(|| store::new_file(&self.config, &d.about, pic));
            if let Err(e) = self.write(&last, pic, glow, d.about.scale) {
                return self.tell(b, Icon::Close, &format!("{} {e}", tr("保存失败：", "Could not save:")));
            }
        }
        if quiet {
            return;
        }
        let name = last.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let text = if all.len() > 1 {
            format!("{}{}", all.len(), tr(" 张已保存", " pictures saved"))
        } else {
            format!("{} {name}", tr("已保存", "Saved"))
        };
        self.show_corner(b, d, text, Some(last), true);
    }

    fn write(&self, path: &Path, img: &Image, glow: Option<&Image>, scale: f32) -> Result<()> {
        if self.config.half && scale > 1.01 {
            let small = |v: i32| ((v as f32 / scale).round() as i32).max(1);
            let small = |i: &Image| i.resized(small(i.w), small(i.h));
            return write_image(path, &small(img), glow.map(small).as_ref(), 1.0);
        }
        write_image(path, img, glow, scale)
    }

    /// Save a picture that is not a screenshot just taken.
    fn save(&mut self, b: &mut dyn Backend, img: &Image, about: &About) {
        let path = store::new_file(&self.config, about, img);
        match self.write(&path, img, None, about.scale) {
            Ok(()) => {
                let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                self.tell(b, Icon::Check, &format!("{} {name}", tr("已保存", "Saved")));
            }
            Err(e) => self.tell(b, Icon::Close, &format!("{} {e}", tr("保存失败：", "Could not save:"))),
        }
    }

    fn whole_screen(&mut self, b: &mut dyn Backend) {
        self.close_corner(b);
        match b.capture(self.skip()) {
            Ok(c) => {
                // The monitor with the pointer; a file gets the whole desktop.
                let all = self.out.is_some();
                let shots: Vec<_> = c.shots.iter().filter(|s| all || s.rect.contains(c.pointer)).collect();
                let r = shots.iter().fold(Rect::EMPTY, |a, s| a.union(&s.rect));
                let mut pic = Image::filled(r.w, r.h, 0xFF000000);
                let mut glow = shots.iter().any(|s| s.glow.is_some()).then(|| Image::filled(r.w, r.h, 0xFF000000));
                for s in &c.shots {
                    pic.blit(&s.img, s.rect.x - r.x, s.rect.y - r.y);
                    if let (Some(all), Some(g)) = (&mut glow, &s.glow) {
                        all.blit(g, s.rect.x - r.x, s.rect.y - r.y);
                    }
                }
                let scale = shots.first().map_or(1.0, |s| s.scale);
                let info = Info { id: history::new_id(), w: pic.w, h: pic.h, scale: (scale * 100.0) as u16, ..Info::default() };
                let books = Arc::new(vec![Book { info, pic: pic.clone(), marks: String::new(), under: None }]);
                let d = Done { pic, pics: Vec::new(), glows: vec![glow], books, about: About { scale, ..About::default() } };
                self.keep(b, &d);
                self.deliver(b, d);
                if self.copied && self.toast.is_none() && self.corner.is_none() {
                    self.tell(b, Icon::Check, tr("整个屏幕已复制", "Screen copied"));
                }
            }
            Err(e) => self.tell(b, Icon::Close, &format!("{} {e}", tr("截不了屏：", "Cannot capture:"))),
        }
    }

    // ---- news from the threads -------------------------------------------------------------

    /// Text of a picture file, straight to the clipboard.
    fn read_file(&mut self, b: &mut dyn Backend, img: Image) {
        self.tell(b, Icon::Ocr, tr("正在识别…", "Reading…"));
        let (tx, wake) = (self.found.0.clone(), b.waker());
        self.spawn(move || {
            let _ = tx.send(Found::Copy(apart::read(&img)));
            wake();
        });
    }

    fn collect(&mut self, b: &mut dyn Backend) {
        let mut talks = false;
        while let Ok(f) = self.found.1.try_recv() {
            talks |= matches!(f, Found::Talk(..));
            match f {
                Found::Text(t, said) if t == self.ticket => {
                    let Some(s) = &mut self.session else { continue };
                    let note = said.note;
                    if note.is_none() || !said.rows.is_empty() || !said.codes.is_empty() {
                        s.editor.show_reading(Reading::new(words::Page::new(said.rows), said.codes));
                    }
                    let text = s.editor.reading().map(|r| r.text(true)).filter(|t| !t.is_empty());
                    if let Some(n) = note {
                        s.editor.say(n);
                    } else if let (true, Some(t)) = (self.copy_read, text)
                        && b.copy_text(&t).is_ok()
                    {
                        self.copied = true;
                        s.editor.say(tr("已经复制了，也可以在图上只选一段", "Copied. You can also choose a part on the picture"));
                    }
                    self.repaint(b);
                }
                Found::Private(t, said) if t == self.ticket => {
                    let Some(s) = &mut self.session else { continue };
                    let mut places: Vec<Rect> = Vec::new();
                    for r in &said.rows {
                        let pad = (r.r.h / 8).max(2);
                        places.extend(secrets::find(&r.text).into_iter().map(|f| r.span(f.start, f.end).grow(pad)));
                    }
                    match said.note {
                        Some(n) if said.rows.is_empty() => s.editor.say(n),
                        _ => s.editor.cover(&places),
                    }
                    self.repaint(b);
                }
                Found::Text(..) | Found::Private(..) => {}
                Found::Copy(said) => {
                    let note = said.note.clone();
                    let t = said.text();
                    if t.is_empty() {
                        let text = note.unwrap_or(tr("没认出文字", "No text found").into());
                        self.tell(b, Icon::Close, &text);
                    } else if b.copy_text(&t).is_ok() {
                        self.copied = true;
                        self.tell(b, Icon::Check, tr("文字已复制", "Text copied"));
                    }
                }
                Found::Paper(img) => {
                    if let Some(s) = self.session.as_mut().filter(|s| s.editor.needs().is_some()) {
                        s.editor.set_paper(img.map(|i| Rc::new(Paper::new(i))));
                        self.repaint(b);
                    }
                }
                Found::Small(id, img) => self.small_ready(b, id, img),
                Found::Kept => self.refill_gallery(b),
                Found::Film(n, line) => self.film_news(b, n, &line),
                Found::Cut(n, news) => self.cut_news(b, n, news),
                Found::Lens(n, news) => self.lens_news(b, n, news),
                Found::Formats(v) => self.formats_known(b, v),
                Found::Talk(whom, n) => self.talk_news(b, whom, n),
                Found::TalkPage(n) => self.talk_page_news(b, n),
            }
        }
        if talks {
            self.talk_settled(b);
        }
    }

    // ---- small things --------------------------------------------------------------------------------------

    pub fn tell(&mut self, b: &mut dyn Backend, icon: Icon, text: &str) {
        self.close_toast(b);
        if b.notify(text) {
            return;
        }
        if b.reader() {
            b.announce(text);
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
        } else if self.settings.as_ref().is_some_and(|s| s.id == w) {
            self.close_settings(b);
        } else if self.gallery.as_ref().is_some_and(|s| s.id == w) {
            self.close_gallery(b);
        } else if self.cutting.as_ref().is_some_and(|s| s.win.id == w) {
            self.close_cutter(b);
        } else if self.corner.as_ref().is_some_and(|s| s.win == w) {
            self.corner_left(b);
        } else if self.filming.as_ref().is_some_and(|f| f.bar_win() == Some(w)) {
            self.bar_left(b);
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
            T_FILM => self.film_tick(b),
            T_DELAY => {
                if let Some(a) = self.pending.take() {
                    self.ask(b, a);
                }
            }
            T_QUIT => b.quit(),
            t if t >= T_CORNER => self.corner_timer(b, t - T_CORNER),
            _ => {}
        }
    }
}

fn shifted(i: Input, by: Point) -> Input {
    match i {
        Input::Move(p, m) => Input::Move(p + by, m),
        Input::Down { at, button, clicks, mods } => Input::Down { at: at + by, button, clicks, mods },
        Input::Up { at, button, mods } => Input::Up { at: at + by, button, mods },
        Input::Wheel { at, steps, mods } => Input::Wheel { at: at + by, steps, mods },
        i => i,
    }
}

/// Write a picture in the format its name asks for.
fn write_image(path: &Path, img: &Image, glow: Option<&Image>, scale: f32) -> Result<()> {
    let ext = path.extension().map(|e| e.to_string_lossy().into_owned()).unwrap_or_default();
    let format = Format::from_ext(&ext).unwrap_or_default();
    let data = match glow {
        Some(g) if format == Format::Jpeg => jie_core::glow::encode(img, g, 92)?,
        _ if format.is_borrowed() => apart::encode(img, glow, format)?,
        _ => format.encode(img, scale)?,
    };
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
