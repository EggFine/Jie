//! The window of the history: what was captured, by day, to find and use again.

use crate::canvas::{Canvas, mix, with_alpha};
use crate::field::{Field, Typed};
use crate::geom::{Point, Rect, pt, rect};
use crate::image::Image;
use crate::input::{Button, Cursor, Input, Key};
use crate::shelf::Info;
use crate::stops::{Kind, Stop, View};
use crate::text::Fonts;
use crate::ui::{ACCENT, Icon, icon, theme, tr};
use std::collections::HashMap;
use std::path::PathBuf;

/// Something to press.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Spot {
    Close,
    Search,
    /// A program's name: show only its pictures.
    App(usize),
    Pic(usize),
    Do(usize, Deed),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Deed {
    Edit,
    Copy,
    Pin,
    Save,
    Share,
    Delete,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Want {
    Close,
    Repaint,
    /// Do something with the picture of this number.
    Do(u64, Deed),
    /// The picture is being pulled out of the window.
    Drag(u64),
    /// Move the window.
    Move,
    CopyText,
    CutText,
    PasteText,
}

/// A day in words: the program knows the calendar.
pub type Day = String;

pub struct Gallery {
    pub scale: f32,
    pub size: (i32, i32),
    /// Newest first, each with its day and time of day.
    pub all: Vec<(Info, Day, String)>,
    pub small: HashMap<u64, Option<Image>>,
    pub hover: Option<Spot>,
    /// Sharing is there on this system.
    pub can_share: bool,
    pub note: String,
    search: Field,
    app: Option<String>,
    picked: Option<u64>,
    scroll: i32,
    press: Option<(Point, usize)>,
    /// Numbers in `all` that are shown.
    shown: Vec<usize>,
}

const TOP: f32 = 108.0;
const CELL: (f32, f32) = (212.0, 172.0);
const DAY: f32 = 38.0;

impl Gallery {
    pub fn new(scale: f32, size: (i32, i32), all: Vec<(Info, Day, String)>) -> Gallery {
        let hint = tr("按软件、标题、图里的字找", "Find by program, title or words");
        let mut search = Field::new("", hint);
        search.focus = true;
        let mut g = Gallery {
            scale,
            size,
            all,
            small: HashMap::new(),
            hover: None,
            can_share: false,
            note: String::new(),
            search,
            app: None,
            picked: None,
            scroll: 0,
            press: None,
            shown: Vec::new(),
        };
        g.sift();
        g
    }

    fn u(&self, v: f32) -> i32 {
        (v * self.scale).round() as i32
    }

    /// Choose what to show.
    fn sift(&mut self) {
        let ask = self.search.text.clone();
        let fits = |i: &&(Info, Day, String)| {
            // A day can be asked for as well.
            let day = |w: &str| i.1.contains(w);
            self.app.as_ref().is_none_or(|a| *a == i.0.app) && ask.split_whitespace().all(|w| i.0.matches(w) || day(w))
        };
        self.shown = self.all.iter().enumerate().filter(|i| fits(&i.1)).map(|i| i.0).collect();
        self.scroll = self.scroll.clamp(0, self.most());
    }

    /// The programs with the most pictures.
    fn apps(&self) -> Vec<(String, usize)> {
        let mut v: Vec<(String, usize)> = Vec::new();
        for (i, ..) in self.all.iter().filter(|i| !i.0.app.is_empty()) {
            match v.iter_mut().find(|a| a.0 == i.app) {
                Some(a) => a.1 += 1,
                None => v.push((i.app.clone(), 1)),
            }
        }
        crate::order(&mut v, |a| -(a.1 as i64));
        v
    }

    fn columns(&self) -> i32 {
        ((self.size.0 - self.u(36.0)) / self.u(CELL.0)).max(1)
    }

    /// Where every shown picture and every day's name is, from the top of the list.
    fn places(&self) -> (Vec<Rect>, Vec<(i32, usize)>, i32) {
        let n = self.columns();
        let left = self.u(18.0);
        let (w, h) = ((self.size.0 - 2 * left) / n, self.u(CELL.1));
        let (mut cells, mut days) = (Vec::with_capacity(self.shown.len()), Vec::new());
        let (mut y, mut x) = (0, 0);
        let mut day = "";
        for &i in &self.shown {
            if self.all[i].1 != day || cells.is_empty() {
                if x > 0 {
                    y += h;
                }
                x = 0;
                day = &self.all[i].1;
                days.push((y, i));
                y += self.u(DAY);
            } else if x == n {
                x = 0;
                y += h;
            }
            cells.push(rect(left + x * w, y, w, h));
            x += 1;
        }
        (cells, days, y + if self.shown.is_empty() { 0 } else { h } + self.u(12.0))
    }

    fn most(&self) -> i32 {
        (self.places().2 - (self.size.1 - self.u(TOP))).max(0)
    }

    fn list_area(&self) -> Rect {
        rect(0, self.u(TOP), self.size.0, self.size.1 - self.u(TOP))
    }

    /// The picture's place inside its cell.
    fn frame(&self, cell: Rect) -> Rect {
        rect(cell.x + self.u(6.0), cell.y, cell.w - self.u(12.0), cell.h - self.u(42.0))
    }

    fn cell(&self, n: usize) -> Option<Rect> {
        self.places().0.get(n).map(|r| r.offset(0, self.u(TOP) - self.scroll))
    }

    /// Where the recording of this number lies, if it is one.
    pub fn film(&self, id: u64) -> Option<PathBuf> {
        self.all.iter().find(|i| i.0.id == id).map(|i| &i.0.film).filter(|f| !f.is_empty()).map(PathBuf::from)
    }

    fn is_film(&self, n: usize) -> bool {
        self.shown.get(n).is_some_and(|i| !self.all[*i].0.film.is_empty())
    }

    fn deeds(&self, n: usize, cell: Rect) -> Vec<(Deed, Icon, Rect, &'static str)> {
        let f = self.frame(cell);
        let film = self.is_film(n);
        let mut all = vec![
            (Deed::Edit, Icon::Pen, tr("接着画", "Draw on it")),
            (Deed::Copy, Icon::Copy, tr("复制", "Copy")),
            (Deed::Pin, Icon::Pin, tr("贴在屏幕上", "Pin to the screen")),
            (Deed::Save, Icon::Save, tr("保存", "Save")),
            (Deed::Share, Icon::Share, tr("分享", "Share")),
            (Deed::Delete, Icon::Trash, tr("删掉", "Delete")),
        ];
        if film {
            all[0] = (Deed::Edit, Icon::Play, tr("打开，剪一剪", "Open and cut it"));
            all[3] = (Deed::Save, Icon::Folder, tr("打开所在的文件夹", "Show it in its folder"));
            all[5].2 = tr("从历史里拿掉，录像文件还在", "Take it out of the history; the file stays");
        }
        all.retain(|d| (d.0 != Deed::Share || self.can_share) && !(film && d.0 == Deed::Pin));
        let b = self.u(28.0);
        let x = f.center().x - all.len() as i32 * b / 2;
        let y = f.bottom() - b - self.u(8.0);
        all.into_iter().enumerate().map(|(i, d)| (d.0, d.1, rect(x + i as i32 * b, y, b, b), d.2)).collect()
    }

    fn search_rect(&self) -> Rect {
        let w = self.u(320.0).min(self.size.0 - self.u(250.0));
        rect(self.size.0 - self.u(56.0) - w, self.u(13.0), w, self.u(32.0))
    }

    fn app_parts(&self, f: &Fonts) -> Vec<(usize, Rect, String, bool)> {
        let mut x = self.u(24.0);
        let mut v = Vec::new();
        let all = (tr("全部", "All").to_string(), self.all.len());
        for (n, (name, count)) in std::iter::once(all).chain(self.apps()).enumerate() {
            let text = format!("{} {count}", f.fit(&name, 140.0 * self.scale, 13.0 * self.scale));
            let w = f.width(&text, 13.0 * self.scale) as i32 + self.u(22.0);
            if x + w > self.size.0 - self.u(24.0) {
                break;
            }
            let on = if n == 0 { self.app.is_none() } else { self.app.as_ref() == Some(&name) };
            v.push((n, rect(x, self.u(62.0), w, self.u(28.0)), text, on));
            x += w + self.u(6.0);
        }
        v
    }

    fn at(&self, p: Point, f: &Fonts) -> Option<Spot> {
        if rect(self.size.0 - self.u(46.0), self.u(12.0), self.u(34.0), self.u(34.0)).contains(p) {
            return Some(Spot::Close);
        }
        if self.search_rect().contains(p) {
            return Some(Spot::Search);
        }
        if p.y < self.u(TOP) {
            return self.app_parts(f).iter().find(|a| a.1.contains(p)).map(|a| Spot::App(a.0));
        }
        let q = pt(p.x, p.y - self.u(TOP) + self.scroll);
        let n = self.places().0.iter().position(|r| r.contains(q))?;
        let cell = self.cell(n)?;
        if matches!(self.hover, Some(Spot::Pic(m) | Spot::Do(m, _)) if m == n)
            && let Some(d) = self.deeds(n, cell).iter().find(|d| d.2.contains(p))
        {
            return Some(Spot::Do(n, d.0));
        }
        Some(Spot::Pic(n))
    }

    pub fn cursor(&self) -> Cursor {
        match self.hover {
            Some(Spot::Search) => Cursor::Text,
            Some(_) => Cursor::Hand,
            None => Cursor::Arrow,
        }
    }

    pub fn caret(&self, f: &Fonts) -> Rect {
        self.search.caret_rect(self.search_rect(), self.scale, f)
    }

    pub fn chosen(&self) -> &str {
        self.search.chosen()
    }

    pub fn cut(&mut self) {
        self.search.cut();
        self.sift();
    }

    fn id(&self, n: usize) -> Option<u64> {
        self.shown.get(n).map(|&i| self.all[i].0.id)
    }

    /// The list has changed on disk.
    pub fn refill(&mut self, all: Vec<(Info, Day, String)>) {
        self.all = all;
        self.hover = None;
        self.sift();
    }

    /// Forget a picture that is gone.
    pub fn remove(&mut self, id: u64) {
        // The next one is chosen, so that several can go one after the other.
        let n = self.shown.iter().position(|&i| self.all[i].0.id == id);
        self.all.retain(|i| i.0.id != id);
        self.small.remove(&id);
        self.sift();
        if self.picked == Some(id) {
            self.picked = n.and_then(|n| self.id(n.min(self.shown.len().saturating_sub(1))));
        }
        self.hover = None;
    }

    /// Pictures in view whose small versions are not here yet.
    pub fn needs(&mut self) -> Vec<u64> {
        let (cells, ..) = self.places();
        let (from, to) = (self.scroll - self.size.1, self.scroll + 2 * self.size.1);
        let near: Vec<u64> = cells.iter().zip(&self.shown).filter(|(r, _)| r.bottom() > from && r.y < to).map(|(_, &i)| self.all[i].0.id).collect();
        // What is far away goes again.
        self.small.retain(|id, _| near.contains(id));
        near.into_iter().filter(|id| !self.small.contains_key(id)).collect()
    }

    fn show(&mut self, n: usize) {
        let Some(r) = self.places().0.get(n).copied() else { return };
        let view = self.list_area().h;
        // With the name of the day above the first row.
        let up = r.y - self.u(DAY);
        self.scroll = self.scroll.min(up).max(r.bottom() - view).clamp(0, self.most());
    }

    pub fn input(&mut self, i: &Input, f: &Fonts) -> Option<Want> {
        match i {
            Input::Move(p, _) => {
                if let Some((from, n)) = self.press
                    && (p.x - from.x).abs().max((p.y - from.y).abs()) > self.u(5.0)
                {
                    self.press = None;
                    return self.id(n).map(Want::Drag);
                }
                let h = self.at(*p, f);
                (std::mem::replace(&mut self.hover, h) != h).then_some(Want::Repaint)
            }
            Input::Wheel { at, steps, .. } => {
                let to = (self.scroll - (steps * 90.0 * self.scale) as i32).clamp(0, self.most());
                if to == self.scroll {
                    return None;
                }
                self.scroll = to;
                self.hover = self.at(*at, f);
                Some(Want::Repaint)
            }
            Input::Down { at, button: Button::Left, clicks, .. } => {
                self.note.clear();
                self.hover = self.at(*at, f);
                match self.hover {
                    Some(Spot::Close) => Some(Want::Close),
                    Some(Spot::Search) => {
                        let r = self.search_rect();
                        self.search.input(i, r, self.scale, f);
                        Some(Want::Repaint)
                    }
                    Some(Spot::App(n)) => {
                        self.app = if n == 0 { None } else { self.apps().get(n - 1).map(|a| a.0.clone()) };
                        self.scroll = 0;
                        self.sift();
                        Some(Want::Repaint)
                    }
                    Some(Spot::Do(n, d)) => self.id(n).map(|id| Want::Do(id, d)),
                    Some(Spot::Pic(n)) => {
                        self.picked = self.id(n);
                        if *clicks >= 2 {
                            return self.picked.map(|id| Want::Do(id, Deed::Edit));
                        }
                        self.press = Some((*at, n));
                        Some(Want::Repaint)
                    }
                    None => (at.y < self.u(56.0)).then_some(Want::Move),
                }
            }
            Input::Up { .. } => {
                self.press = None;
                None
            }
            Input::Key(k, m) => {
                let n = self.picked.and_then(|id| self.shown.iter().position(|&i| self.all[i].0.id == id));
                let cols = self.columns() as usize;
                let to = match (k, n) {
                    (Key::Down, None) => Some(0),
                    // By the place on the screen: a day's last row may be short.
                    (Key::Down | Key::Up, Some(n)) => {
                        let (cells, ..) = self.places();
                        let (x, y) = (cells[n].x, cells[n].y);
                        let down = *k == Key::Down;
                        let rows = cells.iter().enumerate().filter(|(_, r)| if down { r.y > y } else { r.y < y });
                        let near = rows.min_by_key(|(_, r)| ((r.y - y).abs(), (r.x - x).abs())).map(|r| r.0);
                        near.or(Some(n))
                    }
                    (Key::Left, Some(n)) if self.search.text.is_empty() => Some(n.saturating_sub(1)),
                    (Key::Right, Some(n)) if self.search.text.is_empty() => Some((n + 1).min(self.shown.len() - 1)),
                    (Key::PageDown, n) => Some((n.unwrap_or(0) + cols * 3).min(self.shown.len().saturating_sub(1))),
                    (Key::PageUp, n) => Some(n.unwrap_or(0).saturating_sub(cols * 3)),
                    _ => None,
                };
                if let Some(to) = to {
                    self.picked = self.id(to);
                    self.show(to);
                    return Some(Want::Repaint);
                }
                if let Some(id) = self.picked.filter(|_| n.is_some()) {
                    match k {
                        Key::Enter => return Some(Want::Do(id, Deed::Edit)),
                        Key::Delete => return Some(Want::Do(id, Deed::Delete)),
                        Key::Char('c') if m.ctrl && self.search.chosen().is_empty() => return Some(Want::Do(id, Deed::Copy)),
                        Key::Char('s') if m.ctrl => return Some(Want::Do(id, Deed::Save)),
                        _ => {}
                    }
                }
                if *k == Key::Char('w') && m.ctrl {
                    return Some(Want::Close);
                }
                self.typed(i, f)
            }
            _ => self.typed(i, f),
        }
    }

    fn typed(&mut self, i: &Input, f: &Fonts) -> Option<Want> {
        let r = self.search_rect();
        Some(match self.search.input(i, r, self.scale, f) {
            Typed::Changed => {
                self.scroll = 0;
                self.sift();
                Want::Repaint
            }
            Typed::Esc if self.search.text.is_empty() => Want::Close,
            Typed::Esc => {
                self.search.set("");
                self.sift();
                Want::Repaint
            }
            Typed::Copy => Want::CopyText,
            Typed::Cut => Want::CutText,
            Typed::Paste => Want::PasteText,
            Typed::Nothing | Typed::Enter => Want::Repaint,
        })
    }

    pub fn paint(&self, c: &mut Canvas, f: &Fonts) {
        let t = theme();
        let s = self.scale;
        let o = pt(c.bounds.x, c.bounds.y);
        let all = c.bounds;
        c.fill_rect(all, t.panel);
        f.put(c, tr("历史", "History"), (o.x + self.u(24.0)) as f32, o.y + self.u(18.0), 17.0 * s, t.text);
        let sr = self.search_rect().offset(o.x, o.y);
        self.search.paint(c, sr, s, f, self.hover == Some(Spot::Search));
        let close = rect(all.right() - self.u(46.0), o.y + self.u(12.0), self.u(34.0), self.u(34.0));
        if self.hover == Some(Spot::Close) {
            c.fill_rrect(close, 8.0 * s, t.hover);
        }
        icon(c, Icon::Close, close, self.u(18.0), t.faint);
        for (n, r, text, on) in self.app_parts(f) {
            let r = r.offset(o.x, o.y);
            let hot = self.hover == Some(Spot::App(n));
            c.fill_rrect(
                r,
                r.h as f32 / 2.0,
                if on {
                    t.soft_accent
                } else if hot {
                    t.line
                } else {
                    t.hover
                },
            );
            f.put_centered(c, &text, r, 13.0 * s, if on { t.accent } else { t.text });
        }
        let list = self.list_area().offset(o.x, o.y);
        let (cells, days, total) = self.places();
        let shift = pt(list.x, list.y - self.scroll);
        c.with_clip(list, |c| {
            for (y, i) in &days {
                let text = &self.all[*i].1;
                f.put(c, text, (o.x + self.u(24.0)) as f32, shift.y + y + self.u(10.0), 13.5 * s, t.faint);
            }
            for (n, r) in cells.iter().enumerate() {
                let r = r.offset(shift.x, shift.y);
                if c.sees(r) {
                    self.paint_cell(c, f, n, r, o);
                }
            }
            if self.shown.is_empty() {
                let text = if self.all.is_empty() {
                    tr("还没有图。截一张，它就会出现在这里", "Nothing yet. Take a screenshot and it shows up here")
                } else {
                    tr("没找到", "Nothing found")
                };
                f.put_centered(c, text, rect(list.x, list.y, list.w, self.u(260.0)), 14.0 * s, t.faint);
            }
            if total > list.h {
                let h = (list.h * list.h / total).max(self.u(30.0));
                let y = list.y + (list.h - h) * self.scroll / (total - list.h).max(1);
                c.fill_rrect(rect(list.right() - self.u(8.0), y, self.u(4.0), h), 2.0 * s, mix(t.panel, t.text, 60));
            }
        });
        if !self.note.is_empty() {
            let w = f.width(&self.note, 13.0 * s) as i32 + self.u(28.0);
            let r = rect(all.center().x - w / 2, all.bottom() - self.u(50.0), w, self.u(32.0));
            c.fill_rrect(r, 8.0 * s, t.accent);
            f.put_centered(c, &self.note, r, 13.0 * s, t.on_accent);
        }
        c.frame(all, 1, mix(t.panel, t.text, 45));
    }

    fn paint_cell(&self, c: &mut Canvas, f: &Fonts, n: usize, cell: Rect, o: Point) {
        let t = theme();
        let s = self.scale;
        let (info, _, time) = &self.all[self.shown[n]];
        let fr = self.frame(cell);
        let hot = matches!(self.hover, Some(Spot::Pic(m) | Spot::Do(m, _)) if m == n);
        c.fill_rrect(fr, 8.0 * s, t.hover);
        if let Some(Some(pic)) = self.small.get(&info.id) {
            let room = fr.grow(-self.u(6.0));
            let k = (room.w as f32 / pic.w as f32).min(room.h as f32 / pic.h as f32).min(s);
            let (w, h) = (((pic.w as f32 * k) as i32).max(1), ((pic.h as f32 * k) as i32).max(1));
            let small = if (w, h) == (pic.w, pic.h) { pic.clone() } else { pic.resized(w, h) };
            c.blend(&small, pt(fr.center().x - w / 2, fr.center().y - h / 2), 255);
        }
        if hot || self.picked == Some(info.id) {
            c.stroke_rrect(fr, 8.0 * s, 2.0 * s, if self.picked == Some(info.id) { ACCENT } else { mix(t.panel, t.text, 60) });
        }
        let name = [info.title.as_str(), info.app.as_str(), tr("桌面", "Desktop")].into_iter().find(|n| !n.is_empty()).unwrap_or_default();
        let w = (cell.w - self.u(24.0)) as f32;
        f.put(c, &f.fit(name, w, 12.5 * s), (fr.x + self.u(2.0)) as f32, fr.bottom() + self.u(3.0), 12.5 * s, t.text);
        let more = if info.film.is_empty() {
            format!("{time}  {} × {}", info.w, info.h)
        } else {
            let text = crate::film::clock(info.long);
            let w = f.width(&text, 11.5 * s) as i32 + self.u(28.0);
            let b = rect(fr.x + self.u(8.0), fr.y + self.u(8.0), w, self.u(20.0));
            c.fill_rrect(b, 6.0 * s, 0xB0000000);
            icon(c, Icon::Play, rect(b.x + self.u(4.0), b.y, self.u(14.0), b.h), self.u(13.0), 0xFFFF_FFFF);
            f.put(c, &text, (b.x + self.u(20.0)) as f32, b.y + (b.h - f.metrics(11.5 * s).1 as i32) / 2, 11.5 * s, 0xFFFF_FFFF);
            format!("{time}  {} × {}", info.w, info.h)
        };
        f.put(c, &more, (fr.x + self.u(2.0)) as f32, fr.bottom() + self.u(19.0), 11.5 * s, t.faint);
        if !hot {
            return;
        }
        let deeds = self.deeds(n, cell);
        let bed = deeds.iter().fold(Rect::EMPTY, |a, d| a.union(&d.2)).grow(self.u(3.0));
        c.fill_rrect(bed, 8.0 * s, with_alpha(t.panel, 244));
        c.stroke_rrect(bed, 8.0 * s, 1.0, t.line);
        let _ = o;
        for (d, ic, r, tip) in deeds {
            let on = self.hover == Some(Spot::Do(n, d));
            if on {
                c.fill_rrect(r, 6.0 * s, t.hover);
                let w = f.width(tip, 12.0 * s) as i32 + self.u(16.0);
                let b = rect((r.center().x - w / 2).max(c.bounds.x), bed.y - self.u(28.0), w, self.u(24.0));
                c.fill_rrect(b, 6.0 * s, t.text);
                f.put_centered(c, tip, b, 12.0 * s, t.panel);
            }
            icon(c, ic, r, self.u(16.0), if d == Deed::Delete && on { 0xFFE5484D } else { t.text });
        }
    }
}

impl View for Gallery {
    fn stops(&self, f: &Fonts) -> Vec<Stop> {
        let mut v = vec![Stop::new(Kind::Field, self.search_rect(), self.search.hint).value(&self.search.text).here(self.picked.is_none())];
        v.extend(self.app_parts(f).into_iter().map(|(_, r, text, on)| Stop::new(Kind::Choice, r, text).on(on)));
        let room = self.list_area();
        for (n, &i) in self.shown.iter().enumerate() {
            let Some(cell) = self.cell(n).filter(|c| c.intersects(&room)) else { continue };
            let (info, day, time) = &self.all[i];
            let name = [&info.app, &info.title].into_iter().filter(|t| !t.is_empty()).map(String::as_str).collect::<Vec<_>>().join(", ");
            let size = format!("{day} {time}  {} × {}", info.w, info.h);
            let picked = self.picked == Some(info.id);
            // One of them is what the Tab key stops at; the arrows go to the others.
            let first = self.picked.is_none() && v.iter().all(|s: &Stop| s.kind != Kind::Picture);
            let kind = if picked || first { Kind::Picture } else { Kind::Row };
            v.push(
                Stop::new(kind, self.frame(cell), if name.is_empty() { tr("图片", "Pictures").into() } else { name })
                    .value(size)
                    .on(picked)
                    .here(picked),
            );
            if picked {
                v.extend(self.deeds(n, cell).into_iter().map(|d| Stop::new(Kind::Button, d.2, d.3)));
            }
        }
        if self.shown.is_empty() {
            let text = if self.all.is_empty() {
                tr("还没有图。截一张，它就会出现在这里", "Nothing yet. Take a screenshot and it shows up here")
            } else {
                tr("没找到", "Nothing found")
            };
            v.push(Stop::new(Kind::Text, room, text));
        }
        if !self.note.is_empty() {
            v.push(Stop::new(Kind::Text, rect(room.x, room.bottom() - self.u(40.0), room.w, self.u(40.0)), &self.note));
        }
        v.push(Stop::new(Kind::Button, rect(self.size.0 - self.u(46.0), self.u(12.0), self.u(34.0), self.u(34.0)), tr("关闭", "Close")));
        v
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::input::Mods;

    fn some(n: u64) -> Gallery {
        let one = |i: u64| {
            let app = ["Firefox", "终端", ""][i as usize % 3];
            let info = Info { id: 1000 - i, w: 800, h: 600, app: app.into(), title: format!("no {i}"), ..Info::default() };
            (info, format!("1 月 {} 日", 30 - i / 7), "14:05".to_string())
        };
        Gallery::new(1.0, (900, 620), (0..n).map(one).collect())
    }

    #[test]
    fn finding_and_choosing() {
        let f = Fonts::new([]);
        let m = Mods::default();
        let mut g = some(40);
        let key = |g: &mut Gallery, k| g.input(&Input::Key(k, m), &f);
        assert_eq!(g.columns(), 4);
        key(&mut g, Key::Down);
        assert_eq!(g.picked, Some(1000));
        // Seven to a day: two rows, the second with three.
        key(&mut g, Key::Right);
        key(&mut g, Key::Right);
        key(&mut g, Key::Right);
        key(&mut g, Key::Down);
        assert_eq!(g.picked, Some(1000 - 6));
        assert_eq!(key(&mut g, Key::Enter), Some(Want::Do(994, Deed::Edit)));
        g.remove(994);
        assert_eq!(g.picked, Some(993));
        assert_eq!(g.input(&Input::Text("终端 no".into()), &f), Some(Want::Repaint));
        assert_eq!(g.shown.len(), 13);
        assert_eq!(key(&mut g, Key::Esc), Some(Want::Repaint));
        assert_eq!(key(&mut g, Key::Esc), Some(Want::Close));
        // Far down the list, and what has to be loaded there.
        for _ in 0..30 {
            key(&mut g, Key::Down);
        }
        assert!(g.scroll > 0 && g.scroll <= g.most());
        assert!(!g.needs().contains(&1000));
        assert!(g.needs().contains(&g.picked.unwrap()));
    }

    #[test]
    fn pressing_and_pulling() {
        let f = Fonts::new([]);
        let m = Mods::default();
        let mut g = some(5);
        let p = g.cell(1).unwrap().center();
        g.input(&Input::Move(p, m), &f);
        let d = g.deeds(1, g.cell(1).unwrap())[1].2.center();
        g.input(&Input::Move(d, m), &f);
        let down = |at, clicks| Input::Down { at, button: Button::Left, clicks, mods: m };
        assert_eq!(g.input(&down(d, 1), &f), Some(Want::Do(999, Deed::Copy)));
        g.input(&down(p - pt(0, 50), 1), &f);
        assert_eq!(g.input(&Input::Move(p, m), &f), Some(Want::Drag(999)));
        assert!(some(0).input(&down(pt(400, 300), 1), &f).is_none());
    }
}
