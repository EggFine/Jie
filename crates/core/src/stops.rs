//! What is in a window, as a list: the Tab key walks through it, and a screen reader is told
//! of it. Both press things by clicking on them, so every window has to do it only once.

use crate::canvas::Canvas;
use crate::geom::{Point, Rect, pt, rect};
use crate::text::Fonts;
use crate::ui::theme;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    /// Only to be read.
    Text,
    Button,
    Toggle,
    /// One of several that stand side by side.
    Choice,
    Field,
    Slider,
    /// Opens a list.
    Drop,
    Tab,
    /// In a list or a menu.
    Row,
    Picture,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Stop {
    pub r: Rect,
    pub kind: Kind,
    pub name: String,
    pub value: String,
    /// What else there is to say about it.
    pub help: String,
    pub on: bool,
    /// Cannot be pressed now.
    pub off: bool,
    /// Where the window itself has its attention: a field being typed into, a marked row.
    pub here: bool,
    /// Left and right end of a slider, and how far along it is.
    pub track: Option<(i32, i32, f32)>,
}

impl Stop {
    pub fn new(kind: Kind, r: Rect, name: impl Into<String>) -> Stop {
        Stop { r, kind, name: name.into(), value: String::new(), help: String::new(), on: false, off: false, here: false, track: None }
    }

    pub fn on(self, on: bool) -> Stop {
        Stop { on, ..self }
    }

    pub fn off(self, off: bool) -> Stop {
        Stop { off, ..self }
    }

    pub fn here(self, here: bool) -> Stop {
        Stop { here, ..self }
    }

    pub fn value(self, v: impl Into<String>) -> Stop {
        Stop { value: v.into(), ..self }
    }

    pub fn help(self, v: impl Into<String>) -> Stop {
        Stop { help: v.into(), ..self }
    }

    /// The Tab key stops here.
    fn walks(&self) -> bool {
        !self.off && !matches!(self.kind, Kind::Text | Kind::Row)
    }

    /// Where a click presses it. A field gets its caret at the end.
    pub fn spot(&self) -> Point {
        match (self.kind, self.track) {
            (Kind::Field, _) => pt(self.r.right() - 2, self.r.center().y),
            (_, Some((a, b, v))) => pt(a + ((b - a) as f32 * v).round() as i32, self.r.center().y),
            _ => self.r.center(),
        }
    }

    /// What the ring goes around.
    pub fn outline(&self) -> Rect {
        let pad = self.r.h / 3;
        self.track.map_or(self.r, |(a, b, _)| rect(a - pad, self.r.y, b - a + 2 * pad, self.r.h))
    }

    /// The same a step further along.
    pub fn slid(&self, by: f32) -> Option<Point> {
        let (a, b, v) = self.track?;
        Some(pt(a + ((b - a) as f32 * (v + by).clamp(0.0, 1.0)).round() as i32, self.r.center().y))
    }
}

/// A window that can tell what is in it.
pub trait View {
    /// In the order of reading, each at its place in the window.
    fn stops(&self, f: &Fonts) -> Vec<Stop>;
}

/// Where the Tab key has got to.
#[derive(Clone, Debug)]
pub struct Ring {
    pub at: Stop,
}

impl Ring {
    /// From here to the next one, or to the first.
    pub fn step(now: Option<&Ring>, all: &[Stop], back: bool) -> Option<Ring> {
        let walk: Vec<&Stop> = all.iter().filter(|s| s.walks()).collect();
        let n = walk.len();
        let old = now.and_then(|r| r.find(all)).and_then(|i| walk.iter().position(|s| std::ptr::eq(*s, &all[i])));
        let old = old.or_else(|| walk.iter().position(|s| s.here));
        let next = match (old, back) {
            _ if n == 0 => return None,
            (Some(i), false) => (i + 1) % n,
            (Some(i), true) => (i + n - 1) % n,
            (None, false) => 0,
            (None, true) => n - 1,
        };
        Some(Ring { at: walk[next].clone() })
    }

