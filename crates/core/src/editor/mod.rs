//! The screenshot overlay: choosing an area, drawing on it, handing it over.
//!
//! Pure state machine. The platform layer feeds it [`Input`], repaints what
//! [`Editor::take_damage`] reports and carries out the [`Action`]s it returns.

use crate::annot::{Annot, Grip, Hide, Kind, P, Scene, Stroke, TextLook, box_grips, fp, pull_box, snap_angle, snap_square};
use crate::canvas::{Canvas, Color, Path, mix, with_alpha};
use crate::detect::{Edges, nearly};
use crate::geom::{Damage, Point, Rect, pt, rect};
use crate::image::{Image, luma};
use crate::input::{Action, Button, Cursor, Input, Key, Mods, Prefs, RowsAs, WinInfo};
use crate::look::{Dress, Ground, Look, Paper, RATIOS};
use crate::text::Fonts;
use crate::ui::{self, CTRL, Icon, PIN, SWATCHES, fill, icon, panel, panel_bounds, theme, tr};
use crate::words::Spot;
use std::rc::Rc;
use std::sync::{Arc, OnceLock};

mod bars;
mod out;
mod paint;
mod reading;
mod stops;
mod talking;
mod tools;

pub use out::Kept;
pub use reading::Reading;
pub use talking::{Told, View};
use tools::{Btn, Face, TOOLS};
pub use tools::{Cmd, Tool};

/// One monitor as it looked when the shutter closed.
#[derive(Clone)]
pub struct Shot {
    pub img: Arc<Image>,
    /// Where it sits on the desktop, in physical pixels.
    pub rect: Rect,
    pub scale: f32,
    /// How much brighter than white it was, as `light::Light` tells it.
    pub glow: Option<Arc<Image>>,
    edges: Arc<OnceLock<Edges>>,
}

impl Shot {
    pub fn new(img: Image, at: Point, scale: f32) -> Shot {
        let r = rect(at.x, at.y, img.w, img.h);
        Shot { img: Arc::new(img), rect: r, scale, glow: None, edges: Arc::default() }
    }

    /// Look for edges in the background; the overlay never waits for it.
    pub fn find_edges(&self) {
        let (img, edges, scale) = (self.img.clone(), self.edges.clone(), self.scale);
        std::thread::spawn(move || {
            let _ = edges.set(Edges::find(&img, scale));
        });
    }

    pub fn find_edges_now(&self) {
        let _ = self.edges.set(Edges::find(&self.img, self.scale));
    }
}

#[derive(Clone, Debug)]
enum Drag {
    None,
    /// Pressed while choosing; not yet clear whether it is a click.
    Press(Point),
    Region {
        from: Point,
        r: Rect,
        /// Space held: the area being drawn moves as a whole.
        held: Option<Point>,
        /// One more area beside those chosen already.
        more: bool,
    },
    SelMove {
        grab: Point,
        start: Rect,
    },
    SelEdge {
        side: u8,
        start: Rect,
    },
    Draw {
        from: P,
    },
    Move {
        last: Point,
        moved: bool,
        /// The magnifier alone, not what it shows.
        glass: bool,
    },
    Pull {
        grip: Grip,
        start: Rect,
    },
    /// Choosing recognised words.
    Words {
        from: Spot,
    },
    /// Measuring from here.
    Measure(Point),
}

struct Typing {
    index: usize,
    caret: usize,
    preedit: String,
    pre_caret: usize,
    fresh: bool,
}

#[derive(Clone, Copy, PartialEq, Debug)]
struct Zone {
    key: u32,
    r: Rect,
    sig: u64,
}

/// Brightness left outside the chosen area, of 256.
const KEEP: u32 = 128;

/// How far a new curved arrow bends.
const BEND: f32 = -0.22;

const K_SEL: u32 = 1;
const K_LABEL: u32 = 2;
const K_BAR: u32 = 3;
const K_PROPS: u32 = 4;
const K_LENS: u32 = 5;
const K_TIP: u32 = 6;
const K_GRIPS: u32 = 7;
const K_SPOT: u32 = 8;
const K_READ: u32 = 9;
const K_TOAST: u32 = 10;
const K_BRUSH: u32 = 11;
const K_HELP: u32 = 12;
const K_BACK: u32 = 13;
const K_BOARD: u32 = 14;
const K_RULER: u32 = 15;
const K_RING: u32 = 16;
const K_TALK: u32 = 20;
const K_AREA: u32 = 100;
const K_ANNOT: u32 = 1000;

pub struct Editor {
    shots: Vec<Shot>,
    wins: Vec<WinInfo>,
    desk: Rect,
    /// Set when editing a picture instead of the screen: the part now visible.
    view: Option<Rect>,
    /// Monitors line up pixel for pixel, so an area may span several.
    seamless: bool,
    pub fonts: Rc<Fonts>,
    pub prefs: Prefs,
    /// What to do as soon as an area is chosen, instead of opening the tools.
    pub quick: Option<Action>,
    pub last_area: Option<Rect>,
    choosing: bool,
    sel: Rect,
    /// What was chosen by pointing at it, not drawn by hand.
    picked: Rect,
    /// Areas chosen before this one, all part of the result.
    areas: Vec<Rect>,
    level: usize,
    tool: Option<Tool>,
    annots: Vec<Rc<Annot>>,
    undo: Vec<Vec<Rc<Annot>>>,
    redo: Vec<Vec<Rc<Annot>>>,
    active: Option<usize>,
    drag: Drag,
    typing: Option<Typing>,
    picking: bool,
    pointer: Point,
    hover: Option<Cmd>,
    reading: Option<Reading>,
    talk: Option<talking::Talk>,
    pub look: Look,
    /// Looks saved under a name.
    pub looks: Vec<(String, Look)>,
    paper: Option<Rc<Paper>>,
    /// The row about the finished look is open.
    styling: bool,
    /// Measuring distances; the last line drawn.
    ruler: Option<Option<(Point, Point)>>,
    /// Width and height being typed.
    sizing: Option<String>,
    /// Size of the finished picture, if not its own. For boards.
    out: Option<(i32, i32)>,
    /// Esc pressed once with drawings that would be lost.
    leaving: bool,
    toast: Option<String>,
    help: bool,
    /// What the Tab key is on.
    ring: Option<Rect>,
    zones: Vec<Zone>,
    damage: Damage,
}

impl Editor {
    pub fn new(shots: Vec<Shot>, wins: Vec<WinInfo>, pointer: Point, fonts: Rc<Fonts>, prefs: Prefs) -> Editor {
        let desk = shots.iter().fold(Rect::EMPTY, |a, s| a.union(&s.rect));
        let covered: i64 = shots.iter().map(|s| s.rect.area()).sum();
        let seamless = shots.windows(2).all(|w| w[0].scale == w[1].scale) || covered == desk.area();
        let mut e = Editor {
            shots,
            wins,
            desk,
            view: None,
            seamless,
            fonts,
            prefs,
            quick: None,
            last_area: None,
            choosing: true,
            sel: Rect::EMPTY,
            picked: Rect::EMPTY,
            areas: Vec::new(),
            level: 0,
            tool: None,
            annots: Vec::new(),
            undo: Vec::new(),
            redo: Vec::new(),
            active: None,
            drag: Drag::None,
            typing: None,
            picking: false,
            pointer,
            hover: None,
            reading: None,
            talk: None,
            look: Look::default(),
            looks: Vec::new(),
            paper: None,
            styling: false,
            ruler: None,
            sizing: None,
            out: None,
            leaving: false,
            toast: None,
            help: false,
            ring: None,
            zones: Vec::new(),
            damage: Damage::default(),
        };
        e.sel = e.target(pointer);
        e.zones = e.zones_now();
        e.damage.add(desk);
        e
    }

