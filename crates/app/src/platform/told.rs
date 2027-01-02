//! What a screen reader was told last, and what there is to tell it now. The same on every
//! system; only how it is asked and told differs.

use super::{Spoken, WinId};
use jie_core::stops::{Kind, Stop};

#[derive(Default)]
pub struct Told {
    pub wins: Vec<Window>,
    /// What the keys go to.
    pub focus: Option<Place>,
    count: u32,
}

pub struct Window {
    /// What is in it is known by this as well: another number once it is not the same.
    pub set: u32,
    pub is: Spoken,
}

/// Something in a window: the window, the number of its set, and which one it is.
pub type Place = (WinId, u32, usize);

// Each system needs only some of it.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub enum News {
    Open(WinId),
    /// With the number that it had.
    Gone(WinId, usize),
    /// Other things are in this window.
    Other(WinId),
    Name(Place),
    /// Switched on or off, or chosen.
    Mark(Place),
    /// A slider.
    Slid(Place),
    /// The text in a field, and what it was.
    Typed(Place, String),
    /// Where the keys went to before, and where they go now.
    Focus(Option<Place>, Option<Place>),
}

/// Fields, sliders and lists that open have a place of their own for the value.
pub fn name(s: &Stop) -> String {
    match s.kind {
        Kind::Field | Kind::Slider | Kind::Drop => s.name.clone(),
        _ if s.value.is_empty() => s.name.clone(),
        _ => format!("{}, {}", s.name, s.value),
    }
}

impl Told {
    pub fn window(&self, w: WinId) -> Option<&Window> {
        self.wins.iter().find(|x| x.is.win == w)
    }

    pub fn stop(&self, (w, set, n): Place) -> Option<&Stop> {
        self.window(w).filter(|w| w.set == set)?.is.stops.get(n)
    }

    pub fn update(&mut self, all: Vec<Spoken>) -> Vec<News> {
        let mut news = Vec::new();
        let old = std::mem::take(&mut self.wins);
        for (n, w) in old.iter().enumerate().filter(|(_, w)| !all.iter().any(|a| a.win == w.is.win)) {
            news.push(News::Gone(w.is.win, n));
        }
        for is in all {
            let was = old.iter().find(|w| w.is.win == is.win);
            // A field keeps its place while its name or what it shows changes.
            let alike = |a: &Stop, b: &Stop| a.kind == b.kind && (a.name == b.name || b.here);
            let same = was.filter(|w| w.is.stops.len() == is.stops.len() && w.is.stops.iter().zip(&is.stops).all(|(a, b)| alike(a, b)));
            match (was, same) {
                (_, Some(w)) => Self::compare(w, &is, &mut news),
                (Some(_), None) => news.push(News::Other(is.win)),
                (None, None) => news.push(News::Open(is.win)),
            }
            self.count += same.is_none() as u32;
            self.wins.push(Window { set: same.map_or(self.count, |w| w.set), is });
        }
        let now = self.wins.iter().rev().find_map(|w| Some((w.is.win, w.set, w.is.focus?)));
        if now != self.focus {
            news.push(News::Focus(self.focus, now));
            self.focus = now;
        }
        news
    }

    fn compare(was: &Window, now: &Spoken, news: &mut Vec<News>) {
        for (n, (a, b)) in was.is.stops.iter().zip(&now.stops).enumerate() {
            let at = (now.win, was.set, n);
            if name(a) != name(b) {
                news.push(News::Name(at));
            }
            if a.on != b.on {
                news.push(News::Mark(at));
            }
            if let (Some(x), Some(y)) = (a.track, b.track)
                && x.2 != y.2
            {
                news.push(News::Slid(at));
            } else if matches!(b.kind, Kind::Field | Kind::Drop | Kind::Slider) && a.value != b.value {
                news.push(News::Typed(at, a.value.clone()));
            }
        }
    }
}
