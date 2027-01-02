//! Small windows on desktops that place every Wayland window themselves, as GNOME does: bars,
//! frames and rings have to lie where they belong, above the others. Windows of the older
//! kind may still do that there, so these few are opened by way of X.

use crate::app::App;
use crate::platform::x11::X11;
use crate::platform::{Backend, Event, Paint, Result, Role, WinId};
use jie_core::canvas::Canvas;
use jie_core::geom::{Point, Rect, pt, rect};
use jie_core::image::Image;
use jie_core::input::{Cursor, Input};
use std::collections::HashMap;
use std::os::fd::RawFd;
use std::path::Path;

struct Win {
    r: Rect,
    img: Image,
}

/// A screen: its patch in our coordinates, and in those of X.
#[derive(Clone, Copy)]
struct Pair(Rect, Rect);

impl Pair {
    fn there(&self, r: Rect) -> Rect {
        let Pair(a, b) = self;
        if a.w == b.w {
            return r.offset(b.x - a.x, b.y - a.y);
        }
        let k = b.w as f64 / a.w as f64;
        let n = |v: i32| (v as f64 * k).round() as i32;
        rect(b.x + n(r.x - a.x), b.y + n(r.y - a.y), n(r.w).max(1), n(r.h).max(1))
    }

    fn back(&self, p: Point) -> Point {
        let Pair(a, b) = self;
        let k = a.w as f64 / b.w as f64;
        pt(a.x + ((p.x - b.x) as f64 * k) as i32, a.y + ((p.y - b.y) as f64 * k) as i32)
    }
}

pub struct Beside {
    x: X11,
    wins: HashMap<WinId, Win>,
    outs: Vec<Pair>,
}

impl Beside {
    /// `outs` are our screens.
    pub fn new(mut outs: Vec<Rect>) -> Result<Beside> {
        let x = X11::beside()?;
        let mut there = x.monitors();
        if there.len() != outs.len() {
            return Err("X sees other screens".into());
        }
        // Scaled or not, they lie in the same order.
        outs.sort_by_key(|r| (r.x, r.y));
        there.sort_by_key(|r| (r.x, r.y));
        Ok(Beside { x, wins: HashMap::new(), outs: outs.into_iter().zip(there).map(|(a, b)| Pair(a, b)).collect() })
    }

    pub fn has(&self, id: WinId) -> bool {
        self.wins.contains_key(&id)
    }

    pub fn is_empty(&self) -> bool {
        self.wins.is_empty()
    }

    pub fn fd(&self) -> RawFd {
        self.x.fd()
    }

    fn out(&self, p: Point) -> Pair {
        *self.outs.iter().find(|o| o.0.contains(p)).unwrap_or(&self.outs[0])
    }

    pub fn open(&mut self, role: Role, r: Rect) -> Result<WinId> {
        let id = self.x.open(role, self.out(r.center()).there(r))?;
        self.wins.insert(id, Win { r, img: Image::new(r.w.max(1), r.h.max(1)) });
        self.x.flush();
        Ok(id)
    }

    pub fn close(&mut self, id: WinId) {
        self.wins.remove(&id);
        self.x.close(id);
        self.x.flush();
    }

    pub fn place(&mut self, id: WinId, r: Rect) {
        let to = self.out(r.center()).there(r);
        let Some(w) = self.wins.get_mut(&id) else { return };
        if (w.r.w, w.r.h) != (r.w, r.h) {
            w.img = Image::new(r.w.max(1), r.h.max(1));
        }
        w.r = r;
        self.x.place(id, to);
        self.x.flush();
    }

    pub fn paint(&mut self, id: WinId, areas: &[Rect], f: Paint) {
        let Some(r) = self.wins.get(&id).map(|w| w.r) else { return };
        let pair = self.out(r.center());
        let Some(w) = self.wins.get_mut(&id) else { return };
        for a in areas {
            let mut c = Canvas::on(&mut w.img, pt(r.x, r.y));
            c.clip = a.intersect(&r);
            f(&mut c);
        }
        let to = pair.there(r);
        let same = (to.w, to.h) == (w.img.w, w.img.h);
        let small = if same { None } else { Some(w.img.resized(to.w, to.h)) };
        let img = small.as_ref().unwrap_or(&w.img);
        let areas: Vec<Rect> = if same { areas.iter().map(|a| pair.there(a.intersect(&r))).collect() } else { vec![to] };
        self.x.paint(id, &areas, &mut |c| c.blit(img, pt(to.x, to.y)));
    }

    pub fn cursor(&mut self, id: WinId, c: Cursor) {
        self.x.cursor(id, c);
        self.x.flush();
    }

    pub fn click_through(&mut self, id: WinId, on: bool) {
        self.x.click_through(id, on);
        self.x.flush();
    }

    pub fn focus(&mut self, id: WinId, on: bool) {
        self.x.focus(id, on);
        self.x.flush();
    }

    pub fn opacity(&mut self, id: WinId, a: f32) {
        self.x.opacity(id, a);
        self.x.flush();
    }

    pub fn drag_out(&mut self, id: WinId, f: &Path, small: &Image) -> bool {
        self.x.drag_out(id, f, small)
    }

    /// What has happened in these windows, in our coordinates.
    pub fn read(&mut self, app: &App) -> Result<Vec<Event>> {
        let mut all = Vec::new();
        self.x.read_events()?;
        while let Some(e) = self.x.next(app) {
            let Event::Input(id, i) = e else { continue };
            if !self.has(id) {
                continue;
            }
            let back = |p: Point| self.outs.iter().find(|o| o.1.contains(p)).unwrap_or(&self.outs[0]).back(p);
            all.push(Event::Input(
                id,
                match i {
                    Input::Move(p, m) => Input::Move(back(p), m),
                    Input::Down { at, button, clicks, mods } => Input::Down { at: back(at), button, clicks, mods },
                    Input::Up { at, button, mods } => Input::Up { at: back(at), button, mods },
                    Input::Wheel { at, steps, mods } => Input::Wheel { at: back(at), steps, mods },
                    i => i,
                },
            ));
        }
        self.x.flush();
        Ok(all)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn there_and_back() {
        let p = Pair(rect(0, 0, 2560, 1600), rect(100, 0, 1280, 800));
        assert_eq!(p.there(rect(200, 100, 50, 40)), rect(200, 50, 25, 20));
        assert_eq!(p.back(pt(200, 50)), pt(200, 100));
        let p = Pair(rect(0, 0, 1280, 800), rect(0, 10, 1280, 800));
        assert_eq!(p.there(rect(5, 6, 7, 8)), rect(5, 16, 7, 8));
    }
}