    /// Edit a picture (a long screenshot, a file) on a board that scrolls when
    /// the picture is larger than the window.
    pub fn board(img: Image, window: Rect, scale: f32, fonts: Rc<Fonts>, prefs: Prefs) -> Editor {
        let all = img.rect();
        let mut e = Editor::new(vec![Shot::new(img, pt(0, 0), scale)], Vec::new(), pt(0, 0), fonts, prefs);
        e.desk = board_desk(all, window, scale);
        // A picture wider than the window starts at its left, where reading starts.
        let x = if all.w > window.w { e.desk.x } else { e.desk.x + (e.desk.w - window.w) / 2 };
        e.view = Some(rect(x, e.desk.y, window.w, window.h));
        e.toast = match (all.w > window.w, all.h > window.h) {
            (true, _) => Some(tr("滚轮上下移动，按住 Shift 左右移动", "The wheel moves up and down, with Shift left and right").into()),
            (_, true) => Some(tr("滚轮上下移动画面", "The wheel moves the picture").into()),
            _ => None,
        };
        e.seamless = false;
        e.choosing = false;
        e.sel = all;
        e.damage = Damage(vec![e.desk]);
        e.zones = e.zones_now();
        e
    }

    /// Desktop position shown at the window's top-left corner, for boards.
    pub fn origin(&self) -> Option<Point> {
        self.view.map(|v| pt(v.x, v.y))
    }

    fn pan(&mut self, dx: i32, dy: i32) {
        let Some(v) = self.view else { return };
        let n = v.offset(dx, dy).clamp_into(&self.desk);
        if n != v {
            self.view = Some(n);
            self.pointer = self.pointer + pt(n.x - v.x, n.y - v.y);
            self.damage.add(n);
        }
    }

    /// Visible part of the desktop around `p`, where floating panels must stay.
    fn screen_at(&self, p: Point) -> Rect {
        self.view.unwrap_or_else(|| self.shot_at(p).rect)
    }

    pub fn selection(&self) -> Rect {
        self.sel
    }

    /// All chosen areas, in the order they were chosen.
    pub fn areas(&self) -> Vec<Rect> {
        self.areas.iter().copied().chain([self.sel]).collect()
    }

    /// The chosen area at `p`.
    fn area_at(&self, p: Point) -> Option<Rect> {
        [self.sel].into_iter().chain(self.areas.iter().rev().copied()).find(|r| r.contains(p))
    }

    /// The window the chosen area belongs to.
    pub fn subject(&self) -> Option<&WinInfo> {
        let c = self.sel.center();
        self.wins.iter().find(|w| w.rect.contains(c))
    }

    /// The window to follow when it moves: the one that was pointed at, or a part of it.
    pub fn followed(&self) -> Option<&WinInfo> {
        self.subject().filter(|w| self.sel == self.picked || self.sel == w.rect)
    }

    /// Pixels on the board or the desktop.
    pub fn desk_size(&self) -> i64 {
        self.desk.area()
    }

    pub fn is_choosing(&self) -> bool {
        self.choosing
    }

    pub fn shots(&self) -> &[Shot] {
        &self.shots
    }

    pub fn is_drawing(&self) -> bool {
        matches!(self.drag, Drag::Draw { .. })
    }

    pub fn has_drawings(&self) -> bool {
        !self.annots.is_empty()
    }

    fn shot_at(&self, p: Point) -> &Shot {
        self.shots
            .iter()
            .find(|s| s.rect.contains(p))
            .or_else(|| {
                self.shots.iter().min_by_key(|s| {
                    let c = p_clamp(p, &s.rect);
                    (c.x - p.x).pow(2) as i64 + (c.y - p.y).pow(2) as i64
                })
            })
            .expect("at least one monitor")
    }

    /// Interface scale where the action is.
    pub fn scale(&self) -> f32 {
        let p = if self.choosing { self.pointer } else { pt(self.sel.right() - 1, self.sel.bottom() - 1) };
        self.shot_at(p).scale
    }

    pub fn base_at(&self, p: Point) -> u32 {
        self.shots.iter().find(|s| s.rect.contains(p)).map_or(0xFF000000, |s| s.img.get(p.x - s.rect.x, p.y - s.rect.y))
    }

    fn base_clamped(&self, p: Point) -> u32 {
        let s = self.shot_at(p);
        s.img.get_clamped(p.x - s.rect.x, p.y - s.rect.y)
    }

    // ---- choosing an area -------------------------------------------------

    /// Boxes offered at `p`, from the innermost to the whole monitor.
    fn offers(&self, p: Point) -> Vec<Rect> {
        let shot = self.shot_at(p);
        let win = self.wins.iter().map(|w| w.rect.intersect(&shot.rect)).find(|r| r.contains(p));
        let outer = win.unwrap_or(shot.rect);
        let mut v = Vec::new();
        if !self.prefs.window_only
            && let Some(e) = shot.edges.get()
        {
            let min = 18.0 * shot.scale;
            for b in e.boxes_at(p - pt(shot.rect.x, shot.rect.y)) {
                let b = b.offset(shot.rect.x, shot.rect.y);
                let inside = outer.contains_rect(&b) && !nearly(&b, &outer, (6.0 * shot.scale) as i32);
                if inside && b.w as f32 >= min && b.h as f32 >= min * 0.8 {
                    v.push(b);
                }
            }
        }
        v.push(outer);
        if outer != shot.rect {
            v.push(shot.rect);
        }
        v
    }

    fn target(&self, p: Point) -> Rect {
        let v = self.offers(p);
        v[self.level.min(v.len() - 1)]
    }

    fn limits(&self, from: Point) -> Rect {
        if self.seamless { self.desk } else { self.shot_at(from).rect }
    }

    fn choose(&mut self, r: Rect) -> Option<Action> {
        self.sel = r;
        self.choosing = false;
        self.ruler = None;
        self.drag = Drag::None;
        self.quick.clone()
    }

    // ---- input --------------------------------------------------------------

    pub fn input(&mut self, i: Input) -> Option<Action> {
        if !matches!(i, Input::Move(..) | Input::Lift(_)) {
            self.toast = None;
            self.leaving &= matches!(i, Input::Key(Key::Esc, _));
        }
        let a = self.handle(i);
        self.refresh();
        a
    }

    fn handle(&mut self, i: Input) -> Option<Action> {
        if self.talk_is_typing()
            && let Some(a) = self.talk_type(&i)
        {
            return a;
        }
        let choosing = matches!(self.drag, Drag::None | Drag::Press(_) | Drag::Region { .. });
        match i {
            // With the button held on a drawing only these mean something.
            Input::Key(k, _) if !choosing && !matches!(k, Key::Esc | Key::Shift | Key::Space) => return None,
            Input::Wheel { steps, mods, .. } if !matches!(self.drag, Drag::None) => {
                if self.view.is_some() && !mods.ctrl {
                    self.scroll(steps, mods);
                    self.on_move(self.pointer, mods);
                }
                return None;
            }
            // The release got lost, as when another window took over for a moment.
            Input::Down { button: Button::Left | Button::Middle, mods, .. } if !matches!(self.drag, Drag::None) => {
                if let Some(a) = self.on_release(self.pointer, mods) {
                    return Some(a);
                }
            }
            _ => {}
        }
        match i {
            Input::Move(p, m) => {
                self.pointer = p_clamp(p, &self.desk);
                // The key may have been let go where nobody told us.
                if !m.alt {
                    self.peek(false);
                }
                self.on_move(self.pointer, m);
                None
            }
            Input::Down { at, button, clicks, mods } => {
                self.pointer = at;
                match button {
                    Button::Left => self.on_press(at, clicks, mods),
                    Button::Right => self.back_out(false),
                    Button::Middle => (!self.choosing).then_some(Action::Pin),
                }
            }
            Input::Up { at, button: Button::Left, mods } => self.on_release(at, mods),
            Input::Up { .. } => None,
            Input::Wheel { at, steps, mods } => {
                self.on_wheel(at, steps, mods);
                None
            }
            Input::Key(k, m) => self.on_key(k, m),
            Input::Lift(Key::Alt) => {
                self.peek(false);
                None
            }
            Input::Lift(k) => {
                if let (Key::Space, Drag::Region { held, .. }) = (k, &mut self.drag) {
                    *held = None;
                }
                None
            }
            Input::Text(s) => {
                if let Some(t) = &mut self.typing {
                    t.preedit.clear();
                    self.insert(&s);
                }
                None
            }
            Input::Preedit(s, caret) => {
                if let Some(t) = &mut self.typing {
                    t.pre_caret = caret.min(s.len());
                    t.preedit = s;
                }
                None
            }
        }
    }

