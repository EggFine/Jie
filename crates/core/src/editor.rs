//! The screenshot overlay: choosing an area, drawing on it, handing it over.
//!
//! Pure state machine. The platform layer feeds it [`Input`], repaints what
//! [`Editor::take_damage`] reports and carries out the [`Action`]s it returns.

use crate::annot::{Annot, Grip, Hide, Kind, P, Scene, Stroke, TextLook, box_grips, fp, pull_box, snap_angle, snap_square};
use crate::canvas::{Canvas, Color, Path, mix, with_alpha};
use crate::detect::{Edges, nearly};
use crate::geom::{Damage, Point, Rect, pt, rect};
use crate::image::Image;
use crate::input::{Action, Button, Cursor, Input, Key, Mods, Prefs, WinInfo};
use crate::text::Fonts;
use crate::ui::{self, CTRL, Icon, PIN, SWATCHES, icon, panel, panel_bounds, theme, tr};
use std::rc::Rc;
use std::sync::{Arc, OnceLock};

/// One monitor as it looked when the shutter closed.
#[derive(Clone)]
pub struct Shot {
    pub img: Arc<Image>,
    /// Where it sits on the desktop, in physical pixels.
    pub rect: Rect,
    pub scale: f32,
    edges: Arc<OnceLock<Edges>>,
}

impl Shot {
    pub fn new(img: Image, at: Point, scale: f32) -> Shot {
        let r = rect(at.x, at.y, img.w, img.h);
        Shot { img: Arc::new(img), rect: r, scale, edges: Arc::default() }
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

#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum Tool {
    Rect,
    Ellipse,
    Arrow,
    Pen,
    Marker,
    Text,
    Number,
    Hide,
    Spotlight,
}

const TOOLS: [Tool; 9] = [Tool::Rect, Tool::Ellipse, Tool::Arrow, Tool::Pen, Tool::Marker, Tool::Text, Tool::Number, Tool::Hide, Tool::Spotlight];

impl Tool {
    /// Which of the remembered colours it draws with.
    fn palette(self) -> usize {
        match self {
            Tool::Marker => 1,
            Tool::Hide => 2,
            _ => 0,
        }
    }

    fn icon(self) -> Icon {
        match self {
            Tool::Rect => Icon::Rect,
            Tool::Ellipse => Icon::Ellipse,
            Tool::Arrow => Icon::Arrow,
            Tool::Pen => Icon::Pen,
            Tool::Marker => Icon::Marker,
            Tool::Text => Icon::Text,
            Tool::Number => Icon::Number,
            Tool::Hide => Icon::Mosaic,
            Tool::Spotlight => Icon::Spotlight,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Tool::Rect => tr("矩形", "Box"),
            Tool::Ellipse => tr("椭圆", "Ellipse"),
            Tool::Arrow => tr("箭头和直线", "Arrow or line"),
            Tool::Pen => tr("画笔", "Pen"),
            Tool::Marker => tr("荧光笔", "Highlighter"),
            Tool::Text => tr("文字", "Text"),
            Tool::Number => tr("序号", "Numbers"),
            Tool::Hide => tr("打码", "Hide"),
            Tool::Spotlight => tr("聚光", "Spotlight"),
        }
    }

