//! The Tab key goes from button to button in every window of Jie. It presses them the way the
//! pointer does, so that nothing has to be done twice.

use super::*;
use jie_core::canvas::Canvas;
use jie_core::stops::{Kind, Ring, Stop, View, paint_ring};

pub(super) struct Walk {
    win: WinId,
    ring: Ring,
    /// On the desktop; none while what it was on is not to be seen.
    at: Option<Rect>,
    scale: f32,
    /// The space bar pressed something, and may still be typed as a letter.
    spaced: bool,
}

/// What a window says is in it, where that lies on the desktop, and its scale.
pub(super) type Seen = (Vec<Stop>, Point, f32);

impl App {
    pub(super) fn seen(&self, w: WinId) -> Option<Seen> {
        let f = &*self.fonts;
        let of = |id: WinId, v: &dyn View, r: Rect, s: f32| (id == w).then(|| (v.stops(f), pt(r.x, r.y), s));
        let one = [
            self.popup.as_ref().and_then(|p| of(p.win, &p.menu, p.r, p.menu.scale)),
            self.settings.as_ref().and_then(|s| of(s.id, &s.view, s.r, s.view.scale)),
            self.cutting.as_ref().and_then(|s| of(s.win.id, &s.win.view, s.win.r, s.win.view.scale)),
            self.gallery.as_ref().and_then(|s| of(s.id, &s.view, s.r, s.view.scale)),
            self.corner.as_ref().and_then(|s| of(s.win, &s.card, s.r, s.card.scale)),
            self.scrolling.as_ref().and_then(|s| of(s.panel, &s.view, s.panel_at, s.view.scale)),
            self.filming.as_ref().and_then(|s| s.bar.and_then(|(id, r)| of(id, &s.view, r, s.view.scale))),
        ];
        one.into_iter().flatten().next().or_else(|| {
            let s = self.session.as_ref()?;
            let r = s.wins.iter().find(|x| x.0 == w)?.1;
            let o = s.editor.origin().map_or(pt(0, 0), |o| pt(r.x, r.y) - o);
            Some((s.editor.stops(f), o, s.editor.scale()))
        })
    }

    /// Some windows need the Tab key themselves, for now.
    fn walks(&self, w: WinId) -> bool {
        let listens = self.settings.as_ref().is_some_and(|s| s.id == w && s.view.listening.is_some());
        let busy = self.session.as_ref().is_some_and(|s| s.wins.iter().any(|x| x.0 == w) && !s.editor.walks());
        let menu = self.popup.as_ref().is_some_and(|p| p.win == w);
        !listens && !busy && !menu
    }

    /// The keys that go from one to the next and press them. False if the window is to have it.
    pub(super) fn walk(&mut self, b: &mut dyn Backend, w: WinId, i: &Input) -> bool {
        let spaced = self.walk.as_mut().is_some_and(|k| std::mem::take(&mut k.spaced));
        if matches!(i, Input::Move(..) | Input::Up { .. } | Input::Lift(_)) || !self.walks(w) {
            return false;
        }
        let now = self.walk.as_ref().filter(|k| k.win == w && k.at.is_some()).map(|k| k.ring.clone());
        let kind = now.as_ref().map(|r| r.at.kind);
        let writes = matches!(kind, None | Some(Kind::Field));
        match i {
            Input::Down { .. } => self.unring(b),
            Input::Text(t) if !writes && t == " " => {
                if !spaced {
                    self.press(b, w, now.unwrap().at.spot());
                }
                return true;
            }
            // Typed on: that goes into a field, where the eye is now.
            Input::Text(_) | Input::Preedit(..) if !writes => self.unring(b),
            Input::Key(k, m) if !m.ctrl && !m.alt => {
                let Some((all, ..)) = self.seen(w) else { return false };
                match (k, now) {
                    (Key::Tab, now) => {
                        if let Some(r) = Ring::step(now.as_ref(), &all, m.shift) {
                            self.ring_on(b, w, r);
                        }
                        return true;
                    }
                    (Key::Esc, Some(_)) if self.session.is_some() => {
                        self.unring(b);
                        return true;
                    }
                    (Key::Enter | Key::Space, Some(r)) if !writes && kind != Some(Kind::Picture) && r.at.track.is_none() => {
                        // The line of time is not one to press.
                        if kind == Some(Kind::Slider) {
                            return false;
                        }
                        self.press(b, w, r.at.spot());
                        if let Some(k) = &mut self.walk {
                            k.spaced = true;
                        }
                        return true;
                    }
                    (Key::Left | Key::Right | Key::Up | Key::Down, Some(r)) if !writes && kind != Some(Kind::Picture) => {
                        let to = match k {
                            Key::Left => pt(-1, 0),
                            Key::Right => pt(1, 0),
                            Key::Up => pt(0, -1),
                            _ => pt(0, 1),
                        };
                        if to.x != 0 && kind == Some(Kind::Slider) {
                            let at = r.find(&all).and_then(|n| all[n].slid(to.x as f32 * 0.05));
                            return at.map(|at| self.press(b, w, at)).is_some();
                        }
                        if let Some(r) = r.toward(&all, to) {
                            self.ring_on(b, w, r);
                        }
                        return true;
                    }
                    _ => {}
                }
            }
            _ => {}
        }
        false
    }