    /// Undo one step of commitment. With nothing left to undo Esc leaves, and the right
    /// button goes back to choosing an area.
    fn back_out(&mut self, leave: bool) -> Option<Action> {
        if self.help {
            self.help = false;
        } else if self.sizing.is_some() {
            self.sizing = None;
        } else if self.ruler.is_some() {
            self.ruler = None;
            self.drag = Drag::None;
        } else if let Some(r) = &mut self.reading {
            // First the selection, then the text.
            if r.pick.take().is_none() {
                self.reading = None;
            }
            self.drag = Drag::None;
        } else if self.picking {
            self.picking = false;
        } else if self.typing.is_some() {
            self.stop_typing();
        } else if matches!(self.drag, Drag::None) && self.active.is_none() && self.tool.is_none() && self.talk_back(leave) {
            // Something of the translation was open.
        } else if !matches!(self.drag, Drag::None) {
            match self.drag {
                Drag::Draw { .. } => {
                    self.annots.pop();
                    self.undo.pop();
                }
                Drag::Region { more: true, .. } => self.sel = self.areas.pop().unwrap_or(self.sel),
                _ => {}
            }
            self.drag = Drag::None;
            if self.choosing {
                self.sel = self.target(self.pointer);
            }
        } else if self.active.is_some() {
            self.active = None;
        } else if self.tool.is_some() {
            self.tool = None;
        } else if self.styling {
            self.styling = false;
        } else if !self.annots.is_empty() && !self.undo.is_empty() && !self.leaving {
            // Drawings are work: they do not go at one touch.
            self.leaving = leave;
            self.toast = Some(
                if leave {
                    tr("再按一次 Esc 就放弃这张图", "Esc once more gives this picture up")
                } else {
                    tr("按 Esc 放弃这张图", "Esc gives this picture up")
                }
                .into(),
            );
        } else if leave || self.choosing || self.quick.is_some() || self.view.is_some() {
            return Some(Action::Close);
        } else if let Some(r) = self.areas.pop() {
            self.sel = r;
        } else {
            self.drop_talk();
            self.choosing = true;
            self.level = 0;
            self.sel = self.target(self.pointer);
        }
        None
    }

    /// The area between where the button went down and where the pointer is.
    fn region(&self, from: Point, p: Point, m: Mods) -> Rect {
        let lim = self.limits(from);
        let q = p_clamp(p, &lim);
        let (mut dx, mut dy) = (q.x - from.x, q.y - from.y);
        if m.shift {
            let d = dx.abs().max(dy.abs());
            (dx, dy) = (d * dx.signum(), d * dy.signum());
        }
        let other = if m.alt { pt(from.x - dx, from.y - dy) } else { from };
        Rect::from_corners(other, pt(from.x + dx, from.y + dy)).intersect(&lim)
    }

    fn on_move(&mut self, p: Point, m: Mods) {
        match self.drag.clone() {
            Drag::None => {
                if self.choosing {
                    self.sel = self.target(p);
                } else {
                    self.hover = self.button_at(p).map(|b| b.cmd);
                }
            }
            Drag::Press(from) => {
                let far = 3.0 * self.scale();
                if ((p.x - from.x).abs().max((p.y - from.y).abs())) as f32 > far {
                    self.drag = Drag::Region { from, r: Rect::EMPTY, held: None, more: false };
                    self.on_move(p, m);
                }
            }
            Drag::Region { from, r, held: Some(last), more } => {
                // Moved as it is, as far as the screen goes.
                let d = pt(p.x - last.x, p.y - last.y);
                let to = r.offset(d.x, d.y).clamp_into(&self.limits(r.center()));
                let from = from + pt(to.x - r.x, to.y - r.y);
                self.sel = to;
                self.drag = Drag::Region { from, r: to, held: Some(p), more };
            }
            Drag::Region { from, held, more, .. } => {
                // The next area takes Shift to begin with: it says nothing about its shape.
                let m = if more { Mods { shift: false, ..m } } else { m };
                let r = self.region(from, p, m);
                self.sel = r;
                self.drag = Drag::Region { from, r, held, more };
            }
            Drag::SelMove { grab, start } => {
                let lim = self.limits(start.center());
                self.sel = start.offset(p.x - grab.x, p.y - grab.y).clamp_into(&lim);
            }
            Drag::SelEdge { side, start } => {
                let lim = self.limits(start.center());
                self.sel = pull_box(start, side, p_clamp(p, &lim), m.shift).intersect(&lim);
                self.out = None;
            }
            Drag::Draw { from } => self.draw_to(from, p, m),
            Drag::Move { last, moved, glass } => {
                if let Some(i) = self.active {
                    if !moved {
                        self.remember();
                    }
                    let (dx, dy) = ((p.x - last.x) as f32, (p.y - last.y) as f32);
                    let a = Rc::make_mut(&mut self.annots[i]);
                    if glass {
                        a.shift_glass(dx, dy)
                    } else {
                        a.shift(dx, dy)
                    }
                    self.drag = Drag::Move { last: p, moved: true, glass };
                }
            }
            Drag::Pull { grip, start } => {
                if let Some(i) = self.active {
                    Rc::make_mut(&mut self.annots[i]).pull(grip, start, p, m.shift);
                }
            }
            Drag::Words { from } => {
                if let Some(r) = &mut self.reading {
                    r.pick = r.page.spot(p).map(|to| (from, to));
                }
            }
            Drag::Measure(from) => self.ruler = Some(Some((from, p))),
        }
    }

    fn on_press(&mut self, p: Point, clicks: u8, m: Mods) -> Option<Action> {
        if self.help {
            self.help = false;
            return None;
        }
        self.sizing = None;
        if self.ruler.is_some() {
            self.ruler = Some(None);
            self.drag = Drag::Measure(p);
            return None;
        }
        if self.choosing {
            self.drag = Drag::Press(p);
            return None;
        }
        if let Some(b) = self.button_at(p) {
            return if b.off { None } else { self.exec(b.cmd) };
        }
        if self.talk_press(p) {
            return None;
        }
        // The bars themselves swallow clicks that miss a button.
        if self.bars().iter().any(|r| r.contains(p)) {
            return None;
        }
        if self.picking {
            self.picking = false;
            let c = self.base_clamped(p);
            return self.exec(Cmd::Color(c));
        }
        if let Some(r) = &mut self.reading {
            if r.press(p, clicks, m.shift) {
                self.drag = Drag::Words { from: r.pick.map_or((0, 0), |p| p.0) };
            } else if r.pick.take().is_none() {
                self.reading = None;
            }
            return None;
        }
        if self.shows_tools() && self.label().1.contains(p) {
            self.sizing = Some(String::new());
            return None;
        }
        // One more area, started anywhere outside the ones there are.
        if m.shift && self.view.is_none() && self.tool.is_none() && self.area_at(p).is_none() {
            self.active = None;
            self.areas.push(self.sel);
            self.sel = Rect::EMPTY;
            self.drag = Drag::Region { from: p, r: Rect::EMPTY, held: None, more: true };
            return None;
        }
        let slack = 4.0 * self.scale();
        // An annotation in hand comes first, then others, topmost first.
        let order = self.active.into_iter().chain((0..self.annots.len()).rev());
        let mut grabbed = None;
        for i in order {
            let sel = self.active == Some(i);
            let same_tool = self.tool.is_none() || sel || self.tool == Some(Tool::of(&self.annots[i].kind));
            // While drawing, only things of the same sort get in the way.
            if same_tool && let Some(g) = self.annots[i].hit(p, slack, sel, &self.fonts) {
                grabbed = Some((i, g));
                break;
            }
        }
        if let Some(t) = &self.typing {
            if grabbed.map(|g| g.0) == Some(t.index) {
                self.place_caret(p);
                return None;
            }
            let left = t.index;
            let removed = self.stop_typing();
            // Indices above a discarded empty text move down by one.
            if let Some((i, _)) = &mut grabbed
                && removed
                && *i > left
            {
                *i -= 1;
            }
            grabbed?;
        }
        if let Some((i, g)) = grabbed {
            self.active = Some(i);
            self.adopt_style(i);
            let is_text = matches!(self.annots[i].kind, Kind::Text { .. });
            if is_text && (clicks >= 2 || self.tool == Some(Tool::Text)) {
                self.start_typing(i, false);
                self.place_caret(p);
                return None;
            }
            self.drag = match g {
                Grip::Move | Grip::Glass => Drag::Move { last: p, moved: false, glass: g == Grip::Glass },
                _ => {
                    self.remember();
                    Drag::Pull { grip: g, start: self.annots[i].box_of() }
                }
            };
            return None;
        }
        if let Some(side) = self.sel_side(p) {
            self.active = None;
            self.drag = Drag::SelEdge { side, start: self.sel };
            return None;
        }
        if let Some(i) = self.areas.iter().position(|a| a.contains(p) && !self.sel.contains(p)) {
            // The bars follow to the area in use.
            let a = self.areas.remove(i);
            self.areas.push(std::mem::replace(&mut self.sel, a));
            if self.tool.is_none() {
                self.active = None;
                return None;
            }
        }
        match self.tool {
            Some(t) if self.sel.contains(p) => {
                self.active = None;
                self.begin(t, p, m);
                None
            }
            None if self.sel.contains(p) => {
                self.active = None;
                if let Some(i) = self.talk_at(p) {
                    self.talk_pick(i);
                    return None;
                }
                if clicks >= 2 {
                    return Some(Action::Copy);
                }
                self.drag = Drag::SelMove { grab: p, start: self.sel };
                None
            }
            _ => {
                self.active = None;
                None
            }
        }
    }

