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

/// What a window says is in it, and where that lies.
pub(super) struct Seen {
    stops: Vec<Stop>,
    /// From places in the view to those on the desktop.
    by: Point,
    scale: f32,
    r: Rect,
    title: &'static str,
}

impl App {
    fn seen(&self, w: WinId) -> Option<Seen> {
        let f = &*self.fonts;
        let of =
            |id: WinId, v: &dyn View, r: Rect, scale: f32, title| (id == w).then(|| Seen { stops: v.stops(f), by: pt(r.x, r.y), scale, r, title });
        let one = [
            self.popup.as_ref().and_then(|p| of(p.win, &p.menu, p.r, p.menu.scale, tr("菜单", "Menu"))),
            self.settings.as_ref().and_then(|s| of(s.id, &s.view, s.r, s.view.scale, tr("设置", "Settings"))),
            self.cutting.as_ref().and_then(|s| of(s.win.id, &s.win.view, s.win.r, s.win.view.scale, tr("剪辑", "Trim a recording"))),
            self.gallery.as_ref().and_then(|s| of(s.id, &s.view, s.r, s.view.scale, tr("历史", "History"))),
            self.corner.as_ref().and_then(|s| of(s.win, &s.card, s.r, s.card.scale, tr("截好的图", "The screenshot"))),
            self.scrolling.as_ref().and_then(|s| of(s.panel, &s.view, s.panel_at, s.view.scale, tr("长截图", "Scrolling capture"))),
            self.filming.as_ref().and_then(|s| s.bar.and_then(|(id, r)| of(id, &s.view, r, s.view.scale, tr("录屏", "Recording")))),
        ];
        one.into_iter().flatten().next().or_else(|| {
            let s = self.session.as_ref()?;
            let r = s.wins.iter().find(|x| x.0 == w)?.1;
            let by = s.editor.origin().map_or(pt(0, 0), |o| pt(r.x, r.y) - o);
            Some(Seen { stops: s.editor.stops(f), by, scale: s.editor.scale(), r, title: tr("截图", "Screenshot") })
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
                let Some(Seen { stops: all, .. }) = self.seen(w) else { return false };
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
        let Some(Seen { by, .. }) = self.seen(w) else { return };
        let (at, mods) = (at + by, Mods::default());
        self.put_in(b, w, Input::Move(at, mods));
        self.put_in(b, w, Input::Down { at, button: Button::Left, clicks: 1, mods });
        self.put_in(b, w, Input::Up { at, button: Button::Left, mods });
    }

    fn ring_on(&mut self, b: &mut dyn Backend, w: WinId, ring: Ring) {
        let Some(Seen { by, scale, .. }) = self.seen(w) else { return };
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
            self.put_in(b, w, Input::Move(stop.r.center() + by, Mods::default()));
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
        let Some(Seen { stops: all, by: o, .. }) = self.seen(win) else { return self.walk = None };
        let k = self.walk.as_mut().unwrap();
        let now = k.ring.find(&all).map(|n| all[n].clone());
        k.at = now.as_ref().map(|s| s.outline().offset(o.x, o.y));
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

    // ---- screen readers ------------------------------------------------------------------

    /// Tell a screen reader, if there is one, what is in the windows by now.
    pub(super) fn speak(&mut self, b: &mut dyn Backend) {
        if !b.reader() {
            return;
        }
        let mut wins: Vec<WinId> = self.session.iter().flat_map(|s| s.wins.iter().map(|w| w.0)).collect();
        wins.extend(self.settings.iter().map(|s| s.id).chain(self.gallery.iter().map(|s| s.id)).chain(self.cutting.iter().map(|s| s.win.id)));
        wins.extend(self.corner.iter().map(|s| s.win).chain(self.scrolling.iter().map(|s| s.panel)));
        wins.extend(self.filming.iter().filter_map(|f| f.bar_win()).chain(self.popup.iter().map(|p| p.win)));
        let mut all: Vec<Spoken> = self.pins.iter().map(Self::pin_spoken).collect();
        for win in wins {
            let Some(mut s) = self.seen(win) else { continue };
            let ring = self.walk.as_ref().filter(|k| k.win == win).and_then(|k| k.ring.find(&s.stops));
            let focus = ring.or_else(|| s.stops.iter().position(|s| s.here));
            s.stops.iter_mut().for_each(|t| t.r = t.r.offset(s.by.x, s.by.y));
            all.push(Spoken { win, title: s.title, r: s.r, stops: s.stops, focus });
        }
        b.describe(all);
        // What is only shown for a moment, or changes away from where the keys are.
        let says = [
            self.session.as_ref().and_then(|s| s.editor.says()),
            self.settings.as_ref().map(|s| s.view.note.clone()),
            self.gallery.as_ref().map(|s| s.view.note.clone()),
            self.cutting.as_ref().map(|s| s.win.view.note.clone()),
        ];
        let says = says.into_iter().flatten().find(|t| !t.is_empty()).unwrap_or_default();
        if says != self.said {
            if !says.is_empty() {
                b.announce(&says);
            }
            self.said = says;
        }
    }

    fn pin_spoken(p: &Pin) -> Spoken {
        let size = format!("{} × {}", p.img.w, p.img.h);
        let stop = Stop::new(Kind::Picture, p.r, tr("贴在屏幕上的图", "Pinned picture")).value(size);
        Spoken { win: p.win, title: tr("贴在屏幕上的图", "Pinned picture"), r: p.r, stops: vec![stop], focus: None }
    }

    /// A screen reader wants to go there, or press it. It knows of what was said last.
    pub(super) fn reach(&mut self, b: &mut dyn Backend, w: WinId, n: usize, press: bool) {
        if let Some(p) = self.pins.iter().find(|p| p.win == w) {
            let (at, mods) = (p.r.center(), Mods::default());
            if press {
                self.put_in(b, w, Input::Down { at, button: Button::Right, clicks: 1, mods });
            }
            return;
        }
        let Some(stop) = self.seen(w).and_then(|s| s.stops.get(n).cloned()).filter(|s| !s.off && s.kind != Kind::Text) else { return };
        if press {
            self.press(b, w, stop.spot());
        }
        if stop.kind != Kind::Row && self.walks(w) {
            self.ring_on(b, w, Ring { at: stop });
        }
        self.see_ring(b);
    }

    /// The same for the value of a slider, from nothing to one.
    pub(super) fn slide(&mut self, b: &mut dyn Backend, w: WinId, n: usize, to: f32) {
        let stop = self.seen(w).and_then(|s| s.stops.get(n).cloned());
        if let Some(s) = stop.filter(|s| !s.off)
            && let Some((.., now)) = s.track
            && let Some(at) = s.slid(to - now)
        {
            self.press(b, w, at);
        }
    }
}