    /// Click there, as if the pointer were.
    pub(super) fn press(&mut self, b: &mut dyn Backend, w: WinId, at: Point) {
        let Some((_, o, _)) = self.seen(w) else { return };
        let (at, mods) = (at + o, Mods::default());
        self.put_in(b, w, Input::Move(at, mods));
        self.put_in(b, w, Input::Down { at, button: Button::Left, clicks: 1, mods });
        self.put_in(b, w, Input::Up { at, button: Button::Left, mods });
    }

    fn ring_on(&mut self, b: &mut dyn Backend, w: WinId, ring: Ring) {
        let Some((_, o, scale)) = self.seen(w) else { return };
        if let Some(s) = self.settings.as_mut().filter(|s| s.id == w)
            && let Some(wish) = s.view.leave_field()
        {
            self.grant(b, wish);
        }
        let stop = ring.at.clone();
        self.walk = Some(Walk { win: w, ring, at: None, scale, spaced: false });
        // Under the pointer it lights up and says what it does. Some want to be chosen first.
        if matches!(stop.kind, Kind::Field | Kind::Picture) && !stop.here {
            self.press(b, w, stop.spot());
        } else {
            self.put_in(b, w, Input::Move(stop.r.center() + o, Mods::default()));
        }
    }

    fn unring(&mut self, b: &mut dyn Backend) {
        if let Some(k) = self.walk.take() {
            self.show_ring(b, k.win, None);
        }
    }

    /// After anything that happened: it goes along with what it is on.
    pub(super) fn see_ring(&mut self, b: &mut dyn Backend) {
        let Some(k) = &self.walk else { return };
        let (win, was) = (k.win, k.at);
        let Some((all, o, _)) = self.seen(win) else { return self.walk = None };
        let k = self.walk.as_mut().unwrap();
        let now = k.ring.find(&all).map(|n| all[n].clone());
        k.at = now.as_ref().map(|s| s.r.offset(o.x, o.y));
        let at = k.at;
        if let Some(s) = now {
            k.ring.at = s;
        }
        if at != was {
            self.show_ring(b, win, at);
        }
    }

    fn show_ring(&mut self, b: &mut dyn Backend, w: WinId, at: Option<Rect>) {
        if let Some(s) = self.session.as_mut().filter(|s| s.wins.iter().any(|x| x.0 == w)) {
            let o = s.wins.iter().find(|x| x.0 == w).map_or(Rect::EMPTY, |x| x.1);
            let o = s.editor.origin().map_or(pt(0, 0), |e| e - pt(o.x, o.y));
            s.editor.ring(at.map(|r| r.offset(o.x, o.y)));
            return self.repaint(b);
        }
        self.paint_settings(b);
        self.paint_gallery(b);
        self.paint_cutter(b);
        self.paint_bar(b);
    }

    /// Draws the ring over a window that was just painted.
    pub(super) fn ringed(&self, w: WinId) -> impl Fn(&mut Canvas) + use<> {
        // A field and a chosen picture show it themselves.
        let shows = |k: &&Walk| k.win == w && !matches!(k.ring.at.kind, Kind::Field | Kind::Picture);
        let at = self.walk.as_ref().filter(shows).and_then(|k| Some((k.at?, k.scale)));
        move |c| {
            if let Some((r, s)) = at {
                paint_ring(c, r, s);
            }
        }
    }
}