    fn on_release(&mut self, p: Point, m: Mods) -> Option<Action> {
        let drag = std::mem::replace(&mut self.drag, Drag::None);
        match drag {
            Drag::Press(at) => {
                self.picked = self.target(at);
                return self.choose(self.picked);
            }
            Drag::Region { r, more: false, .. } if r.w > 1 && r.h > 1 => return self.choose(r),
            Drag::Region { more: false, .. } => {
                self.sel = self.target(p);
                self.picked = self.sel;
            }
            Drag::Region { r, .. } if r.w < 4 || r.h < 4 => self.sel = self.areas.pop().unwrap_or(self.sel),
            Drag::Measure(from) => {
                let click = (p.x - from.x).abs().max((p.y - from.y).abs()) < 3;
                self.ruler = Some((!click).then_some((from, p)));
                if click {
                    // A click takes the numbers along.
                    let (_, g) = self.gaps(p);
                    return Some(Action::CopyText(format!("{} × {}", g.w, g.h), false));
                }
            }
            Drag::Words { .. } => {
                if let Some(r) = &mut self.reading {
                    r.pick = r.pick.filter(|p| p.0 != p.1);
                }
            }
            Drag::Draw { from } => {
                self.draw_to(from, p, m);
                let i = self.annots.len() - 1;
                let a = Rc::make_mut(&mut self.annots[i]);
                let radius = a.size / 2.0;
                let brush = a.size * 1.4;
                match &mut a.kind {
                    Kind::Pen { stroke } | Kind::Marker { stroke } => Rc::make_mut(stroke).finish(fp(p), radius),
                    Kind::HideBrush { stroke, .. } => Rc::make_mut(stroke).finish(fp(p), brush),
                    _ => {}
                }
                a.touch();
                let straight = matches!(a.kind, Kind::Marker { .. }) && self.prefs.snap && !m.shift;
                if straight {
                    self.snap_marker(i);
                }
                if self.annots[i].is_tiny() {
                    self.annots.pop();
                    self.undo.pop();
                } else if !matches!(self.annots[i].kind, Kind::Pen { .. } | Kind::Marker { .. } | Kind::HideBrush { .. }) {
                    self.active = Some(i);
                }
            }
            _ => {}
        }
        self.hover = self.button_at(p).map(|b| b.cmd);
        None
    }

    /// Lay a marker stroke along the row of text it was meant for.
    fn snap_marker(&mut self, i: usize) {
        let a = &self.annots[i];
        let Kind::Marker { stroke } = &a.kind else { return };
        let (b, size) = (stroke.mask.r.grow(-(a.size / 2.0) as i32 - 1), a.size);
        if (b.h as f32) > size * 0.8 || (b.w as f32) < size * 1.5 {
            return;
        }
        // How much each pixel row changes from left to right: nothing between lines of text.
        let reach = (size * 1.3) as i32;
        let (x0, x1, mid) = (b.x, b.right(), b.center().y);
        let busy = |y: i32| {
            let mut last = luma(self.base_clamped(pt(x0, y)));
            let mut n = 0;
            for x in x0 + 1..x1 {
                let l = luma(self.base_clamped(pt(x, y)));
                n += (l.abs_diff(last) > 28) as i32;
                last = l;
            }
            n * 60 > x1 - x0
        };
        let Some(y) = (0..reach).flat_map(|d| [mid + d, mid - d]).find(|y| busy(*y)) else { return };
        // Dots and accents stand a little apart from their letters.
        let run = |step: i32| {
            let (mut end, mut quiet, mut y) = (y, 0, y);
            while quiet <= (size / 9.0) as i32 + 1 && (y - mid).abs() < reach * 2 {
                y += step;
                if busy(y) {
                    (end, quiet) = (y, 0);
                } else {
                    quiet += 1;
                }
            }
            end
        };
        let (top, bottom) = (run(-1), run(1) + 1);
        let h = (bottom - top) as f32;
        if h < size * 0.3 || h > size * 1.9 {
            return;
        }
        let (r, y) = (h * 0.62, (top + bottom) as f32 / 2.0);
        let stroke = Stroke::straight((x0 as f32, y), (x1 as f32, y), r);
        let a = Rc::make_mut(&mut self.annots[i]);
        a.kind = Kind::Marker { stroke: Rc::new(stroke) };
        a.size = r * 2.0;
        a.touch();
    }

    fn scroll(&mut self, steps: f32, m: Mods) {
        let d = (-steps * 110.0 * self.scale()) as i32;
        if m.shift { self.pan(d, 0) } else { self.pan(0, d) }
    }

    fn on_wheel(&mut self, p: Point, steps: f32, m: Mods) {
        if self.choosing {
            let n = self.offers(p).len();
            let l = self.level.min(n - 1) as i32 + if steps > 0.0 { 1 } else { -1 };
            self.level = l.clamp(0, n as i32 - 1) as usize;
            self.sel = self.target(p);
            return;
        }
        if self.view.is_some() && !m.ctrl {
            return self.scroll(steps, m);
        }
        if self.styling {
            let pad = self.look.pad as i32 + if steps > 0.0 { 4 } else { -4 };
            self.exec(Cmd::Pad(pad.clamp(0, 160) as u8));
            return;
        }
        let tool = self.active.map(|i| Tool::of(&self.annots[i].kind)).or(self.tool);
        if let Some(t) = tool
            && let Some(s) = t.sizes()
        {
            let now = self.prefs.sizes[t as usize];
            let step = (now * 0.1).max(1.0).round();
            let v = (now + step * steps.signum()).clamp(s[0] * 0.5, s[2] * 4.0).round();
            self.exec(Cmd::Size(v));
        }
    }

