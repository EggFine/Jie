//! Painting, and working out how little of it is needed after each change.

use super::*;
use crate::look::{hsl, oklch};

impl Editor {
    // ---- repaint bookkeeping ---------------------------------------------------------------

    pub(super) fn zones_now(&self) -> Vec<Zone> {
        let mut v = Vec::new();
        let s = self.scale();
        // Another scale draws the same things larger or smaller.
        let mut z = |key: u32, r: Rect, sig: u64| v.push(Zone { key, r, sig: sig ^ (s.to_bits() as u64) << 24 });
        z(K_SEL, self.sel, self.choosing as u64);
        for (i, a) in self.areas.iter().enumerate() {
            z(K_AREA + i as u32, a.grow((3.0 * s) as i32 + 1), (a.x as u64) << 32 ^ a.y as u64);
        }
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
        if let Some(r) = self.ring {
            z(K_RING, r.grow((5.0 * s) as i32 + 1), (r.x as u64) << 32 ^ r.y as u64);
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
            z(K_SPOT, self.areas.iter().fold(self.sel, |a, r| a.union(r)), spot_sig);
        }
        if let (Some(r), Some(c)) = (&self.reading, self.reading_card()) {
            let h = sig(&format!("{:?}{:?}{:?}", self.hover, r.pick, self.prefs.rows)) ^ r.page.rows.len() as u64;
            z(K_READ, panel_bounds(c, s), h);
            let words = r.page.rows.iter().map(|w| w.r).chain(r.codes.iter().map(|c| c.0)).fold(self.sel, |a, w| a.union(&w));
            z(K_READ + 50, words.grow((8.0 * s) as i32), h);
        }
        self.talk_zones(&mut z);
        if self.help {
            let at = self.screen_at(self.pointer);
            z(K_HELP, self.desk, (at.x as u64) << 20 ^ at.y as u64);
        }
        if let Some(r) = self.look_rect() {
            z(
                K_BACK,
                r,
                (self.sel.x as u64) << 40 ^ (self.sel.y as u64) << 20 ^ (self.sel.w as u64) << 30 ^ self.sel.h as u64 ^ sig(&self.look.to_line()),
            );
        }
        if let Some(line) = &self.ruler {
            let (r, _) = self.ruler_box(line);
            z(K_RULER, r, (self.pointer.x as u64) << 32 ^ self.pointer.y as u64 ^ (line.is_some() as u64) << 60);
        }
        for (i, a) in self.annots.iter().enumerate() {
            let mut seen = a.bounds(Some(&self.fonts));
            if self.areas.is_empty() {
                seen = seen.intersect(&self.sel.grow(1));
            }
            // A magnifier also changes with the covers on what it shows.
            let covers = || self.annots.iter().filter(|a| matches!(a.kind, Kind::Hide { .. } | Kind::HideBrush { .. }));
            let rev = if matches!(a.kind, Kind::Glass { .. }) { covers().fold(a.rev, |h, c| h.wrapping_mul(31) ^ c.rev) } else { a.rev };
            z(K_ANNOT + i as u32, seen, rev);
        }
        v
    }

