//! Long screenshots: watching the page go by.

use super::*;

impl App {
    pub(super) fn begin_scroll(&mut self, b: &mut dyn Backend, area: Rect, about: About) {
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
        let view = ScrollPanel { scale, preview: Image::new(1, 1), height: area.h, auto: false, sideways: false, lost: false, can_auto, hover: None };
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
            Some(Scrolling { area, marks, panel, panel_at, view, stitch: None, still: 0, idle_steps: 0, step: 0, patience: 2, misses: 0, about });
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

    pub(super) fn scroll_tick(&mut self, b: &mut dyn Backend) {
        let Some(s) = &mut self.scrolling else { return };
        // The panel may have to sit on the area on a full-screen page: leave it out.
        let mut area = s.area;
        if s.panel_at.intersects(&area) && s.panel_at.x > area.x + 80 {
            area.w = s.panel_at.x - area.x;
        }
        let Ok(frame) = b.grab(area) else { return b.after(60, T_SCROLL) };
        // Sideways is the same on a page that lies on its side.
        let sideways = s.view.sideways;
        let frame = if sideways { frame.rotate_cw() } else { frame };
        #[cfg(debug_assertions)]
        if let Some(d) = std::env::var_os("JIE_DUMP") {
            thread_local!(static N: std::cell::Cell<u32> = const { std::cell::Cell::new(0) });
            let n = N.replace(N.get() + 1);
            let _ = std::fs::write(
                PathBuf::from(d).join(format!("{n:04}.png")),
                jie_core::codec::encode_png(&frame, jie_core::codec::Effort::Instant).unwrap(),
            );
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
            s.view.preview = if sideways { upright(&st.preview(h, w)) } else { st.preview(w, h) };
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
            b.scroll(c, -1, sideways);
        }
        if s.view.auto && s.still >= s.patience {
            (s.still, s.patience) = (0, 20);
            if s.idle_steps >= 3 {
                return self.end_scroll(b, true);
            }
            s.idle_steps += 1;
            if s.step == 0 {
                s.step = (if sideways { s.area.w } else { s.area.h } / 320).clamp(1, 5);
            }
            let c = s.area.center();
            b.scroll(c, s.step, sideways);
        }
        if s.view.height > 60_000 {
            return self.end_scroll(b, true);
        }
        if changed {
            self.paint_scroll(b);
        }
        b.after(16, T_SCROLL);
    }

    pub(super) fn scroll_input(&mut self, b: &mut dyn Backend, i: Input) {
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
                Some(ScrollCmd::Sideways) => {
                    // Another way to go: what is there so far does not fit.
                    s.view.sideways ^= true;
                    s.view.height = if s.view.sideways { s.area.w } else { s.area.h };
                    (s.stitch, s.view.lost, s.step) = (None, false, 0);
                    (s.still, s.idle_steps, s.patience, s.misses) = (0, 0, 2, 0);
                    self.paint_scroll(b);
                }
                None => {}
            },
            _ => {}
        }
    }

    pub(super) fn end_scroll(&mut self, b: &mut dyn Backend, keep: bool) {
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
            let img = if s.view.sideways { upright(&st.finish()) } else { st.finish() };
            if self.out.is_some() {
                let d = Done { pic: img, pics: Vec::new(), glows: Vec::new(), books: Arc::default(), about: s.about };
                return self.save_done(b, d, None);
            }
            self.open_board(b, img, Some(s.about), true);
        }
    }
}

/// Back from lying on its side.
fn upright(img: &Image) -> Image {
    img.rotate_cw().rotate_cw().rotate_cw()
}