    fn on_key(&mut self, k: Key, m: Mods) -> Option<Action> {
        if self.typing.is_some() {
            return self.type_key(k, m);
        }
        if self.sizing.is_some() {
            return self.size_key(k, m);
        }
        if self.ruler.is_some() && !matches!(k, Key::Esc | Key::Char('m') | Key::Left | Key::Right | Key::Up | Key::Down | Key::F(1)) {
            return None;
        }
        if m.ctrl {
            return match k {
                Key::Char('c') if self.reading.is_some() => self.exec(Cmd::ReadAll),
                Key::Char('c') if self.talk_picked() => self.exec(Cmd::OneCopy),
                Key::Char('a') if self.reading.is_some() => {
                    let r = self.reading.as_mut()?;
                    r.pick = Some(r.page.all());
                    None
                }
                Key::Char('v') if self.view.is_some() => Some(Action::PasteImage),
                Key::Char('c') if !self.choosing => Some(Action::Copy),
                Key::Char('s') if !self.choosing => Some(if m.shift { Action::SaveAs } else { Action::Save }),
                Key::Char('z') => self.exec(if m.shift { Cmd::Redo } else { Cmd::Undo }),
                Key::Char('y') => self.exec(Cmd::Redo),
                Key::Char('t') if !self.choosing => Some(Action::Pin),
                Key::Char('l') if !self.choosing && self.view.is_none() => Some(Action::Scroll),
                Key::Char('e') if !self.choosing => Some(Action::Ocr),
                Key::Char('a') => {
                    let r = self.shot_at(self.pointer).rect;
                    self.choose(r)
                }
                Key::Left | Key::Right | Key::Up | Key::Down if !self.choosing => {
                    // Grow by one pixel on that side.
                    let r = self.sel;
                    let g = match k {
                        Key::Left => Rect::from_edges(r.x - 1, r.y, r.right(), r.bottom()),
                        Key::Right => Rect::from_edges(r.x, r.y, r.right() + 1, r.bottom()),
                        Key::Up => Rect::from_edges(r.x, r.y - 1, r.right(), r.bottom()),
                        _ => Rect::from_edges(r.x, r.y, r.right(), r.bottom() + 1),
                    };
                    self.sel = g.intersect(&self.limits(r.center()));
                    None
                }
                _ => None,
            };
        }
        match k {
            Key::Esc => self.back_out(true),
            Key::Enter if self.reading.is_some() => self.exec(Cmd::ReadAll),
            Key::Space if matches!(self.drag, Drag::Region { .. }) => {
                // The key repeats while it is held.
                if let Drag::Region { held: held @ None, .. } = &mut self.drag {
                    *held = Some(self.pointer);
                }
                None
            }
            Key::Char('m') => {
                self.ruler = if self.ruler.is_some() { None } else { Some(None) };
                self.drag = Drag::None;
                self.stop_typing();
                if self.ruler.is_some() {
                    self.toast = Some(
                        tr(
                            "量尺：线到两边的边缘为止，也可以拖着量。再按 M 收起",
                            "Ruler: lines end at the next edge, or drag to measure. M again puts it away",
                        )
                        .into(),
                    );
                }
                None
            }
            Key::Alt => {
                self.peek(true);
                None
            }
            Key::Char(c @ ('o' | 'l' | 'v' | 't')) if self.choosing => {
                let (act, text) = match c {
                    'o' => (Action::Ocr, tr("框住要识别的文字", "Choose the text to read")),
                    't' => (Action::Translate, tr("框住要翻译的区域", "Choose the part to translate")),
                    'l' => (Action::Scroll, tr("框住要滚动的区域", "Choose the part that scrolls")),
                    _ => (Action::Record, tr("框住要录的区域", "Choose the part to record")),
                };
                self.quick = (self.quick.as_ref() != Some(&act)).then_some(act);
                self.toast = self.quick.is_some().then(|| text.into());
                None
            }
            Key::Enter | Key::Space if self.choosing => {
                let r = self.target(self.pointer);
                self.choose(r)
            }
            Key::Enter => Some(Action::Copy),
            Key::F(1) => {
                self.help = !self.help;
                None
            }
            Key::F(3) if !self.choosing => Some(Action::Pin),
            Key::Tab if self.choosing => {
                self.prefs.window_only ^= true;
                self.level = 0;
                self.sel = self.target(self.pointer);
                self.toast = Some(
                    if self.prefs.window_only {
                        tr("只选窗口", "Windows only")
                    } else {
                        tr("窗口和里面的区块都能选", "Windows and what's inside")
                    }
                    .into(),
                );
                None
            }
            Key::Shift if self.choosing => {
                self.prefs.format = (self.prefs.format + 1) % 4;
                None
            }
            Key::Char('c') if self.choosing => Some(Action::CopyText(self.color_text(self.pointer), true)),
            Key::Char('r') if self.choosing => {
                let r = self.last_area?.intersect(&self.desk);
                if r.is_empty() { None } else { self.choose(r) }
            }
            Key::Char('f') if self.choosing => {
                let r = self.shot_at(self.pointer).rect;
                self.choose(r)
            }
            Key::Delete | Key::Back => self.exec(Cmd::Delete),
            Key::Home | Key::End | Key::PageUp | Key::PageDown if self.view.is_some() => {
                let h = self.view.map_or(0, |v| v.h) * 9 / 10;
                self.pan(
                    0,
                    match k {
                        Key::Home => -1_000_000,
                        Key::End => 1_000_000,
                        Key::PageUp => -h,
                        _ => h,
                    },
                );
                None
            }
            Key::Char(d @ '0'..='9') if !self.choosing => self.exec(Cmd::Tool(TOOLS[(d as usize - '0' as usize + 9) % 10])),
            // The same letters as with Ctrl: nobody is typing here.
            Key::Char(c) if !self.choosing && self.quick.is_none() => match c {
                'c' if self.reading.is_some() => self.exec(Cmd::ReadAll),
                'c' if self.talk_picked() => self.exec(Cmd::OneCopy),
                'c' => Some(Action::Copy),
                's' => Some(Action::Save),
                'p' => Some(Action::Pin),
                'o' => Some(Action::Ocr),
                't' => self.exec(Cmd::Translate),
                'l' if self.view.is_none() => Some(Action::Scroll),
                'v' if self.view.is_none() => Some(Action::Record),
                'f' => self.exec(Cmd::NextLook),
                'a' => self.exec(Cmd::Cover),
                'd' => {
                    self.sizing = Some(String::new());
                    None
                }
                _ => None,
            },
            Key::Left | Key::Right | Key::Up | Key::Down => {
                let (dx, dy) = match k {
                    Key::Left => (-1, 0),
                    Key::Right => (1, 0),
                    Key::Up => (0, -1),
                    _ => (0, 1),
                };
                if self.choosing {
                    let n = if m.shift { 10 } else { 1 };
                    let p = p_clamp(self.pointer + pt(dx * n, dy * n), &self.desk);
                    self.pointer = p;
                    self.on_move(p, Mods::default());
                    return Some(Action::Warp(p));
                }
                if let Some(i) = self.active {
                    self.remember();
                    Rc::make_mut(&mut self.annots[i]).shift(dx as f32, dy as f32);
                } else if m.shift {
                    // Shrink by one pixel from the far side.
                    let r = self.sel;
                    self.sel = rect(r.x, r.y, (r.w - dx.abs()).max(1), (r.h - dy.abs()).max(1));
                } else {
                    let lim = self.limits(self.sel.center());
                    self.sel = self.sel.offset(dx, dy).clamp_into(&lim);
                }
                None
            }
            _ => None,
        }
    }

    /// Press a button from outside (command line, tests).
    pub fn run(&mut self, c: Cmd) -> Option<Action> {
        let a = self.exec(c);
        self.refresh();
        a
    }