    /// Small, medium, large; in units of the interface scale.
    fn sizes(self) -> Option<[f32; 3]> {
        Some(match self {
            Tool::Rect | Tool::Ellipse | Tool::Arrow | Tool::Pen => [2.0, 4.0, 7.0],
            Tool::Marker => [14.0, 22.0, 34.0],
            Tool::Text => [16.0, 22.0, 34.0],
            Tool::Number => [11.0, 15.0, 21.0],
            Tool::Hide => [8.0, 13.0, 22.0],
            Tool::Spotlight => return None,
        })
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Cmd {
    Tool(Tool),
    Undo,
    Redo,
    Scroll,
    Ocr,
    Pin,
    Save,
    Close,
    Done,
    Backdrop,
    Size(f32),
    Color(Color),
    Pick,
    Fill(bool),
    Head(bool),
    How(Hide),
    Brush(bool),
    Look(TextLook),
    Delete,
    OcrAll,
    OcrLine(usize),
    OcrClose,
    OcrOpen(usize),
}

#[derive(Clone, Debug)]
struct Btn {
    r: Rect,
    cmd: Cmd,
    face: Face,
    on: bool,
    off: bool,
    tip: String,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Face {
    Icon(Icon),
    Swatch(Color),
    Dot(f32),
}

#[derive(Clone, Debug)]
enum Drag {
    None,
    /// Pressed while choosing; not yet clear whether it is a click.
    Press(Point),
    Region {
        from: Point,
        r: Rect,
    },
    /// Space held: the area being drawn moves as a whole.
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
    },
    Pull {
        grip: Grip,
        start: Rect,
    },
}

struct Typing {
    index: usize,
    caret: usize,
    preedit: String,
    pre_caret: usize,
    fresh: bool,
}

/// Recognised text shown over the picture.
pub struct Reading {
    pub lines: Vec<(Rect, String)>,
    /// How many of the first lines came from QR codes.
    pub codes: usize,
}

#[derive(Clone, Copy, PartialEq, Debug)]
struct Zone {
    key: u32,
    r: Rect,
    sig: u64,
}

/// Brightness left outside the chosen area, of 256.
const KEEP: u32 = 128;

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
    toast: Option<String>,
    help: bool,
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
            toast: None,
            help: false,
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
        let m = (64.0 * scale) as i32;
        let (w, h) = ((img.w + 2 * m).max(window.w), (img.h + 3 * m).max(window.h));
        let mut e = Editor::new(vec![Shot::new(img, pt(0, 0), scale)], Vec::new(), pt(0, 0), fonts, prefs);
        e.desk = rect((all.w - w) / 2, if h > window.h { -m } else { (all.h - h) / 2 }, w, h);
        // A picture wider than the window starts at its left, where reading starts.
        let x = if all.w > window.w { e.desk.x } else { e.desk.x + (w - window.w) / 2 };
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
    fn scale(&self) -> f32 {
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
        self.drag = Drag::None;
        self.quick.clone()
    }

    // ---- input --------------------------------------------------------------

    pub fn input(&mut self, i: Input) -> Option<Action> {
        if !matches!(i, Input::Move(..)) {
            self.toast = None;
        }
        let a = self.handle(i);
        self.refresh();
        a
    }

    fn handle(&mut self, i: Input) -> Option<Action> {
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
        } else if self.reading.is_some() {
            self.reading = None;
        } else if self.picking {
            self.picking = false;
        } else if self.typing.is_some() {
            self.stop_typing();
        } else if !matches!(self.drag, Drag::None) {
            if matches!(self.drag, Drag::Draw { .. }) {
                self.annots.pop();
                self.undo.pop();
            }
            self.drag = Drag::None;
            if self.choosing {
                self.sel = self.target(self.pointer);
            }
        } else if self.active.is_some() {
            self.active = None;
        } else if self.tool.is_some() {
            self.tool = None;
        } else if leave || self.choosing || self.quick.is_some() || self.view.is_some() {
            return Some(Action::Close);
        } else if self.annots.is_empty() {
            self.choosing = true;
            self.level = 0;
            self.sel = self.target(self.pointer);
        } else {
            return Some(Action::Close);
        }
        None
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
                    self.drag = Drag::Region { from, r: Rect::EMPTY };
                    self.on_move(p, m);
                }
            }
            Drag::Region { from, .. } => {
                let q = p_clamp(p, &self.limits(from));
                let mut r = Rect::from_corners(from, q);
                if m.shift {
                    let d = (q.x - from.x).abs().max((q.y - from.y).abs());
                    let to = pt(from.x + d * (q.x - from.x).signum(), from.y + d * (q.y - from.y).signum());
                    r = Rect::from_corners(from, to).intersect(&self.limits(from));
                }
                self.sel = r;
                self.drag = Drag::Region { from, r };
            }
            Drag::SelMove { grab, start } => {
                let lim = self.limits(start.center());
                self.sel = start.offset(p.x - grab.x, p.y - grab.y).clamp_into(&lim);
            }
            Drag::SelEdge { side, start } => {
                let lim = self.limits(start.center());
                self.sel = pull_box(start, side, p_clamp(p, &lim), m.shift).intersect(&lim);
            }
            Drag::Draw { from } => self.draw_to(from, p, m),
            Drag::Move { last, moved } => {
                if let Some(i) = self.active {
                    if !moved {
                        self.remember();
                    }
                    Rc::make_mut(&mut self.annots[i]).shift((p.x - last.x) as f32, (p.y - last.y) as f32);
                    self.drag = Drag::Move { last: p, moved: true };
                }
            }
            Drag::Pull { grip, start } => {
                if let Some(i) = self.active {
                    Rc::make_mut(&mut self.annots[i]).pull(grip, start, p, m.shift);
                }
            }
        }
    }

    fn on_press(&mut self, p: Point, clicks: u8, m: Mods) -> Option<Action> {
        if self.help {
            self.help = false;
            return None;
        }
        if self.choosing {
            self.drag = Drag::Press(p);
            return None;
        }
        if let Some(b) = self.button_at(p) {
            return if b.off { None } else { self.exec(b.cmd) };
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
        if self.reading.is_some() {
            self.reading = None;
            return None;
        }
        let slack = 4.0 * self.scale();
        // An annotation in hand comes first, then others, topmost first.
        let order = self.active.into_iter().chain((0..self.annots.len()).rev());
        let mut grabbed = None;
        for i in order {
            let sel = self.active == Some(i);
            let same_tool = self.tool.is_none() || sel || self.tool == Some(tool_of(&self.annots[i].kind));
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
                Grip::Move => Drag::Move { last: p, moved: false },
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
        match self.tool {
            Some(t) if self.sel.contains(p) => {
                self.active = None;
                self.begin(t, p, m);
                None
            }
            None if self.sel.contains(p) => {
                self.active = None;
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
            Drag::Press(at) => return self.choose(self.target(at)),
            Drag::Region { r, .. } if r.w > 1 && r.h > 1 => return self.choose(r),
            Drag::Region { .. } => self.sel = self.target(p),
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
                if a.is_tiny() {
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
        let tool = self.active.map(|i| tool_of(&self.annots[i].kind)).or(self.tool);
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
        if m.ctrl {
            return match k {
                Key::Char('c') if self.reading.is_some() => self.exec(Cmd::OcrAll),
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
            Key::Enter if self.reading.is_some() => self.exec(Cmd::OcrAll),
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
                self.prefs.format = (self.prefs.format + 1) % 3;
                None
            }
            Key::Char('c') if self.choosing => Some(Action::CopyText(self.color_text(self.pointer))),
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
            Key::Char(d @ '1'..='9') if !self.choosing => self.exec(Cmd::Tool(TOOLS[d as usize - '1' as usize])),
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
            Cmd::Ocr => return Some(Action::Ocr),
            Cmd::Pin => return Some(Action::Pin),
            Cmd::Save => return Some(Action::Save),
            Cmd::Close => return Some(Action::Close),
            Cmd::Done => return Some(Action::Copy),
            Cmd::Backdrop => self.prefs.backdrop ^= true,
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
            Cmd::Head(v) => {
                self.prefs.head = v;
                self.restyle(|a| {
                    if let Kind::Arrow { head, .. } = &mut a.kind {
                        *head = v;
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
            Cmd::Look(v) => {
                self.prefs.look = v;
                self.restyle(|a| {
                    if let Kind::Text { look, .. } = &mut a.kind {
                        *look = v;
                    }
                });
            }
            Cmd::OcrAll => {
                let r = self.reading.take()?;
                let text: Vec<&str> = r.lines.iter().map(|l| l.1.as_str()).collect();
                return Some(Action::CopyText(text.join("\n")));
            }
            Cmd::OcrLine(i) => {
                return self.reading.as_ref()?.lines.get(i).map(|l| Action::CopyText(l.1.clone()));
            }
            Cmd::OcrOpen(i) => {
                return self.reading.as_ref()?.lines.get(i).map(|l| Action::OpenLink(l.1.clone()));
            }
            Cmd::OcrClose => self.reading = None,
        }
        None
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
        self.typing.as_ref().map(|_| Tool::Text).or(self.active.map(|i| tool_of(&self.annots[i].kind))).or(self.tool)
    }

    fn px_size(&self, t: Tool) -> f32 {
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
        let t = tool_of(&a.kind);
        self.prefs.colors[t.palette()] = a.color;
        if t.sizes().is_some() {
            self.prefs.sizes[t as usize] = (a.size / s).round();
        }
        match &a.kind {
            Kind::Rect { filled, .. } | Kind::Ellipse { filled, .. } => self.prefs.filled = *filled,
            Kind::Arrow { head, .. } => self.prefs.head = *head,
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
            Tool::Arrow => Kind::Arrow { a: q, b: q, head: pr.head },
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
        let sel = self.sel;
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
        self.typing.is_some()
    }

    // ---- results from outside ------------------------------------------------------

    pub fn show_reading(&mut self, r: Reading) {
        self.toast = None;
        if r.lines.is_empty() {
            self.toast = Some(tr("没认出文字", "No text found").into());
        } else {
            self.stop_typing();
            self.tool = None;
            self.active = None;
            self.reading = Some(r);
        }
        self.refresh();
    }

    pub fn say(&mut self, s: impl Into<String>) {
        self.toast = Some(s.into());
        self.refresh();
    }

    // ---- layout ------------------------------------------------------------------------

    fn sel_side(&self, p: Point) -> Option<u8> {
        let s = self.scale();
        let out = self.sel.grow((7.0 * s) as i32);
        let inn = self.sel.grow(-(4.0 * s) as i32);
        if !out.contains(p) || (inn.contains(p) && !inn.is_empty()) {
            return None;
        }
        let near = |a: i32, b: i32| (a - b).abs() as f32 <= 11.0 * s;
        let mut side = 0;
        if near(p.x, self.sel.x) {
            side |= 1;
        } else if near(p.x, self.sel.right()) {
            side |= 4;
        }
        if near(p.y, self.sel.y) {
            side |= 2;
        } else if near(p.y, self.sel.bottom()) {
            side |= 8;
        }
        (side != 0).then_some(side)
    }

    fn shows_tools(&self) -> bool {
        !self.choosing
            && self.quick.is_none()
            && !matches!(self.drag, Drag::SelMove { .. } | Drag::SelEdge { .. } | Drag::Region { .. } | Drag::Draw { .. })
    }

    /// Main bar, then the property bar if the tool has properties.
    fn bars(&self) -> Vec<Rect> {
        let mut v: Vec<Rect> = Vec::new();
        for b in self.layout().0 {
            v.push(b);
        }
        v
    }

    fn layout(&self) -> (Vec<Rect>, Vec<Btn>) {
        if !self.shows_tools() {
            return (Vec::new(), Vec::new());
        }
        let s = self.scale();
        let u = |v: f32| (v * s).round() as i32;
        let (cell, pad, gap, sep) = (u(34.0), u(5.0), u(2.0), u(11.0));
        let mon = self.screen_at(pt(self.sel.right() - 1, self.sel.bottom() - 1));

        #[allow(clippy::type_complexity)]
        let mut main: Vec<Vec<(Cmd, Icon, bool, bool, String)>> = vec![Vec::new(); 4];
        for (i, t) in TOOLS.iter().enumerate() {
            main[0].push((Cmd::Tool(*t), t.icon(), self.tool == Some(*t), false, format!("{}  {}", t.name(), i + 1)));
        }
        main[1].push((Cmd::Undo, Icon::Undo, false, self.undo.is_empty(), format!("{}  {CTRL}Z", tr("撤销", "Undo"))));
        main[1].push((Cmd::Redo, Icon::Redo, false, self.redo.is_empty(), format!("{}  {CTRL}Y", tr("重做", "Redo"))));
        if self.view.is_none() {
            main[2].push((Cmd::Scroll, Icon::Scroll, false, false, format!("{}  {CTRL}L", tr("长截图", "Scrolling capture"))));
        }
        main[2].push((Cmd::Ocr, Icon::Ocr, self.reading.is_some(), false, format!("{}  {CTRL}E", tr("识别文字和二维码", "Read text and QR codes"))));
        main[2].push((Cmd::Pin, Icon::Pin, false, false, format!("{}  {PIN}", tr("贴在屏幕上", "Pin to screen"))));
        main[2].push((Cmd::Backdrop, Icon::Backdrop, self.prefs.backdrop, false, tr("加背景和圆角", "Backdrop and round corners").into()));
        main[3].push((Cmd::Close, Icon::Close, false, false, format!("{}  Esc", tr("退出", "Cancel"))));
        main[3].push((Cmd::Save, Icon::Save, false, false, format!("{}  {CTRL}S", tr("保存", "Save"))));
        main[3].push((Cmd::Done, Icon::Check, false, false, format!("{}  Enter", tr("复制并完成", "Copy and finish"))));

        let n: i32 = main.iter().map(|g| g.len() as i32).sum();
        let bar_w = pad * 2 + n * cell + (n - 1) * gap + 3 * sep;
        let bar_h = cell + pad * 2;
        let props = self.props();
        let props_h = u(38.0);
        let props_w = if props.is_empty() {
            0
        } else {
            pad * 2
                + props.iter().map(|g| g.iter().map(|b| if matches!(b.1, Face::Swatch(_)) { u(24.0) } else { u(30.0) }).sum::<i32>()).sum::<i32>()
                + (props.len() as i32 - 1) * sep
        };

        // Room is reserved for both bars, so nothing jumps when a tool opens.
        let m = u(8.0);
        let need = bar_h + u(6.0) + props_h + m;
        let (bar_y, props_y) = if self.sel.bottom() + m + need <= mon.bottom() {
            (self.sel.bottom() + m, self.sel.bottom() + m + bar_h + u(6.0))
        } else if self.sel.y - m - need >= mon.y {
            (self.sel.y - m - bar_h, self.sel.y - m - bar_h - u(6.0) - props_h)
        } else {
            let y = self.sel.bottom().min(mon.bottom()) - m - bar_h;
            (y, y - u(6.0) - props_h)
        };
        let place = |w: i32, y: i32, h: i32| rect((self.sel.right() - w).clamp(mon.x + m, (mon.right() - m - w).max(mon.x + m)), y, w, h);
        let bar = place(bar_w, bar_y, bar_h);
        let mut rects = vec![bar];
        let mut btns = Vec::new();
        let mut x = bar.x + pad;
        for (gi, g) in main.into_iter().enumerate() {
            if gi > 0 {
                x += sep - gap;
            }
            for (cmd, ic, on, off, tip) in g {
                btns.push(Btn { r: rect(x, bar.y + pad, cell, cell), cmd, face: Face::Icon(ic), on, off, tip });
                x += cell + gap;
            }
        }
        if !props.is_empty() {
            let r = place(props_w, props_y, props_h);
            rects.push(r);
            let mut x = r.x + pad;
            for (gi, g) in props.into_iter().enumerate() {
                if gi > 0 {
                    x += sep;
                }
                for (cmd, face, on, tip) in g {
                    let w = if matches!(face, Face::Swatch(_)) { u(24.0) } else { u(30.0) };
                    btns.push(Btn { r: rect(x, r.y, w, r.h), cmd, face, on, off: false, tip });
                    x += w;
                }
            }
        }
        (rects, btns)
    }

    /// Groups of property buttons for the current tool.
    fn props(&self) -> Vec<Vec<(Cmd, Face, bool, String)>> {
        let Some(t) = self.current_tool() else {
            return Vec::new();
        };
        let mut v = Vec::new();
        let p = &self.prefs;
        if let Some(sizes) = t.sizes() {
            let now = p.sizes[t as usize];
            let near = sizes.iter().enumerate().min_by(|a, b| (a.1 - now).abs().total_cmp(&(b.1 - now).abs())).unwrap().0;
            v.push(
                sizes
                    .iter()
                    .enumerate()
                    .map(|(i, &z)| {
                        let tip = format!("{} {}  {}", tr("粗细", "Size"), if i == near { now } else { z }, tr("滚轮微调", "wheel adjusts"));
                        (Cmd::Size(z), Face::Dot([5.0, 9.0, 14.0][i]), i == near, tip)
                    })
                    .collect(),
            );
        }
        let pair = |a: (Cmd, Icon, bool, &str), b: (Cmd, Icon, bool, &str)| {
            vec![(a.0, Face::Icon(a.1), a.2, a.3.to_string()), (b.0, Face::Icon(b.1), b.2, b.3.to_string())]
        };
        match t {
            Tool::Rect | Tool::Ellipse => v.push(pair(
                (Cmd::Fill(false), Icon::Outline, !p.filled, tr("空心", "Outline")),
                (Cmd::Fill(true), Icon::Solid, p.filled, tr("实心", "Filled")),
            )),
            Tool::Arrow => {
                v.push(pair((Cmd::Head(true), Icon::Arrow, p.head, tr("箭头", "Arrow")), (Cmd::Head(false), Icon::Line, !p.head, tr("直线", "Line"))))
            }
            Tool::Text => v.push(vec![
                (Cmd::Look(TextLook::Plain), Face::Icon(Icon::TextPlain), p.look == TextLook::Plain, tr("普通", "Plain").into()),
                (Cmd::Look(TextLook::Outlined), Face::Icon(Icon::TextOutline), p.look == TextLook::Outlined, tr("描边", "Outlined").into()),
                (Cmd::Look(TextLook::Filled), Face::Icon(Icon::TextFilled), p.look == TextLook::Filled, tr("底色", "On colour").into()),
            ]),
            Tool::Hide => {
                v.push(pair(
                    (Cmd::Brush(false), Icon::Boxed, !p.brush, tr("框选", "Box")),
                    (Cmd::Brush(true), Icon::Brush, p.brush, tr("涂抹", "Brush")),
                ));
                v.push(vec![
                    (
                        Cmd::How(Hide::Pixels),
                        Face::Icon(Icon::Mosaic),
                        p.how == Hide::Pixels,
                        tr("马赛克，还原不了", "Mosaic, cannot be undone by others").into(),
                    ),
                    (
                        Cmd::How(Hide::Blur),
                        Face::Icon(Icon::Blur),
                        p.how == Hide::Blur,
                        tr("模糊，还原不了", "Blur, cannot be undone by others").into(),
                    ),
                    (Cmd::How(Hide::Solid), Face::Icon(Icon::Solid), p.how == Hide::Solid, tr("纯色盖住", "Solid cover").into()),
                ]);
            }
            _ => {}
        }
        if !matches!(t, Tool::Spotlight) && (t != Tool::Hide || p.how == Hide::Solid) {
            let now = p.colors[t.palette()];
            let mut c: Vec<_> = SWATCHES.iter().map(|&c| (Cmd::Color(c), Face::Swatch(c), now == c, String::new())).collect();
            if !SWATCHES.contains(&now) {
                c.push((Cmd::Color(now), Face::Swatch(now), true, hex(now)));
            }
            c.push((Cmd::Pick, Face::Icon(Icon::Dropper), self.picking, tr("从屏幕上取色", "Pick from screen").into()));
            v.push(c);
        }
        if self.active.is_some() && self.typing.is_none() {
            v.push(vec![(Cmd::Delete, Face::Icon(Icon::Trash), false, format!("{}  Del", tr("删除", "Delete")))]);
        }
        v
    }

    fn button_at(&self, p: Point) -> Option<Btn> {
        if let Some(b) = self.reading_buttons().into_iter().find(|b| b.r.contains(p)) {
            return Some(b);
        }
        self.layout().1.into_iter().find(|b| b.r.contains(p))
    }

    fn lens_rect(&self) -> Option<Rect> {
        let dragging = matches!(self.drag, Drag::Region { .. } | Drag::SelEdge { .. } | Drag::Press(_));
        if !(self.choosing || dragging || self.picking) || self.help {
            return None;
        }
        let shot = self.shot_at(self.pointer);
        let u = |v: f32| (v * shot.scale).round() as i32;
        let (w, h) = (self.lens_cell(shot.scale) * 17, self.lens_cell(shot.scale) * 11 + u(50.0));
        let (dx, dy) = (u(18.0), u(22.0));
        let p = self.pointer;
        let screen = self.screen_at(p);
        let x = if p.x + dx + w < screen.right() { p.x + dx } else { p.x - dx - w };
        let y = if p.y + dy + h < screen.bottom() { p.y + dy } else { p.y - dy - h };
        Some(rect(x, y, w, h))
    }

    fn lens_cell(&self, s: f32) -> i32 {
        ((9.0 * s).round() as i32).max(5)
    }

    fn label(&self) -> (String, Rect) {
        let s = self.scale();
        let text = format!("{} × {}", self.sel.w, self.sel.h);
        let w = self.fonts.width(&text, 12.5 * s) as i32 + (16.0 * s) as i32;
        let h = (24.0 * s) as i32;
        let mon = self.screen_at(pt(self.sel.x, self.sel.y));
        let gap = (6.0 * s) as i32;
        let above = self.sel.y - gap - h;
        let y = if above >= mon.y { above } else { self.sel.y + gap };
        let x = if above >= mon.y { self.sel.x } else { self.sel.x + gap };
        (text, rect(x, y, w, h).clamp_into(&mon))
    }

    fn tip(&self) -> Option<(String, Rect)> {
        let (rects, btns) = self.layout();
        let b = btns.iter().find(|b| Some(b.cmd) == self.hover && b.r.contains(self.pointer))?;
        if b.tip.is_empty() {
            return None;
        }
        let s = self.scale();
        let w = self.fonts.width(&b.tip, 12.5 * s) as i32 + (18.0 * s) as i32;
        let h = (27.0 * s) as i32;
        let mon = self.screen_at(b.r.center());
        // Beside the pair of bars, never over them.
        let all = rects.iter().fold(Rect::EMPTY, |a, r| a.union(r));
        let gap = (7.0 * s) as i32;
        let y = if all.bottom() + gap + h <= mon.bottom() { all.bottom() + gap } else { all.y - gap - h };
        Some((b.tip.clone(), rect(b.r.center().x - w / 2, y, w, h).clamp_into(&mon.grow(-(4.0 * s) as i32))))
    }

    fn toast_rect(&self, text: &str) -> Rect {
        let s = self.scale();
        let w = self.fonts.width(text, 15.0 * s) as i32 + (36.0 * s) as i32;
        let h = (44.0 * s) as i32;
        let mon = self.screen_at(if self.choosing { self.pointer } else { self.sel.center() });
        rect(mon.center().x - w / 2, mon.y + mon.h / 6, w, h)
    }

    // ---- recognised text ------------------------------------------------------------------

    fn reading_card(&self) -> Option<Rect> {
        let r = self.reading.as_ref()?;
        let s = self.scale();
        let u = |v: f32| (v * s).round() as i32;
        let mon = self.screen_at(self.sel.center());
        let px = 14.0 * s;
        let widest = r.lines.iter().map(|l| self.fonts.width(&l.1, px) as i32).max().unwrap_or(0);
        let w = (widest + u(36.0)).clamp(u(260.0), u(460.0)).min(mon.w - u(16.0));
        let rows = r.lines.len() as i32;
        let h = (u(52.0) + rows * u(28.0) + u(10.0)).min(mon.h - u(90.0));
        let gap = u(10.0);
        let y = self.sel.y.clamp(mon.y + u(8.0), (mon.bottom() - h - u(70.0)).max(mon.y + u(8.0)));
        // Beside the area, and not over the tools, which reach further than a narrow area.
        let bars = self.layout().0.iter().fold(Rect::EMPTY, |a, b| a.union(b));
        let (left, right) = (self.sel.x - gap - w, self.sel.right() + gap);
        let over = bars.y - gap - h;
        let spots = [(right, y), (left, y), (right, over), (left, over), (bars.right() + gap, y), (bars.x - gap - w, y)];
        let free = spots.iter().map(|p| rect(p.0, p.1, w, h)).find(|r| mon.contains_rect(r) && !r.intersects(&bars));
        Some(free.unwrap_or(rect(mon.right() - w - gap, y, w, h)))
    }

    fn reading_buttons(&self) -> Vec<Btn> {
        let (Some(card), Some(r)) = (self.reading_card(), self.reading.as_ref()) else {
            return Vec::new();
        };
        let s = self.scale();
        let u = |v: f32| (v * s).round() as i32;
        let b = |r: Rect, cmd: Cmd, ic: Icon| Btn { r, cmd, face: Face::Icon(ic), on: false, off: false, tip: String::new() };
        let mut v = vec![
            b(rect(card.right() - u(40.0), card.y + u(9.0), u(32.0), u(32.0)), Cmd::OcrClose, Icon::Close),
            b(rect(card.right() - u(146.0), card.y + u(9.0), u(104.0), u(32.0)), Cmd::OcrAll, Icon::Copy),
        ];
        for i in 0..r.lines.len() {
            let row = rect(card.x + u(8.0), card.y + u(50.0) + i as i32 * u(28.0), card.w - u(16.0), u(28.0));
            if row.bottom() > card.bottom() {
                break;
            }
            if i < r.codes && is_link(&r.lines[i].1) {
                v.push(b(rect(row.right() - u(32.0), row.y, u(32.0), row.h), Cmd::OcrOpen(i), Icon::Link));
            }
            v.push(b(row, Cmd::OcrLine(i), Icon::Copy));
        }
        v
    }

    // ---- repaint bookkeeping ---------------------------------------------------------------

    fn zones_now(&self) -> Vec<Zone> {
        let mut v = Vec::new();
        let s = self.scale();
        // Another scale draws the same things larger or smaller.
        let mut z = |key: u32, r: Rect, sig: u64| v.push(Zone { key, r, sig: sig ^ (s.to_bits() as u64) << 24 });
        z(K_SEL, self.sel, self.choosing as u64);
        if let Some(v) = self.view {
            z(K_BOARD, v, 0);
        }
        if !self.choosing || matches!(self.drag, Drag::Region { .. }) {
            let l = self.label();
            z(K_LABEL, l.1, sig(&l.0));
        }
        let (rects, btns) = self.layout();
        for (i, r) in rects.iter().enumerate() {
            let mut h = 0u64;
            for b in btns.iter().filter(|b| r.contains(b.r.center())) {
                h = h.wrapping_mul(31) ^ sig(&format!("{:?}{}{}{}", b.face, b.on, b.off, self.hover == Some(b.cmd)));
            }
            z(if i == 0 { K_BAR } else { K_PROPS }, panel_bounds(*r, s), h);
        }
        if let Some(r) = self.lens_rect() {
            let s = self.shot_at(self.pointer).scale;
            z(K_LENS, panel_bounds(r, s), (self.pointer.x as u64) << 32 ^ self.pointer.y as u64 ^ (self.prefs.format as u64) << 60);
        }
        if let Some((t, r)) = self.tip() {
            z(K_TIP, r.grow(2), sig(&t));
        }
        if let Some(t) = &self.toast {
            z(K_TOAST, panel_bounds(self.toast_rect(t), s), sig(t));
        }
        if let Some(i) = self.active {
            let b = self.annots[i].bounds(Some(&self.fonts)).grow((8.0 * s) as i32);
            z(K_GRIPS, b, self.annots[i].rev ^ i as u64);
        }
        if let Some(t) = &self.typing {
            let (a, caret) = self.typing_view().unwrap();
            let b = a.bounds(Some(&self.fonts)).grow((8.0 * s) as i32 + 2);
            z(K_BRUSH, b, sig(&t.preedit) ^ (caret as u64) << 40 ^ self.annots[t.index].rev);
        }
        let spots = self.annots.iter().filter(|a| matches!(a.kind, Kind::Spotlight { .. }));
        let spot_sig = spots.fold(0u64, |h, a| h.wrapping_mul(31) ^ a.rev);
        if spot_sig != 0 {
            z(K_SPOT, self.sel, spot_sig);
        }
        if let (Some(r), Some(c)) = (&self.reading, self.reading_card()) {
            let h = sig(&format!("{:?}", self.hover)) ^ r.lines.len() as u64;
            z(K_READ, panel_bounds(c, s), h);
            z(K_READ + 50, self.sel, h);
        }
        if self.help {
            let at = self.screen_at(self.pointer);
            z(K_HELP, self.desk, (at.x as u64) << 20 ^ at.y as u64);
        }
        if let Some(r) = self.backdrop_rect() {
            z(K_BACK, r, (self.sel.x as u64) << 40 ^ (self.sel.y as u64) << 20 ^ (self.sel.w as u64) << 30 ^ self.sel.h as u64);
        }
        for (i, a) in self.annots.iter().enumerate() {
            z(K_ANNOT + i as u32, a.bounds(Some(&self.fonts)).intersect(&self.sel.grow(1)), a.rev);
        }
        v
    }

    fn refresh(&mut self) {
        let new = self.zones_now();
        let s = self.shots.iter().map(|s| s.scale).fold(1.0, f32::max);
        let band = (8.0 * s) as i32;
        let old = std::mem::take(&mut self.zones);
        for n in &new {
            match old.iter().find(|o| o.key == n.key) {
                Some(o) if o == n => {}
                Some(o) if n.key == K_SEL => {
                    self.damage.add_xor(o.r, n.r);
                    self.damage.add_frame(o.r, band);
                    self.damage.add_frame(n.r, band);
                }
                Some(o) => {
                    self.damage.add(o.r);
                    self.damage.add(n.r);
                }
                None => self.damage.add(n.r),
            }
        }
        for o in &old {
            if !new.iter().any(|n| n.key == o.key) {
                self.damage.add(o.r);
            }
        }
        self.zones = new;
    }

    /// Everything needs painting again, for windows that are new.
    pub fn repaint_all(&mut self) {
        self.damage.add(self.desk);
    }

    pub fn take_damage(&mut self) -> Vec<Rect> {
        let desk = self.desk;
        self.damage.take().into_iter().map(|r| r.intersect(&desk)).filter(|r| !r.is_empty()).collect()
    }

    pub fn cursor(&self) -> Cursor {
        if self.choosing || self.picking {
            return Cursor::Cross;
        }
        let edge = |side: u8| match side {
            1 | 4 => Cursor::SizeWE,
            2 | 8 => Cursor::SizeNS,
            3 | 12 => Cursor::SizeNWSE,
            _ => Cursor::SizeNESW,
        };
        match &self.drag {
            Drag::SelMove { .. } | Drag::Move { .. } => return Cursor::Move,
            Drag::SelEdge { side, .. } => return edge(*side),
            Drag::Pull { grip: Grip::Edge(s), .. } => return edge(*s),
            Drag::Pull { .. } | Drag::Draw { .. } => return Cursor::Cross,
            _ => {}
        }
        let p = self.pointer;
        if self.button_at(p).is_some_and(|b| !b.off) {
            return Cursor::Hand;
        }
        if self.bars().iter().any(|r| r.contains(p)) {
            return Cursor::Arrow;
        }
        let slack = 4.0 * self.scale();
        let order = self.active.into_iter().chain((0..self.annots.len()).rev());
        for i in order {
            let sel = self.active == Some(i);
            let same = self.tool.is_none() || sel || self.tool == Some(tool_of(&self.annots[i].kind));
            if same && let Some(g) = self.annots[i].hit(p, slack, sel, &self.fonts) {
                return match g {
                    Grip::Edge(s) => edge(s),
                    Grip::Move if self.typing.is_some() && sel => Cursor::Text,
                    Grip::Move => Cursor::Move,
                    _ => Cursor::Cross,
                };
            }
        }
        if let Some(side) = self.sel_side(p) {
            return edge(side);
        }
        match self.tool {
            _ if !self.sel.contains(p) => Cursor::Arrow,
            Some(Tool::Text) => Cursor::Text,
            Some(_) => Cursor::Cross,
            None => Cursor::Move,
        }
    }

    // ---- painting -------------------------------------------------------------------------------

    /// Repaint whatever lies inside the canvas' clip.
    pub fn paint(&self, c: &mut Canvas) {
        let clip = c.clip;
        if self.view.is_some() {
            c.clear(clip, 0xFF565B61);
        }
        for s in &self.shots {
            if c.sees(s.rect) {
                c.blit(&s.img, pt(s.rect.x, s.rect.y));
            }
        }
        let s = self.scale();
        c.with_clip(self.sel, |c| self.paint_drawings(c, true));

        let mut out = Vec::new();
        clip.subtract(&self.sel, &mut out);
        for r in out {
            c.dim(r, KEEP);
        }
        self.paint_backdrop(c);

        // Border just outside the chosen pixels, so none of them is hidden, except where the
        // screen ends.
        let t = theme();
        let bw = (if self.choosing { 2.0 * s } else { 1.5 * s }).round().max(1.0) as i32;
        let mut edge = self.sel.grow(bw);
        let screen = self.screen_at(self.sel.center());
        if screen.intersect(&self.sel) == self.sel {
            edge = edge.intersect(&screen);
        }
        c.frame(edge, bw, ui::ACCENT);
        if !self.choosing && self.quick.is_none() {
            for (_, h) in box_grips(self.sel) {
                c.circle(h.0, h.1, 5.5 * s, 0xFFFFFFFF);
                c.circle(h.0, h.1, 4.0 * s, ui::ACCENT);
            }
        }
        if let Some(r) = &self.reading {
            for (i, (b, _)) in r.lines.iter().enumerate() {
                if !b.is_empty() {
                    let hot = self.hover == Some(Cmd::OcrLine(i));
                    c.fill_rrect(b.grow((2.0 * s) as i32), 3.0 * s, with_alpha(ui::ACCENT, if hot { 110 } else { 46 }));
                }
            }
        }
        self.paint_grips(c, s);
        if !self.choosing || matches!(self.drag, Drag::Region { .. }) {
            let (text, r) = self.label();
            if c.sees(r) {
                c.fill_rrect(r, 6.0 * s, 0xE01B1E21);
                self.fonts.put_centered(c, &text, r, 12.5 * s, 0xFFFFFFFF);
            }
        }
        self.paint_bars(c, s);
        self.paint_reading(c, s);
        if let Some((text, r)) = self.tip()
            && c.sees(r)
        {
            c.fill_rrect(r, 6.0 * s, 0xF01B1E21);
            self.fonts.put_centered(c, &text, r, 12.5 * s, 0xFFFFFFFF);
        }
        self.paint_lens(c);
        if let Some(text) = &self.toast {
            let r = self.toast_rect(text);
            if c.sees(panel_bounds(r, s)) {
                panel(c, r, 12.0 * s, s);
                self.fonts.put_centered(c, text, r, 15.0 * s, t.text);
            }
        }
        if self.help {
            self.paint_help(c);
        }
    }

    fn paint_drawings(&self, c: &mut Canvas, live: bool) {
        let base = |p: Point| self.base_clamped(p);
        let sc = Scene { fonts: &self.fonts, base: &base };
        let typing = self.typing.as_ref().map(|t| t.index).filter(|_| live);
        for (i, a) in self.annots.iter().enumerate() {
            if typing == Some(i) {
                let (a, _) = self.typing_view().unwrap();
                a.paint(c, &sc);
            } else if c.sees(a.bounds(Some(&self.fonts))) {
                a.paint(c, &sc);
            }
        }
        // Everything outside the spotlights steps back.
        let spots: Vec<Rect> = self.annots.iter().filter(|a| matches!(a.kind, Kind::Spotlight { .. })).map(|a| a.box_of()).collect();
        if !spots.is_empty() {
            let mut rest = vec![c.clip];
            for s in &spots {
                let mut next = Vec::new();
                for r in &rest {
                    r.subtract(s, &mut next);
                }
                rest = next;
            }
            for r in rest {
                c.dim(r, 110);
            }
        }
    }

    fn paint_grips(&self, c: &mut Canvas, s: f32) {
        if let Some(r) = self.caret()
            && let Some((a, _)) = self.typing_view()
        {
            let b = a.bounds(Some(&self.fonts));
            c.frame(b.grow((2.0 * s) as i32), (1.0 * s).max(1.0) as i32, with_alpha(ui::ACCENT, 170));
            let plate = matches!(&a.kind, Kind::Text { look: TextLook::Filled, .. });
            c.fill_rect(r, if plate { ui::contrast(a.color) } else { a.color });
            // Underline the part the input method is still working on.
            if let Some(t) = &self.typing
                && !t.preedit.is_empty()
                && let Kind::Text { at, .. } = &a.kind
            {
                let lines = a.text_lines(&self.fonts);
                let row = lines.iter().rposition(|l| l.start <= t.caret).unwrap_or(0);
                let (x0, x1) = (lines[row].caret_x(t.caret), lines[row].caret_x(t.caret + t.preedit.len()));
                let w = (1.5 * s).max(1.0) as i32;
                let y = r.bottom() - w;
                c.fill_rect(rect((at.0 + x0) as i32, y, (x1 - x0) as i32, w), a.color);
            }
            return;
        }
        let Some(a) = self.active.and_then(|i| self.annots.get(i)) else {
            return;
        };
        let grips = a.grips();
        if grips.is_empty() {
            let b = a.bounds(Some(&self.fonts)).grow((3.0 * s) as i32);
            return c.frame(b, (1.0 * s).max(1.0) as i32, with_alpha(ui::ACCENT, 190));
        }
        for (_, h) in grips {
            c.circle(h.0, h.1, 5.0 * s, ui::ACCENT);
            c.circle(h.0, h.1, 3.6 * s, 0xFFFFFFFF);
        }
    }

    fn paint_bars(&self, c: &mut Canvas, s: f32) {
        let (rects, btns) = self.layout();
        let t = theme();
        for r in &rects {
            if c.sees(panel_bounds(*r, s)) {
                panel(c, *r, 11.0 * s, s);
            }
        }
        let mut last: Option<&Btn> = None;
        for b in &btns {
            // A hairline where a group ends.
            if let Some(l) = last
                && l.r.y == b.r.y
                && b.r.x - l.r.right() > (4.0 * s) as i32
            {
                let x = (l.r.right() + b.r.x) / 2;
                let m = b.r.h / 4;
                c.fill_rect(rect(x, b.r.y + m, (1.0 * s).max(1.0) as i32, b.r.h - 2 * m), t.line);
            }
            last = Some(b);
            if !c.sees(b.r) {
                continue;
            }
            let hot = self.hover == Some(b.cmd) && !b.off;
            match b.face {
                Face::Icon(ic) => {
                    let side = b.r.w.min(b.r.h);
                    let box_ = rect(b.r.x + (b.r.w - side) / 2, b.r.y + (b.r.h - side) / 2, side, side);
                    let inner = if b.r.h > b.r.w { box_.grow(-(1.0 * s) as i32) } else { box_ };
                    let size = ((if side as f32 > 32.0 * s { 20.0 } else { 18.0 }) * s).round() as i32;
                    let ink = if b.cmd == Cmd::Done {
                        c.fill_rrect(inner, 8.0 * s, if hot { mix(t.accent, t.text, 30) } else { t.accent });
                        t.on_accent
                    } else if b.on {
                        c.fill_rrect(inner, 8.0 * s, t.soft_accent);
                        t.accent
                    } else {
                        if hot {
                            c.fill_rrect(inner, 8.0 * s, t.hover);
                        }
                        if b.off {
                            with_alpha(t.faint, 110)
                        } else if b.cmd == Cmd::Close {
                            0xFFE5484D
                        } else {
                            t.text
                        }
                    };
                    icon(c, ic, box_, size, ink);
                }
                Face::Swatch(col) => {
                    let (x, y) = (b.r.x as f32 + b.r.w as f32 / 2.0, b.r.y as f32 + b.r.h as f32 / 2.0);
                    let r = if hot { 8.5 } else { 7.5 } * s;
                    if b.on {
                        c.circle(x, y, 10.5 * s, t.accent);
                        c.circle(x, y, 8.8 * s, t.panel);
                    }
                    c.circle(x, y, r, with_alpha(t.text, 60));
                    c.circle(x, y, r - 1.0, col);
                }
                Face::Dot(d) => {
                    let (x, y) = (b.r.x as f32 + b.r.w as f32 / 2.0, b.r.y as f32 + b.r.h as f32 / 2.0);
                    if b.on || hot {
                        let side = b.r.w - (2.0 * s) as i32;
                        let box_ = rect(b.r.x + (b.r.w - side) / 2, b.r.y + (b.r.h - side) / 2, side, side);
                        c.fill_rrect(box_, 8.0 * s, if b.on { t.soft_accent } else { t.hover });
                    }
                    c.circle(x, y, d / 2.0 * s, if b.on { t.accent } else { t.text });
                }
            }
        }
    }

    fn paint_reading(&self, c: &mut Canvas, s: f32) {
        let (Some(card), Some(r)) = (self.reading_card(), self.reading.as_ref()) else {
            return;
        };
        if !c.sees(panel_bounds(card, s)) {
            return;
        }
        let t = theme();
        let u = |v: f32| (v * s).round() as i32;
        panel(c, card, 12.0 * s, s);
        let texts = r.lines.len() - r.codes;
        let title = match (texts, r.codes) {
            (0, _) => tr("二维码", "QR code").to_string(),
            (n, 1..) => format!("{} + {n} {}", tr("二维码", "QR code"), tr("行文字", "lines")),
            (n, _) => format!("{n} {}", tr("行文字", "lines")),
        };
        self.fonts.put(c, &title, (card.x + u(16.0)) as f32, card.y + u(15.0), 14.5 * s, t.text);
        let px = 14.0 * s;
        for b in self.reading_buttons() {
            let hot = self.hover == Some(b.cmd);
            match b.cmd {
                Cmd::OcrClose => {
                    if hot {
                        c.fill_rrect(b.r, 8.0 * s, t.hover);
                    }
                    icon(c, Icon::Close, b.r, u(16.0), t.faint);
                }
                Cmd::OcrAll => {
                    c.fill_rrect(b.r, 8.0 * s, if hot { mix(t.accent, t.text, 30) } else { t.accent });
                    self.fonts.put_centered(c, tr("复制全部", "Copy all"), b.r, 13.5 * s, t.on_accent);
                }
                Cmd::OcrOpen(_) => icon(c, Icon::Link, b.r, u(17.0), if hot { t.accent } else { t.faint }),
                Cmd::OcrLine(i) => {
                    if hot {
                        c.fill_rrect(b.r, 6.0 * s, t.hover);
                    }
                    let room = b.r.grow(-u(8.0));
                    let code = i < r.codes;
                    let right = if code { u(34.0) } else { 0 };
                    let text = self.fit(&r.lines[i].1, (b.r.w - u(16.0) - right) as f32, px);
                    let y = b.r.y + (b.r.h - self.fonts.metrics(px).1 as i32) / 2;
                    self.fonts.put(c, &text, room.x as f32, y, px, if code { t.accent } else { t.text });
                }
                _ => {}
            }
        }
    }

    fn fit(&self, text: &str, w: f32, px: f32) -> String {
        if self.fonts.width(text, px) <= w {
            return text.to_string();
        }
        let l = self.fonts.line(text, px);
        let end = l.glyphs.iter().find(|g| g.x + g.advance > w - px).map_or(text.len(), |g| g.at);
        format!("{}…", &text[..end])
    }

    fn color_text(&self, p: Point) -> String {
        let c = self.base_clamped(p);
        let (r, g, b) = ((c >> 16) & 255, (c >> 8) & 255, c & 255);
        match self.prefs.format {
            1 => format!("rgb({r}, {g}, {b})"),
            2 => {
                let (h, s, l) = hsl(c);
                format!("hsl({h}, {s}%, {l}%)")
            }
            _ => hex(c),
        }
    }

    fn paint_lens(&self, c: &mut Canvas) {
        let Some(r) = self.lens_rect() else { return };
        let shot = self.shot_at(self.pointer);
        let s = shot.scale;
        if !c.sees(panel_bounds(r, s)) {
            return;
        }
        let u = |v: f32| (v * s).round() as i32;
        let t = theme();
        panel(c, r, 10.0 * s, s);
        let cell = self.lens_cell(s);
        let view = rect(r.x, r.y, cell * 17, cell * 11);
        for j in 0..11 {
            for i in 0..17 {
                let p = pt(self.pointer.x + i - 8, self.pointer.y + j - 5);
                let col = if shot.rect.contains(p) { self.base_at(p) } else { mix(t.panel, t.text, 40) };
                c.fill_rect(rect(view.x + i * cell, view.y + j * cell, cell, cell), col);
            }
        }
        // Cross hair through the pointer's row and column, centre left clear.
        let hair = with_alpha(ui::ACCENT, 58);
        let (cx, cy) = (view.x + 8 * cell, view.y + 5 * cell);
        c.fill_rect(rect(cx, view.y, cell, 5 * cell), hair);
        c.fill_rect(rect(cx, cy + cell, cell, 5 * cell), hair);
        c.fill_rect(rect(view.x, cy, 8 * cell, cell), hair);
        c.fill_rect(rect(cx + cell, cy, 8 * cell, cell), hair);
        c.frame(rect(cx, cy, cell, cell).grow(1), 1, 0xFF000000);
        c.frame(rect(cx, cy, cell, cell).grow(2), 1, 0xFFFFFFFF);
        // Put the card's rounded top corners back over the square picture.
        c.with_clip(view, |c| corners(c, r, 10.0 * s, |p| self.behind(p)));
        c.fill_rect(rect(r.x, view.bottom(), r.w, 1), t.line);

        let col = self.base_clamped(self.pointer);
        let y = view.bottom() + u(6.0);
        let px = 13.0 * s;
        let sw = rect(r.x + u(10.0), y + u(3.0), u(13.0), u(13.0));
        c.fill_rrect(sw, 3.0 * s, with_alpha(t.text, 90));
        c.fill_rrect(sw.grow(-1), 2.5 * s, col);
        self.fonts.put(c, &self.color_text(self.pointer), (sw.right() + u(7.0)) as f32, y, px, t.text);
        let o = self.pointer - pt(shot.rect.x, shot.rect.y);
        let pos = format!("{}, {}", o.x, o.y);
        let small = 11.0 * s;
        let y2 = y + u(20.0);
        self.fonts.put(c, &pos, (r.x + u(10.0)) as f32, y2, small, t.faint);
        let hint = tr("C 复制", "C copies");
        let w = self.fonts.width(hint, small);
        self.fonts.put(c, hint, r.right() as f32 - 10.0 * s - w, y2, small, t.faint);
    }

    /// The overlay picture under floating panels: dimmed or plain screenshot.
    fn behind(&self, p: Point) -> u32 {
        let b = self.base_at(p);
        if self.sel.contains(p) {
            return b;
        }
        let f = |s: u32| ((((b >> s) & 255) * KEEP) >> 8) << s;
        0xFF000000 | f(16) | f(8) | f(0)
    }

    fn paint_help(&self, c: &mut Canvas) {
        let mon = self.screen_at(self.pointer);
        let s = self.scale();
        let t = theme();
        let u = |v: f32| (v * s).round() as i32;
        let left: [(&str, &str); 9] = [
            (tr("拖动", "Drag"), tr("框选任意区域", "Choose any area")),
            (tr("单击", "Click"), tr("选中高亮的窗口或区块", "Take the highlighted window or block")),
            (tr("滚轮", "Wheel"), tr("换成更大或更小的区块", "Larger or smaller block")),
            ("Tab", tr("只选窗口，或连区块一起选", "Windows only, or blocks too")),
            (tr("方向键", "Arrows"), tr("逐个像素移动", "Move pixel by pixel")),
            ("C", tr("复制光标处的颜色", "Copy the colour under the pointer")),
            ("Shift", tr("换颜色写法", "Change the colour format")),
            ("R", tr("用上一次的区域", "Use the last area again")),
            ("F", tr("整个屏幕", "Whole screen")),
        ];
        let right: [(&str, &str); 10] = [
            ("1 - 9", tr("选标注工具", "Pick a tool")),
            if self.view.is_some() {
                (tr("滚轮", "Wheel"), tr("移动画面，加 Ctrl 调粗细", "Move the picture, with Ctrl line size"))
            } else {
                (tr("滚轮", "Wheel"), tr("调粗细和字号", "Line and text size"))
            },
            (tr("按住 Shift", "Hold Shift"), tr("画正方形、正圆和直线", "Squares, circles, straight lines")),
            ("Delete", tr("删掉选中的标注", "Remove the selected drawing")),
            (if cfg!(target_os = "macos") { "⌘Z" } else { "Ctrl+Z" }, tr("撤销", "Undo")),
            (tr("Enter 或双击", "Enter, double click"), tr("复制并完成", "Copy and finish")),
            (if cfg!(target_os = "macos") { "⌘S" } else { "Ctrl+S" }, tr("保存，加 Shift 是另存为", "Save; with Shift, save as")),
            (PIN, tr("贴在屏幕上，中键也行", "Pin to screen; middle click too")),
            (tr("右键", "Right click"), tr("退一步，重新框选", "One step back, choose again")),
            ("Esc", tr("退一步，没东西可退就退出", "One step back, then leave")),
        ];
        let (w, h) = (u(700.0).min(mon.w - 20), u(434.0));
        let r = rect(mon.center().x - w / 2, mon.center().y - h / 2, w, h);
        panel(c, r, 16.0 * s, s);
        self.fonts.put(c, tr("怎么用", "How it works"), (r.x + u(28.0)) as f32, r.y + u(22.0), 19.0 * s, t.text);
        let close = tr("按 F1 或点一下关闭", "F1 or a click closes this");
        let cw = self.fonts.width(close, 12.0 * s);
        self.fonts.put(c, close, r.right() as f32 - 28.0 * s - cw, r.y + u(28.0), 12.0 * s, t.faint);
        for (k, rows) in [&left[..], &right[..]].into_iter().enumerate() {
            let x = r.x + u(28.0) + k as i32 * (w / 2);
            for (i, (key, what)) in rows.iter().enumerate() {
                let y = r.y + u(72.0) + i as i32 * u(34.0);
                let kw = self.fonts.width(key, 12.5 * s) as i32 + u(14.0);
                let chip = rect(x, y, kw, u(24.0));
                c.fill_rrect(chip, 6.0 * s, t.hover);
                self.fonts.put_centered(c, key, chip, 12.5 * s, t.text);
                let tx = if kw > u(88.0) { x + kw + u(8.0) } else { x + u(96.0) };
                self.fonts.put(c, what, tx as f32, y + u(3.0), 13.5 * s, t.text);
            }
        }
    }

    // ---- backdrop -----------------------------------------------------------------------------------

    fn backdrop_pad(&self) -> i32 {
        ((self.sel.w.min(self.sel.h) as f32 * 0.08).clamp(24.0, 72.0) * self.scale()) as i32
    }

    fn backdrop_on(&self) -> bool {
        self.prefs.backdrop && !self.choosing && self.quick.is_none()
    }

    fn backdrop_rect(&self) -> Option<Rect> {
        self.backdrop_on().then(|| self.sel.grow(self.backdrop_pad()))
    }

    fn paint_backdrop(&self, c: &mut Canvas) {
        let Some(r) = self.backdrop_rect() else {
            return;
        };
        if c.sees(r) {
            let s = self.scale();
            let (rad, tone) = (10.0 * s, self.dominant());
            let n = rad.ceil() as i32;
            let q = self.sel;
            let squares =
                [rect(q.x, q.y, n, n), rect(q.right() - n, q.y, n, n), rect(q.x, q.bottom() - n, n, n), rect(q.right() - n, q.bottom() - n, n, n)];
            // The corners are lifted off, the backdrop laid, then rounded back on.
            let kept: Vec<Image> = squares.iter().map(|k| copy_of(c, *k)).collect();
            let mut area = Vec::new();
            r.subtract(&q, &mut area);
            area.extend(squares);
            for a in area {
                c.with_clip(a, |c| {
                    gradient(c, r, tone);
                    c.shadow(q, rad, 26.0 * s, (8.0 * s) as i32, 120);
                });
            }
            let mut p = Path::new();
            p.rrect(q.x as f32, q.y as f32, q.right() as f32, q.bottom() as f32, rad, false);
            for (k, img) in squares.iter().zip(&kept) {
                p.fill(k.intersect(&c.clip), |y, x0, x1, cov| {
                    for x in x0..x1 {
                        let px = img.get(x - k.x, y - k.y);
                        c.fill_rect(rect(x, y, 1, 1), with_alpha(px, cov as u32));
                    }
                });
            }
        }
    }

    /// A lively version of the picture's own average colour.
    fn dominant(&self) -> Color {
        let (mut r, mut g, mut b, mut n) = (0u64, 0u64, 0u64, 0u64);
        let step = ((self.sel.w.max(self.sel.h)) / 40).max(1) as usize;
        for y in (self.sel.y..self.sel.bottom()).step_by(step) {
            for x in (self.sel.x..self.sel.right()).step_by(step) {
                let p = self.base_at(pt(x, y));
                let (pr, pg, pb) = ((p >> 16) & 255, (p >> 8) & 255, p & 255);
                // Greys say little about the mood: count colourful pixels more.
                let w = (1 + pr.max(pg).max(pb) - pr.min(pg).min(pb)) as u64;
                r += pr as u64 * w;
                g += pg as u64 * w;
                b += pb as u64 * w;
                n += w;
            }
        }
        if n == 0 {
            return 0xFF6C8AE4;
        }
        let (h, s, _) = hsl(0xFF000000 | ((r / n) as u32) << 16 | ((g / n) as u32) << 8 | (b / n) as u32);
        from_hsl(if s < 6 { 215 } else { h }, 62, 62)
    }

    // ---- result ----------------------------------------------------------------------------------------

    /// The finished picture, at full physical resolution.
    pub fn render(&self) -> Image {
        let r = self.sel;
        let pad = if self.backdrop_on() { self.backdrop_pad() } else { 0 };
        let all = r.grow(pad);
        let mut img = Image::new(all.w, all.h);
        let mut c = Canvas::on(&mut img, pt(all.x, all.y));
        c.with_clip(r, |c| {
            c.clear(r, 0xFF000000);
            for s in &self.shots {
                c.blit(&s.img, pt(s.rect.x, s.rect.y));
            }
            self.paint_drawings(c, false);
        });
        if pad > 0 {
            self.paint_backdrop(&mut c);
        }
        img
    }

    /// The selection without any drawings, for recognition.
    pub fn plain(&self) -> Image {
        let r = self.sel;
        let mut img = Image::new(r.w, r.h);
        let mut c = Canvas::on(&mut img, pt(r.x, r.y));
        for s in &self.shots {
            c.blit(&s.img, pt(s.rect.x, s.rect.y));
        }
        img
    }
}

fn tool_of(k: &Kind) -> Tool {
    match k {
        Kind::Rect { .. } => Tool::Rect,
        Kind::Ellipse { .. } => Tool::Ellipse,
        Kind::Arrow { .. } => Tool::Arrow,
        Kind::Pen { .. } => Tool::Pen,
        Kind::Marker { .. } => Tool::Marker,
        Kind::Text { .. } => Tool::Text,
        Kind::Number { .. } => Tool::Number,
        Kind::Hide { .. } | Kind::HideBrush { .. } => Tool::Hide,
        Kind::Spotlight { .. } => Tool::Spotlight,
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

fn hsl(c: Color) -> (u32, u32, u32) {
    let (r, g, b) = (((c >> 16) & 255) as f32 / 255.0, ((c >> 8) & 255) as f32 / 255.0, (c & 255) as f32 / 255.0);
    let (hi, lo) = (r.max(g).max(b), r.min(g).min(b));
    let (l, d) = ((hi + lo) / 2.0, hi - lo);
    if d < 1e-6 {
        return (0, 0, (l * 100.0).round() as u32);
    }
    let s = d / (1.0 - (2.0 * l - 1.0).abs());
    let h = if hi == r {
        ((g - b) / d).rem_euclid(6.0)
    } else if hi == g {
        (b - r) / d + 2.0
    } else {
        (r - g) / d + 4.0
    };
    ((h * 60.0).round() as u32 % 360, (s * 100.0).round() as u32, (l * 100.0).round() as u32)
}

fn from_hsl(h: u32, s: u32, l: u32) -> Color {
    let (h, s, l) = (h as f32 / 60.0, s as f32 / 100.0, l as f32 / 100.0);
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let x = c * (1.0 - (h.rem_euclid(2.0) - 1.0).abs());
    let (r, g, b) = match h as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let m = l - c / 2.0;
    let q = |v: f32| ((v + m) * 255.0).round() as u32;
    0xFF000000 | q(r) << 16 | q(g) << 8 | q(b)
}

/// Diagonal blend between two neighbours of one tone.
fn gradient_at(r: Rect, tone: Color, p: Point) -> u32 {
    let (h, _, _) = hsl(tone);
    thread_local!(static ENDS: std::cell::Cell<(u32, Color, Color)> = const { std::cell::Cell::new((u32::MAX, 0, 0)) });
    let (_, a, b) = ENDS.with(|e| {
        if e.get().0 != h {
            e.set((h, from_hsl((h + 335) % 360, 70, 74), from_hsl((h + 25) % 360, 62, 55)));
        }
        e.get()
    });
    let t = ((p.x - r.x) as i64 * 255 / r.w.max(1) as i64 + (p.y - r.y) as i64 * 255 / r.h.max(1) as i64) / 2;
    mix(a, b, t.clamp(0, 255) as u32)
}

fn gradient(c: &mut Canvas, r: Rect, tone: Color) {
    let v = c.clip;
    for y in v.y..v.bottom() {
        let mut x = v.x;
        while x < v.right() {
            let p = gradient_at(r, tone, pt(x, y));
            c.clear(rect(x, y, 2, 1), p);
            x += 2;
        }
    }
}

/// Pixels currently on the canvas; black where it has none.
fn copy_of(c: &Canvas, r: Rect) -> Image {
    let mut img = Image::new(r.w, r.h);
    for y in 0..r.h {
        for (x, p) in img.row_mut(y).iter_mut().enumerate() {
            *p = c.get(pt(r.x + x as i32, r.y + y)) | 0xFF000000;
        }
    }
    img
}

/// Repaint the four corner slivers outside a rounded box with what is behind.
fn corners(c: &mut Canvas, r: Rect, rad: f32, behind: impl Fn(Point) -> u32) {
    let n = rad.ceil() as i32;
    let mut p = Path::new();
    p.rrect(r.x as f32, r.y as f32, r.right() as f32, r.bottom() as f32, rad, false);
    for q in [rect(r.x, r.y, n, n), rect(r.right() - n, r.y, n, n), rect(r.x, r.bottom() - n, n, n), rect(r.right() - n, r.bottom() - n, n, n)] {
        if !c.sees(q) {
            continue;
        }
        let mut cov = vec![0u8; (n * n) as usize];
        p.fill(q, |y, x0, x1, a| {
            let i = (y - q.y) * n - q.x;
            cov[(i + x0) as usize..(i + x1) as usize].fill(a);
        });
        for y in q.y..q.bottom() {
            for x in q.x..q.right() {
                let a = cov[((y - q.y) * n + x - q.x) as usize];
                if a < 255 {
                    c.fill_rect(rect(x, y, 1, 1), with_alpha(behind(pt(x, y)), 255 - a as u32));
                }
            }
        }
    }
}