    pub(super) fn refresh(&mut self) {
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
        if self.choosing || self.picking || self.ruler.is_some() {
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
        if self.bars().iter().any(|r| r.contains(p)) || self.talk_covers(p) {
            return Cursor::Arrow;
        }
        if let Some(r) = &self.reading {
            return if r.page.on_text(p) { Cursor::Text } else { Cursor::Arrow };
        }
        if self.shows_tools() && self.label().1.contains(p) {
            return Cursor::Hand;
        }
        let slack = 4.0 * self.scale();
        let order = self.active.into_iter().chain((0..self.annots.len()).rev());
        for i in order {
            let sel = self.active == Some(i);
            let same = self.tool.is_none() || sel || self.tool == Some(Tool::of(&self.annots[i].kind));
            if same && let Some(g) = self.annots[i].hit(p, slack, sel, &self.fonts) {
                return match g {
                    Grip::Edge(s) => edge(s),
                    Grip::Move if self.typing.is_some() && sel => Cursor::Text,
                    Grip::Move | Grip::Glass => Cursor::Move,
                    _ => Cursor::Cross,
                };
            }
        }
        if let Some(side) = self.sel_side(p) {
            return edge(side);
        }
        match self.tool {
            _ if self.area_at(p).is_none() => Cursor::Arrow,
            None if self.talk_at(p).is_some() => Cursor::Hand,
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
        let mut out = vec![clip];
        for a in self.areas.iter().chain([&self.sel]) {
            c.with_clip(*a, |c| self.paint_drawings(c, true));
            let mut next = Vec::new();
            for r in &out {
                r.subtract(a, &mut next);
            }
            out = next;
        }
        for r in out {
            c.dim(r, KEEP);
        }
        self.paint_look(c);

        // Border just outside the chosen pixels, so none of them is hidden, except where the
        // screen ends.
        let t = theme();
        let bw = (if self.choosing { 2.0 * s } else { 1.5 * s }).round().max(1.0) as i32;
        let mut edge = self.sel.grow(bw);
        let screen = self.screen_at(self.sel.center());
        if screen.intersect(&self.sel) == self.sel {
            edge = edge.intersect(&screen);
        }
        for a in &self.areas {
            c.frame(a.grow(bw), bw, with_alpha(ui::ACCENT, 190));
        }
        // Round corners are for seeing.
        if self.look_rect().is_none() {
            c.frame(edge, bw, ui::ACCENT);
        }
        if !self.choosing && self.quick.is_none() {
            for (_, h) in box_grips(self.sel) {
                c.circle(h.0, h.1, 5.5 * s, 0xFFFFFFFF);
                c.circle(h.0, h.1, 4.0 * s, ui::ACCENT);
            }
        }
        self.paint_words(c, s);
        self.paint_grips(c, s);
        if !self.choosing || matches!(self.drag, Drag::Region { .. }) {
            let (text, r) = self.label();
            if c.sees(r) {
                c.fill_rrect(r, 6.0 * s, if self.sizing.is_some() { ui::ACCENT } else { 0xE01B1E21 });
                self.fonts.put_centered(c, &text, r, 12.5 * s, 0xFFFFFFFF);
            }
        }
        self.paint_bars(c, s);
        self.paint_reading(c, s);
        self.paint_talk(c, s);
        if let Some(r) = self.ring {
            crate::stops::paint_ring(c, r, s);
        }
        if let Some((text, r)) = self.tip()
            && c.sees(r)
        {
            c.fill_rrect(r, 6.0 * s, 0xF01B1E21);
            self.fonts.put_centered(c, &text, r, 12.5 * s, 0xFFFFFFFF);
        }
        self.paint_lens(c);
        self.paint_ruler(c);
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

    pub(super) fn paint_drawings(&self, c: &mut Canvas, live: bool) {
        let base = |p: Point| self.base_clamped(p);
        let sc = Scene { fonts: &self.fonts, base: &base, all: &self.annots };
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

    pub(super) fn paint_grips(&self, c: &mut Canvas, s: f32) {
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

    pub(super) fn color_text(&self, p: Point) -> String {
        let c = self.base_clamped(p);
        let (r, g, b) = ((c >> 16) & 255, (c >> 8) & 255, c & 255);
        match self.prefs.format {
            1 => format!("rgb({r}, {g}, {b})"),
            2 => {
                let (h, s, l) = hsl(c);
                format!("hsl({h}, {s}%, {l}%)")
            }
            3 => {
                let (l, k, h) = oklch(c);
                format!("oklch({l:.3} {k:.3} {h:.1})")
            }
            _ => hex(c),
        }
    }

    /// What the ruler covers, and its words.
    fn ruler_box(&self, line: &Option<(Point, Point)>) -> (Rect, Vec<(String, Rect)>) {
        let s = self.shot_at(self.pointer).scale;
        let screen = self.screen_at(self.pointer);
        let px = 12.5 * s;
        let h = (24.0 * s) as i32;
        let tag = |text: String, at: Point| {
            let w = self.fonts.width(&text, px) as i32 + (16.0 * s) as i32;
            let r = rect(at.x, at.y, w, h).clamp_into(&screen);
            (text, r)
        };
        let points = |v: i32| if s > 1.0 { format!("{v}  ({})", (v as f32 / s * 10.0).round() / 10.0) } else { v.to_string() };
        let d = (14.0 * s) as i32;
        match line {
            None => {
                let (p, g) = self.gaps(self.pointer);
                let text = if s > 1.0 {
                    format!("{} × {}  ({} × {})", g.w, g.h, (g.w as f32 / s).round(), (g.h as f32 / s).round())
                } else {
                    format!("{} × {}", g.w, g.h)
                };
                let t = tag(text, p + pt(d, d));
                (g.union(&t.1).grow((6.0 * s) as i32), vec![t])
            }
            Some((a, b)) => {
                let (w, hh) = ((b.x - a.x).abs() + 1, (b.y - a.y).abs() + 1);
                let len = ((b.x - a.x) as f32).hypot((b.y - a.y) as f32).round() as i32;
                let text = if w == 1 || hh == 1 { points(w.max(hh)) } else { format!("{w} × {hh}  ⟋ {len}") };
                let t = tag(text, *b + pt(d, d));
                (Rect::from_corners(*a, *b).union(&t.1).grow((6.0 * s) as i32), vec![t])
            }
        }
    }

    fn paint_ruler(&self, c: &mut Canvas) {
        let Some(line) = &self.ruler else { return };
        let (area, tags) = self.ruler_box(line);
        if !c.sees(area) {
            return;
        }
        let s = self.shot_at(self.pointer).scale;
        const INK: Color = 0xFFF0387B;
        let (w, k) = ((1.0 * s).max(1.0) as i32, (5.0 * s) as i32);
        // A white line under the coloured one keeps both visible on anything.
        let mut bar = |r: Rect| {
            c.fill_rect(r.grow(1), 0x90FFFFFF);
            c.fill_rect(r, INK);
        };
        match line {
            None => {
                let (p, g) = self.gaps(self.pointer);
                bar(rect(g.x, p.y, g.w, w));
                bar(rect(p.x, g.y, w, g.h));
                for x in [g.x, g.right() - w] {
                    bar(rect(x, p.y - k, w, 2 * k + w));
                }
                for y in [g.y, g.bottom() - w] {
                    bar(rect(p.x - k, y, 2 * k + w, w));
                }
            }
            Some((a, b)) => {
                let r = Rect::from_corners(*a, *b);
                if r.w > 2 && r.h > 2 {
                    c.frame(r, w, INK);
                    c.line(a.x as f32, a.y as f32, b.x as f32, b.y as f32, 1.4 * s, INK);
                } else {
                    bar(rect(r.x, r.y, r.w.max(w), r.h.max(w)));
                    for p in [a, b] {
                        if r.w > r.h { bar(rect(p.x, p.y - k, w, 2 * k + w)) } else { bar(rect(p.x - k, p.y, 2 * k + w, w)) }
                    }
                }
            }
        }
        for (text, r) in tags {
            c.fill_rrect(r, 6.0 * s, INK);
            self.fonts.put_centered(c, &text, r, 12.5 * s, 0xFFFFFFFF);
        }
    }

    pub(super) fn paint_lens(&self, c: &mut Canvas) {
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
    pub(super) fn behind(&self, p: Point) -> u32 {
        let b = self.base_at(p);
        if self.sel.contains(p) {
            return b;
        }
        let f = |s: u32| ((((b >> s) & 255) * KEEP) >> 8) << s;
        0xFF000000 | f(16) | f(8) | f(0)
    }

    /// The keys and what they do: before an area is chosen, and after.
    pub(super) fn help_rows(&self) -> [[(&'static str, &'static str); 13]; 2] {
        let mac = cfg!(target_os = "macos");
        let left: [(&'static str, &'static str); 13] = [
            (tr("拖动", "Drag"), tr("框选任意区域", "Choose any area")),
            (tr("单击", "Click"), tr("选中高亮的窗口或区块", "Take the highlighted window or block")),
            (tr("滚轮", "Wheel"), tr("换成更大或更小的区块", "Larger or smaller block")),
            ("Tab", tr("只选窗口，或连区块一起选", "Windows only, or blocks too")),
            (tr("方向键", "Arrows"), tr("逐个像素移动", "Move pixel by pixel")),
            (tr("空格", "Space"), tr("拖动时按住，整块一起移", "Held while dragging, moves the area")),
            (if mac { "⌥" } else { "Alt" }, tr("拖动时按住，从中间拉开", "Held while dragging, from the centre")),
            ("C", tr("复制光标处的颜色，Shift 换写法", "Copy the colour; Shift changes its format")),
            ("M", tr("量尺，量两条边之间有多远", "Ruler, from edge to edge")),
            ("O", tr("选完直接识别文字，T 是翻译", "Read the next area; T translates it")),
            ("L", tr("选完直接长截图，V 是录屏", "Scroll the next area; V records it")),
            ("R", tr("用上一次的区域", "Use the last area again")),
            ("F", tr("整个屏幕", "Whole screen")),
        ];
        let right: [(&'static str, &'static str); 13] = [
            ("1 - 0", tr("选标注工具，Tab 走到每个按钮", "Pick a tool; Tab goes to every button")),
            if self.view.is_some() {
                (tr("滚轮", "Wheel"), tr("移动画面，加 Ctrl 调粗细", "Move the picture, with Ctrl line size"))
            } else {
                (tr("滚轮", "Wheel"), tr("调粗细和字号", "Line and text size"))
            },
            (tr("按住 Shift", "Hold Shift"), tr("画正方形、正圆和直线", "Squares, circles, straight lines")),
            if self.view.is_some() {
                (if mac { "⌘V" } else { "Ctrl+V" }, tr("把剪贴板里的图接在下面", "Add the copied picture below"))
            } else {
                (tr("Shift 拖动", "Shift + drag"), tr("在外面再选一块，合成一张", "Another area outside, joined into one"))
            },
            (if mac { "⌘Z" } else { "Ctrl+Z" }, tr("撤销，Delete 删掉选中的标注", "Undo; Delete removes the drawing")),
            ("A", tr("自动盖住邮箱、电话、卡号和密钥", "Cover addresses, numbers and keys")),
            ("F", tr("换圆角、阴影和背景", "Corners, shadow and backdrop")),
            ("D", tr("输入尺寸", "Type the size")),
            ("O", tr("识别文字，在图上拖选", "Read the text, choose it in the picture")),
            ("T", tr("翻译，再按一次或按住 Alt 看原文", "Translate; Alt shows the original")),
            (tr("Enter 或双击", "Enter, double click"), tr("复制并完成", "Copy and finish")),
            ("S", tr("保存，P 或中键贴在屏幕上", "Save; P or middle click pins it")),
            ("Esc", tr("退一步，没东西可退就退出", "One step back, then leave")),
        ];
        [left, right]
    }

    pub(super) fn paint_help(&self, c: &mut Canvas) {
        let mon = self.screen_at(self.pointer);
        let s = self.scale();
        let t = theme();
        let u = |v: f32| (v * s).round() as i32;
        let [left, right] = self.help_rows();
        let (w, h) = (u(760.0).min(mon.w - 20), u(536.0));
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
                let tx = if kw > u(92.0) { x + kw + u(8.0) } else { x + u(100.0) };
                self.fonts.put(c, what, tx as f32, y + u(3.0), 13.5 * s, t.text);
            }
        }
    }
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
        p.fill(q, &mut |y, x0, x1, a| {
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