    fn exec(&mut self, c: Cmd) -> Option<Action> {
        match c {
            Cmd::Tool(t) => {
                self.stop_typing();
                self.tool = if self.tool == Some(t) { None } else { Some(t) };
                self.active = None;
                self.picking = false;
                self.reading = None;
            }
            Cmd::Undo | Cmd::Redo => {
                self.stop_typing();
                let (from, to) = if c == Cmd::Undo { (&mut self.undo, &mut self.redo) } else { (&mut self.redo, &mut self.undo) };
                if let Some(state) = from.pop() {
                    to.push(std::mem::replace(&mut self.annots, state));
                }
                self.active = None;
            }
            Cmd::Scroll => return Some(Action::Scroll),
            Cmd::Record => return Some(Action::Record),
            Cmd::Ocr => return Some(Action::Ocr),
            Cmd::TalkSettings => return Some(Action::TalkSettings),
            Cmd::Translate | Cmd::View(_) | Cmd::Tongues | Cmd::To(_) | Cmd::TalkAgain | Cmd::TalkCopy => return self.talk_cmd(c),
            Cmd::OneCopy | Cmd::OneOld | Cmd::OneEdit | Cmd::OneBack | Cmd::OneWord => return self.talk_cmd(c),
            Cmd::Pin => return Some(Action::Pin),
            Cmd::Save => return Some(Action::Save),
            Cmd::Close => return Some(Action::Close),
            Cmd::Done => return Some(Action::Copy),
            Cmd::Looks => {
                self.stop_typing();
                self.styling ^= true;
                self.tool = None;
                self.active = None;
                self.reading = None;
            }
            Cmd::Dress(d) => {
                self.look.dress = d;
                return self.wants_paper();
            }
            Cmd::Ground(g) => {
                // Pressed again: another picture.
                let again = self.look.ground == g && g == Ground::Picture;
                self.look.ground = g;
                self.look.dress = Dress::Back;
                self.paper = None;
                return if again { Some(Action::Paper(true)) } else { self.wants_paper() };
            }
            Cmd::Pad(v) => self.look.pad = v,
            Cmd::Ratio => self.look.ratio = (self.look.ratio + 1) % RATIOS.len() as u8,
            Cmd::NextLook => {
                let own = |dress| Look { dress, ..self.look.clone() };
                let mut all = vec![
                    (tr("原图", "As it is").to_string(), own(Dress::Plain)),
                    (tr("圆角和阴影", "Round corners and shadow").to_string(), own(Dress::Clear)),
                    (tr("背景", "Backdrop").to_string(), own(Dress::Back)),
                ];
                all.extend(self.looks.iter().cloned());
                // A saved look is another one only where it differs.
                let now = all.iter().rposition(|l| l.1 == self.look).unwrap_or(0);
                let (name, look) = all.swap_remove((now + 1) % all.len());
                let same = self.look.ground == look.ground && self.look.picture == look.picture;
                self.look = look;
                self.toast = Some(name);
                if !same {
                    self.paper = None;
                }
                return self.wants_paper();
            }
            Cmd::Turn => self.turn(false),
            Cmd::Flip => self.turn(true),
            Cmd::Cover => return Some(Action::Cover),
            Cmd::Snap => self.prefs.snap ^= true,
            Cmd::Pick => self.picking ^= true,
            Cmd::Delete => {
                if let Some(i) = self.active.take() {
                    self.remember();
                    self.annots.remove(i);
                    self.renumber();
                }
            }
            Cmd::Size(v) => {
                if let Some(t) = self.current_tool() {
                    self.prefs.sizes[t as usize] = v;
                    let px = self.px_size(t);
                    self.restyle(|a| a.set_size(px));
                }
            }
            Cmd::Color(c) => {
                if let Some(t) = self.current_tool() {
                    self.prefs.colors[t.palette()] = c | 0xFF000000;
                }
                self.restyle(|a| a.color = c | 0xFF000000);
            }
            Cmd::Fill(v) => {
                self.prefs.filled = v;
                self.restyle(|a| {
                    if let Kind::Rect { filled, .. } | Kind::Ellipse { filled, .. } = &mut a.kind {
                        *filled = v;
                    }
                });
            }
            Cmd::Line(v) => {
                self.prefs.line = v;
                self.restyle(|a| {
                    if let Kind::Arrow { head, bend, .. } = &mut a.kind {
                        *head = v != 2;
                        *bend = if v == 1 { BEND } else { 0.0 };
                    }
                });
            }
            Cmd::How(v) => {
                self.prefs.how = v;
                self.restyle(|a| {
                    if let Kind::Hide { how, .. } | Kind::HideBrush { how, .. } = &mut a.kind {
                        *how = v;
                    }
                });
            }
            Cmd::Brush(v) => {
                self.prefs.brush = v;
                self.active = None;
            }
            Cmd::Text(v) => {
                self.prefs.look = v;
                self.restyle(|a| {
                    if let Kind::Text { look, .. } = &mut a.kind {
                        *look = v;
                    }
                });
            }
            Cmd::ReadAll => {
                let r = self.reading.as_ref()?;
                return Some(Action::CopyText(r.text(self.prefs.rows == RowsAs::Shaped), true));
            }
            Cmd::ReadShape(v) => {
                self.prefs.rows = if v { RowsAs::Shaped } else { RowsAs::Seen };
                let r = self.reading.as_ref()?;
                return Some(Action::CopyText(r.text(v), false));
            }
            Cmd::Code(i) => return self.reading.as_ref()?.codes.get(i).map(|l| Action::CopyText(l.1.clone(), false)),
            Cmd::Open(i) => return self.reading.as_ref()?.codes.get(i).map(|l| Action::OpenLink(l.1.clone())),
            Cmd::ReadClose => self.reading = None,
        }
        None
    }

    /// The backdrop is a picture that has not been loaded yet.
    fn wants_paper(&self) -> Option<Action> {
        let needs = self.look.dress == Dress::Back && matches!(self.look.ground, Ground::Wallpaper | Ground::Picture);
        (needs && self.paper.is_none()).then_some(Action::Paper(false))
    }

    /// Ask for what the remembered look needs, once at the start.
    pub fn needs(&self) -> Option<Action> {
        self.wants_paper()
    }

    pub fn set_paper(&mut self, p: Option<Rc<Paper>>) {
        if p.is_none() {
            self.look.ground = Ground::Auto;
        }
        self.paper = p;
        self.damage.add(self.desk);
        self.refresh();
    }

    // ---- exact sizes ------------------------------------------------------------

    fn size_key(&mut self, k: Key, m: Mods) -> Option<Action> {
        let t = self.sizing.as_mut()?;
        match k {
            Key::Char('x' | '*' | ',') | Key::Space if !t.is_empty() && !t.contains('×') => t.push('×'),
            Key::Char('8') if m.shift && !t.is_empty() && !t.contains('×') => t.push('×'),
            Key::Char(c @ '0'..='9') if t.len() < 11 => t.push(c),
            Key::Back => {
                t.pop();
            }
            Key::Enter => {
                let text = self.sizing.take()?;
                let mut n = text.split('×').map(|v| v.parse::<i32>().ok().filter(|v| (1..=30_000).contains(v)));
                let (w, h) = (n.next().flatten(), n.next().flatten());
                let now = self.out.unwrap_or((self.sel.w, self.sel.h));
                // One number keeps the shape.
                let to = match (w, h) {
                    (Some(w), Some(h)) => (w, h),
                    (Some(w), None) => (w, (w as i64 * now.1 as i64 / now.0.max(1) as i64).max(1) as i32),
                    _ => return None,
                };
                if self.view.is_some() {
                    self.out = (to != (self.sel.w, self.sel.h)).then_some(to);
                } else {
                    let lim = self.limits(self.sel.center());
                    self.sel = rect(self.sel.x, self.sel.y, to.0.min(lim.w), to.1.min(lim.h)).clamp_into(&lim);
                }
            }
            Key::Esc => self.sizing = None,
            Key::Shift => {}
            _ => {
                // Anything else ends the typing and means itself.
                self.sizing = None;
                return self.on_key(k, m);
            }
        }
        None
    }

    // ---- measuring ----------------------------------------------------------------

    /// How far the colour under `p` reaches to all four sides.
    fn gaps(&self, p: Point) -> (Point, Rect) {
        let shot = self.shot_at(p).rect;
        let seen = self.screen_at(p).intersect(&shot);
        let screen = if seen.is_empty() { shot } else { seen };
        let p = p_clamp(p, &screen);
        let c = self.base_clamped(p);
        let same = |x: i32, y: i32| {
            let o = self.base_clamped(pt(x, y));
            [16, 8, 0].iter().all(|s| ((c >> s & 255) as i32 - (o >> s & 255) as i32).abs() <= 10)
        };
        let l = (screen.x..p.x).rev().find(|x| !same(*x, p.y)).map_or(screen.x, |x| x + 1);
        let r = (p.x + 1..screen.right()).find(|x| !same(*x, p.y)).unwrap_or(screen.right());
        let t = (screen.y..p.y).rev().find(|y| !same(p.x, *y)).map_or(screen.y, |y| y + 1);
        let b = (p.y + 1..screen.bottom()).find(|y| !same(p.x, *y)).unwrap_or(screen.bottom());
        (p, Rect::from_edges(l, t, r, b))
    }