    /// It among what is there by now: pressing something may have changed the rest.
    pub fn find(&self, all: &[Stop]) -> Option<usize> {
        // There is only one of these, and the arrows go from picture to picture.
        if self.at.kind == Kind::Picture {
            return all.iter().position(|s| s.kind == Kind::Picture);
        }
        let far = |s: &Stop| {
            let d = s.r.center() - self.at.r.center();
            // The same words weigh more than the same place.
            d.x.abs() + d.y.abs() + if s.name == self.at.name { 0 } else { 2000 }
        };
        let same = all.iter().enumerate().filter(|(_, s)| s.kind == self.at.kind && s.walks());
        same.min_by_key(|(_, s)| far(s)).filter(|(_, s)| far(s) < 2400).map(|s| s.0)
    }

    /// The next one that way; `to` is a step of one to a side, or up or down.
    pub fn toward(&self, all: &[Stop], to: Point) -> Option<Ring> {
        let me = self.at.r;
        // How far ahead it begins, and how far off to the side it stays.
        let gap = |a: i32, b: i32, c: i32, d: i32| (c - b).max(a - d).max(0);
        let far = |r: &Rect| {
            let d = r.center() - me.center();
            let (ahead, off) = match to.x {
                0 => (d.y * to.y, gap(me.x, me.right(), r.x, r.right())),
                _ => (d.x * to.x, gap(me.y, me.bottom(), r.y, r.bottom())),
            };
            (ahead > 2 && ahead > off).then_some(ahead + off * 3)
        };
        let ways = all.iter().filter(|s| s.walks()).filter_map(|s| Some((far(&s.r)?, s)));
        ways.min_by_key(|w| w.0).map(|w| Ring { at: w.1.clone() })
    }
}

/// Not in the colour that says something is chosen: this only says where the keys go.
pub fn paint_ring(c: &mut Canvas, r: Rect, s: f32) {
    let t = theme();
    let r = r.grow((2.0 * s).round() as i32).intersect(&rect(c.bounds.x, c.bounds.y, c.bounds.w, c.bounds.h).grow(-1));
    c.stroke_rrect(r, 8.0 * s, 3.6 * s, t.panel);
    c.stroke_rrect(r, 8.0 * s, 2.0 * s, t.text);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn three() -> Vec<Stop> {
        let b = |k, x, name: &str| Stop::new(k, rect(x, 0, 30, 30), name);
        vec![
            b(Kind::Text, 0, "A"),
            b(Kind::Button, 40, "B"),
            b(Kind::Choice, 80, "C"),
            b(Kind::Choice, 120, "D"),
            b(Kind::Button, 160, "E").off(true),
        ]
    }

    #[test]
    fn walks_round_and_round() {
        let all = three();
        let names = |back| {
            let mut r = None;
            (0..4)
                .map(|_| {
                    r = Ring::step(r.as_ref(), &all, back);
                    r.as_ref().unwrap().at.name.clone()
                })
                .collect::<String>()
        };
        assert_eq!((names(false), names(true)), ("BCDB".into(), "DCBD".into()));
        let c = Ring { at: all[2].clone() };
        let to = |x, y| c.toward(&all, pt(x, y)).map(|r| r.at.name);
        assert_eq!((to(1, 0), to(-1, 0)), (Some("D".into()), Some("B".into())));
        assert_eq!((to(0, 1), to(0, -1)), (None, None));
    }

    #[test]
    fn stays_with_what_it_was_on() {
        let c = Ring { at: three()[2].clone() };
        // One more came before it, and everything moved along.
        let mut all = three();
        all.iter_mut().for_each(|s| s.r.x += 40);
        all.insert(0, Stop::new(Kind::Choice, rect(80, 0, 30, 30), "X"));
        assert_eq!(all[c.find(&all).unwrap()].name, "C");
        assert!(c.find(&three()[..2]).is_none());
    }
}