    // ---- annotations ----------------------------------------------------------

    fn remember(&mut self) {
        self.undo.push(self.annots.clone());
        self.redo.clear();
        if self.undo.len() > 200 {
            self.undo.remove(0);
        }
    }

    fn current_tool(&self) -> Option<Tool> {
        self.typing.as_ref().map(|_| Tool::Text).or(self.active.map(|i| Tool::of(&self.annots[i].kind))).or(self.tool)
    }

    fn px_size(&self, t: Tool) -> f32 {
        if t == Tool::Glass {
            return self.prefs.sizes[t as usize];
        }
        (self.prefs.sizes[t as usize] * self.scale()).max(1.0)
    }

    fn restyle(&mut self, f: impl FnOnce(&mut Annot)) {
        let index = self.typing.as_ref().map(|t| t.index).or(self.active);
        if let Some(i) = index {
            if self.typing.is_none() {
                self.remember();
            }
            let a = Rc::make_mut(&mut self.annots[i]);
            f(a);
            a.touch();
        }
    }

    /// Show the picked-up annotation's own style in the property bar.
    fn adopt_style(&mut self, i: usize) {
        let s = self.scale();
        let a = &self.annots[i];
        let t = Tool::of(&a.kind);
        self.prefs.colors[t.palette()] = a.color;
        if t.sizes().is_some() {
            self.prefs.sizes[t as usize] = if t == Tool::Glass { a.size } else { (a.size / s).round() };
        }
        match &a.kind {
            Kind::Rect { filled, .. } | Kind::Ellipse { filled, .. } => self.prefs.filled = *filled,
            Kind::Arrow { head, bend, .. } => self.prefs.line = if !head { 2 } else { (*bend != 0.0) as u8 },
            Kind::Hide { how, .. } | Kind::HideBrush { how, .. } => self.prefs.how = *how,
            Kind::Text { look, .. } => self.prefs.look = *look,
            _ => {}
        }
    }

    fn renumber(&mut self) {
        let mut n = 0;
        for a in &mut self.annots {
            if let Kind::Number { n: old, .. } = &a.kind {
                n += 1;
                if *old != n {
                    let a = Rc::make_mut(a);
                    if let Kind::Number { n: v, .. } = &mut a.kind {
                        *v = n;
                    }
                    a.touch();
                }
            }
        }
    }

    fn begin(&mut self, t: Tool, p: Point, m: Mods) {
        let size = self.px_size(t);
        let q = fp(p);
        let pr = &self.prefs;
        let kind = match t {
            Tool::Rect => Kind::Rect { a: q, b: q, filled: pr.filled },
            Tool::Ellipse => Kind::Ellipse { a: q, b: q, filled: pr.filled },
            Tool::Arrow => Kind::Arrow { a: q, b: q, bend: if pr.line == 1 { BEND } else { 0.0 }, head: pr.line != 2 },
            Tool::Glass => Kind::Glass { a: q, b: q, at: q },
            Tool::Spotlight => Kind::Spotlight { a: q, b: q },
            Tool::Hide if !pr.brush => Kind::Hide { a: q, b: q, how: pr.how },
            Tool::Pen | Tool::Marker | Tool::Hide => {
                let mut stroke = Stroke::default();
                stroke.add(q, if t == Tool::Hide { size * 1.4 } else { size / 2.0 });
                let stroke = Rc::new(stroke);
                match t {
                    Tool::Pen => Kind::Pen { stroke },
                    Tool::Marker => Kind::Marker { stroke },
                    _ => Kind::HideBrush { stroke, how: pr.how },
                }
            }
            Tool::Number => {
                let n = 1 + self.annots.iter().filter(|a| matches!(a.kind, Kind::Number { .. })).count() as u32;
                Kind::Number { at: q, n, tip: None }
            }
            Tool::Text => {
                let lh = self.fonts.metrics(size).1;
                let at = (q.0, (q.1 - lh / 2.0).round());
                self.remember();
                self.annots.push(Rc::new(Annot::new(Kind::Text { at, text: String::new(), look: self.prefs.look }, self.prefs.colors[0], size)));
                self.start_typing(self.annots.len() - 1, true);
                return;
            }
        };
        let _ = m;
        self.remember();
        self.annots.push(Rc::new(Annot::new(kind, self.prefs.colors[t.palette()], size)));
        self.drag = Drag::Draw { from: q };
    }

    fn draw_to(&mut self, from: P, p: Point, m: Mods) {
        let sel = self.area_at(pt(from.0 as i32, from.1 as i32)).unwrap_or(self.sel);
        let Some(a) = self.annots.last_mut() else {
            return;
        };
        let a = Rc::make_mut(a);
        let q = fp(p);
        let radius = a.size / 2.0;
        match &mut a.kind {
            Kind::Rect { b, .. } | Kind::Ellipse { b, .. } | Kind::Hide { b, .. } | Kind::Spotlight { b, .. } => {
                let q = fp(p_clamp(p, &sel));
                *b = if m.shift { snap_square(from, q) } else { q };
            }
            Kind::Glass { b, .. } => {
                *b = fp(p_clamp(p, &sel));
                return a.place_glass(sel);
            }
            Kind::Arrow { b, .. } => *b = if m.shift { snap_angle(from, q) } else { q },
            Kind::Number { at, tip, n: _ } => {
                let far = (q.0 - at.0).hypot(q.1 - at.1) > a.size * 1.3;
                *tip = far.then_some(q);
            }
            Kind::Pen { stroke } | Kind::Marker { stroke } if m.shift => {
                let to = snap_angle(from, q);
                *stroke = Rc::new(Stroke::straight(from, to, radius));
            }
            Kind::Pen { stroke } | Kind::Marker { stroke } => {
                let r = Rc::make_mut(stroke).add(q, radius);
                // Only the new piece needs repainting, not the whole stroke.
                self.damage.add(r);
                return;
            }
            Kind::HideBrush { stroke, .. } => {
                Rc::make_mut(stroke).add(q, a.size * 1.4);
            }
            Kind::Text { .. } => {}
        }
        a.touch();
    }

    // ---- typing ------------------------------------------------------------------

    fn start_typing(&mut self, i: usize, fresh: bool) {
        if !fresh {
            self.remember();
        }
        let len = self.typed(i).len();
        self.active = Some(i);
        self.typing = Some(Typing { index: i, caret: len, preedit: String::new(), pre_caret: 0, fresh });
    }

    fn typed(&self, i: usize) -> &str {
        match &self.annots[i].kind {
            Kind::Text { text, .. } => text,
            _ => "",
        }
    }

    /// Returns true when an empty text was thrown away.
    fn stop_typing(&mut self) -> bool {
        let Some(t) = self.typing.take() else {
            return false;
        };
        self.active = None;
        if self.typed(t.index).trim().is_empty() {
            self.annots.remove(t.index);
            if t.fresh {
                self.undo.pop();
            }
            return true;
        }
        false
    }

    fn insert(&mut self, s: &str) {
        let s: String = s.chars().filter(|c| *c == '\n' || !c.is_control()).collect();
        let Some(t) = &mut self.typing else { return };
        let a = Rc::make_mut(&mut self.annots[t.index]);
        if let Kind::Text { text, .. } = &mut a.kind {
            text.insert_str(t.caret, &s);
            t.caret += s.len();
        }
        a.touch();
    }

    fn type_key(&mut self, k: Key, m: Mods) -> Option<Action> {
        let t = self.typing.as_mut()?;
        if !t.preedit.is_empty() {
            return None;
        }
        let (i, caret) = (t.index, t.caret);
        let text = self.typed(i).to_string();
        let before = text[..caret].char_indices().next_back().map_or(0, |c| c.0);
        let after = text[caret..].chars().next().map_or(caret, |c| caret + c.len_utf8());
        let mut cut = None;
        let mut to = caret;
        match k {
            Key::Esc => {
                self.stop_typing();
                return None;
            }
            Key::Enter if m.ctrl => {
                self.stop_typing();
                return None;
            }
            Key::Enter => {
                self.insert("\n");
                return None;
            }
            Key::Back => (cut, to) = (Some((before, caret)), before),
            Key::Delete => cut = Some((caret, after)),
            Key::Left => to = before,
            Key::Right => to = after,
            Key::Home | Key::End | Key::Up | Key::Down => {
                let lines = self.annots[i].text_lines(&self.fonts);
                let row = lines.iter().rposition(|l| l.start <= caret).unwrap_or(0);
                let l = &lines[row];
                let x = l.caret_x(caret);
                to = match k {
                    Key::Home => l.start,
                    Key::End => l.end,
                    Key::Up if row > 0 => lines[row - 1].byte_at(x),
                    Key::Down if row + 1 < lines.len() => lines[row + 1].byte_at(x),
                    _ => caret,
                };
            }
            Key::Char('v') if m.ctrl => return Some(Action::PasteText),
            // These finish the text first.
            Key::F(_) => {
                self.stop_typing();
                return self.on_key(k, m);
            }
            Key::Char('s' | 'c' | 't' | 'e' | 'l') if m.ctrl => {
                self.stop_typing();
                return self.on_key(k, m);
            }
            Key::Char('z') if m.ctrl => return self.exec(Cmd::Undo),
            _ => return None,
        }
        if let Some((a, b)) = cut
            && a != b
        {
            let an = Rc::make_mut(&mut self.annots[i]);
            if let Kind::Text { text, .. } = &mut an.kind {
                text.replace_range(a..b, "");
            }
            an.touch();
        }
        if let Some(t) = &mut self.typing {
            t.caret = to;
        }
        None
    }

    fn place_caret(&mut self, p: Point) {
        let Some(t) = &self.typing else { return };
        let a = &self.annots[t.index];
        let Kind::Text { at, .. } = &a.kind else {
            return;
        };
        let lines = a.text_lines(&self.fonts);
        let lh = self.fonts.metrics(a.size).1;
        let row = (((p.y as f32 - at.1) / lh) as i32).clamp(0, lines.len() as i32 - 1) as usize;
        let to = lines[row].byte_at(p.x as f32 - at.0);
        if let Some(t) = &mut self.typing {
            t.caret = to;
        }
    }

    /// The text being typed with the unfinished input-method part in place.
    fn typing_view(&self) -> Option<(Annot, usize)> {
        let t = self.typing.as_ref()?;
        let mut a = (*self.annots[t.index]).clone();
        if let Kind::Text { text, .. } = &mut a.kind {
            text.insert_str(t.caret, &t.preedit);
        }
        Some((a, t.caret + t.pre_caret))
    }

    /// Where the caret is, for the input method's candidate window.
    pub fn caret(&self) -> Option<Rect> {
        if self.talk_is_typing() {
            return self.talk_caret();
        }
        let (a, caret) = self.typing_view()?;
        let Kind::Text { at, .. } = &a.kind else {
            return None;
        };
        let lines = a.text_lines(&self.fonts);
        let lh = self.fonts.metrics(a.size).1 as i32;
        let row = lines.iter().rposition(|l| l.start <= caret).unwrap_or(0);
        let x = at.0 + lines[row].caret_x(caret);
        Some(rect(x.round() as i32, at.1 as i32 + row as i32 * lh, (a.size / 11.0).max(2.0) as i32, lh))
    }

    pub fn is_typing(&self) -> bool {
        self.typing.is_some() || self.talk_is_typing()
    }

    // ---- boards ------------------------------------------------------------------------

    /// Turn the picture to the right, or mirror it, with everything drawn on it.
    fn turn(&mut self, flip: bool) {
        let Some(v) = self.view else { return };
        self.stop_typing();
        self.talk = None;
        let old = self.shots[0].img.clone();
        let img = if flip { old.flip_h() } else { old.rotate_cw() };
        let (w, h) = (old.w as f32, old.h as f32);
        let f = move |p: P| if flip { (w - p.0, p.1) } else { (h - p.1, p.0) };
        for a in &mut self.annots {
            Rc::make_mut(a).map(f, &self.fonts);
        }
        let (a, b) = (f((self.sel.x as f32, self.sel.y as f32)), f((self.sel.right() as f32, self.sel.bottom() as f32)));
        let sel = Rect::from_edges(a.0.min(b.0) as i32, a.1.min(b.1) as i32, a.0.max(b.0) as i32, a.1.max(b.1) as i32);
        if !flip {
            self.out = self.out.map(|o| (o.1, o.0));
        }
        // Earlier states fit the picture as it was.
        self.undo.clear();
        self.redo.clear();
        self.put_on_board(img, v, sel);
    }

    /// Put another picture below this one.
    pub fn append(&mut self, more: &Image) {
        let Some(v) = self.view else { return };
        self.talk = None;
        let old = self.shots[0].img.clone();
        let w = old.w.max(more.w);
        let mut img = Image::filled(w, old.h + more.h, 0xFFFFFFFF);
        img.blit(&old, 0, 0);
        let mut c = Canvas::on(&mut img, pt(0, 0));
        c.blend(more, pt(0, old.h), 255);
        self.out = None;
        self.put_on_board(img, v, rect(0, 0, w, old.h + more.h));
        self.pan(0, more.h);
        self.refresh();
    }

    fn put_on_board(&mut self, img: Image, view: Rect, sel: Rect) {
        let scale = self.shots[0].scale;
        self.desk = board_desk(img.rect(), view, scale);
        self.shots = vec![Shot::new(img, pt(0, 0), scale)];
        self.view = Some(rect(view.x, view.y, view.w, view.h).clamp_into(&self.desk));
        self.sel = sel;
        self.active = None;
        self.reading = None;
        self.damage.add(self.desk);
    }

    /// Cover these places, as one step that can be undone.
    pub fn cover(&mut self, places: &[Rect]) {
        let n = places.len();
        if n == 0 {
            self.toast =
                Some(tr("没找到邮箱、电话、卡号这类内容，自己也看一眼", "Found no addresses, numbers or keys; look for yourself as well").into());
        } else {
            self.remember();
            let (size, color) = (self.px_size(Tool::Hide), self.prefs.colors[2]);
            for r in places {
                let (a, b) = (fp(pt(r.x, r.y)), fp(pt(r.right() - 1, r.bottom() - 1)));
                self.annots.push(Rc::new(Annot::new(Kind::Hide { a, b, how: self.prefs.how }, color, size)));
            }
            self.active = None;
            self.toast = Some(fill(tr("盖住了 {0} 处，发出去之前自己再看一遍", "Covered {0}. Look it over before you share it"), &[&n]));
        }
        self.refresh();
    }

    // ---- results from outside ------------------------------------------------------

    pub fn show_reading(&mut self, r: Reading) {
        self.toast = None;
        if r.is_empty() {
            self.toast = Some(tr("没认出文字", "No text found").into());
        } else {
            self.stop_typing();
            self.tool = None;
            self.active = None;
            self.styling = false;
            self.reading = Some(r);
        }
        self.refresh();
    }

    pub fn reading(&self) -> Option<&Reading> {
        self.reading.as_ref()
    }

    pub fn say(&mut self, s: impl Into<String>) {
        self.toast = Some(s.into());
        self.refresh();
    }
}

fn p_clamp(p: Point, r: &Rect) -> Point {
    pt(p.x.clamp(r.x, r.right() - 1), p.y.clamp(r.y, r.bottom() - 1))
}

fn sig(s: &str) -> u64 {
    s.bytes().fold(0xCBF29CE484222325, |h, b| (h ^ b as u64).wrapping_mul(0x100000001B3))
}

pub fn is_link(s: &str) -> bool {
    s.starts_with("https://") || s.starts_with("http://")
}

pub fn hex(c: Color) -> String {
    format!("#{:06X}", c & 0xFFFFFF)
}

/// The table a picture lies on, with room for the bars around it.
fn board_desk(pic: Rect, window: Rect, scale: f32) -> Rect {
    let m = (64.0 * scale) as i32;
    let (w, h) = ((pic.w + 2 * m).max(window.w), (pic.h + 3 * m).max(window.h));
    rect((pic.w - w) / 2, if h > window.h { -m } else { (pic.h - h) / 2 }, w, h)
}
