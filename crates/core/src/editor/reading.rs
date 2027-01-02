//! Recognised text: chosen right on the picture, shown in shape on a card beside it.

use super::*;
use crate::words::Page;

/// Recognised text, in the coordinates of the desktop.
pub struct Reading {
    pub page: Page,
    /// QR and bar codes: where, and what they say.
    pub codes: Vec<(Rect, String)>,
    /// What is chosen, from and to.
    pub(super) pick: Option<(Spot, Spot)>,
}

impl Reading {
    pub fn new(page: Page, codes: Vec<(Rect, String)>) -> Reading {
        Reading { page, codes, pick: None }
    }

    pub fn is_empty(&self) -> bool {
        self.page.rows.is_empty() && self.codes.is_empty()
    }

    /// The chosen part, or everything.
    pub fn text(&self, shaped: bool) -> String {
        let (a, b) = self.pick.unwrap_or(self.page.all());
        let text = self.page.text(a, b, shaped);
        if self.pick.is_some() || self.codes.is_empty() {
            return text;
        }
        let mut all: Vec<&str> = self.codes.iter().map(|c| c.1.as_str()).collect();
        if !text.is_empty() {
            all.push(&text);
        }
        all.join("\n")
    }

    /// Begin choosing at `p`: letters, with two clicks a word, with three a row.
    /// False when there is no text.
    pub(super) fn press(&mut self, p: Point, clicks: u8, extend: bool) -> bool {
        if !self.page.on_text(p) {
            return false;
        }
        let Some(s) = self.page.spot(p) else { return false };
        let row = &self.page.rows[s.0];
        self.pick = Some(match (clicks, self.pick) {
            (_, Some((a, _))) if extend => (a, s),
            (2, _) => {
                let (a, b) = row.word_at(s.1);
                ((s.0, a), (s.0, b))
            }
            (3.., _) => ((s.0, 0), (s.0, row.text.len())),
            _ => (s, s),
        });
        true
    }
}

/// Height of a line on the card.
const LINE: f32 = 21.0;
const CODE: f32 = 30.0;

impl Editor {
    fn reading_lines(&self, w: f32, s: f32) -> (String, Vec<crate::text::Line>) {
        let Some(r) = &self.reading else { return Default::default() };
        let (a, b) = r.pick.filter(|p| p.0 != p.1).unwrap_or(r.page.all());
        let text = r.page.text(a, b, self.prefs.rows == RowsAs::Shaped).replace('\t', "    ");
        let text: String = text.chars().take(4000).collect();
        let lines = if text.is_empty() { Vec::new() } else { self.fonts.wrap(&text, 13.5 * s, Some(w)) };
        (text, lines)
    }

    pub(super) fn reading_card(&self) -> Option<Rect> {
        let r = self.reading.as_ref()?;
        let s = self.scale();
        let u = |v: f32| (v * s).round() as i32;
        let mon = self.screen_at(self.sel.center());
        let w = u(340.0).min(mon.w - u(16.0));
        // As tall as everything needs, so that choosing a part does not make it jump.
        let all = r.page.text(r.page.all().0, r.page.all().1, self.prefs.rows == RowsAs::Shaped);
        let text: String = all.replace('\t', "    ").chars().take(4000).collect();
        let rows = if text.is_empty() { 0 } else { self.fonts.wrap(&text, 13.5 * s, Some((w - u(32.0)) as f32)).len() as i32 };
        let h = (u(54.0) + r.codes.len() as i32 * u(CODE) + rows * u(LINE) + u(14.0)).min(mon.h - u(90.0)).min(u(520.0));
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

    pub(super) fn reading_buttons(&self) -> Vec<Btn> {
        let (Some(card), Some(r)) = (self.reading_card(), self.reading.as_ref()) else {
            return Vec::new();
        };
        let s = self.scale();
        let u = |v: f32| (v * s).round() as i32;
        let shaped = self.prefs.rows == RowsAs::Shaped;
        let b = |r: Rect, cmd: Cmd, ic: Icon, on: bool, tip: &str| Btn { r, cmd, face: Face::Icon(ic), on, off: false, tip: tip.into() };
        let y = card.y + u(11.0);
        let mut v = vec![
            b(rect(card.right() - u(40.0), y, u(30.0), u(30.0)), Cmd::ReadClose, Icon::Close, false, ""),
            b(rect(card.right() - u(130.0), y, u(86.0), u(30.0)), Cmd::ReadAll, Icon::Copy, false, ""),
        ];
        if !r.page.rows.is_empty() {
            let tip = tr("整理成段落，表格能贴进表格软件", "In paragraphs; tables fit a spreadsheet");
            v.push(b(rect(card.x + u(12.0), y, u(30.0), u(30.0)), Cmd::ReadShape(true), Icon::Shaped, shaped, tip));
            v.push(b(
                rect(card.x + u(44.0), y, u(30.0), u(30.0)),
                Cmd::ReadShape(false),
                Icon::Seen,
                !shaped,
                tr("每行照图上的样子", "Line by line, as in the picture"),
            ));
        }
        for (i, c) in r.codes.iter().enumerate() {
            let row = rect(card.x + u(8.0), card.y + u(50.0) + i as i32 * u(CODE), card.w - u(16.0), u(CODE));
            if row.bottom() > card.bottom() {
                break;
            }
            if is_link(&c.1) {
                v.push(b(rect(row.right() - u(32.0), row.y, u(32.0), row.h), Cmd::Open(i), Icon::Link, false, tr("打开网址", "Open the link")));
            }
            v.push(b(row, Cmd::Code(i), Icon::Copy, false, ""));
        }
        v
    }

    /// The marks on the picture itself.
    pub(super) fn paint_words(&self, c: &mut Canvas, s: f32) {
        let Some(r) = &self.reading else { return };
        for (i, (b, _)) in r.codes.iter().enumerate() {
            let hot = self.hover == Some(Cmd::Code(i));
            c.stroke_rrect(b.grow((4.0 * s) as i32), 5.0 * s, 2.5 * s, with_alpha(ui::ACCENT, if hot { 255 } else { 170 }));
        }
        for w in &r.page.rows {
            c.fill_rrect(w.r.grow((2.0 * s) as i32), 3.0 * s, with_alpha(ui::ACCENT, 34));
        }
        if let Some((a, b)) = r.pick {
            for w in r.page.boxes(a, b) {
                c.fill_rect(w.grow((1.0 * s) as i32), with_alpha(0xFF2F80ED, 96));
            }
        }
    }

    pub(super) fn paint_reading(&self, c: &mut Canvas, s: f32) {
        let (Some(card), Some(r)) = (self.reading_card(), self.reading.as_ref()) else {
            return;
        };
        if !c.sees(panel_bounds(card, s)) {
            return;
        }
        let t = theme();
        let u = |v: f32| (v * s).round() as i32;
        panel(c, card, 12.0 * s, s);
        for b in self.reading_buttons() {
            let hot = self.hover == Some(b.cmd);
            match b.cmd {
                Cmd::ReadAll => {
                    c.fill_rrect(b.r, 8.0 * s, if hot { mix(t.accent, t.text, 30) } else { t.accent });
                    let some = r.pick.is_some_and(|p| p.0 != p.1);
                    let word = if some { tr("复制选中", "Copy this") } else { tr("复制全部", "Copy all") };
                    self.fonts.put_centered(c, word, b.r, 13.0 * s, t.on_accent);
                }
                Cmd::Code(i) => {
                    if hot {
                        c.fill_rrect(b.r, 6.0 * s, t.hover);
                    }
                    let text = self.fit(&r.codes[i].1, (b.r.w - u(50.0)) as f32, 13.5 * s);
                    let y = b.r.y + (b.r.h - self.fonts.metrics(13.5 * s).1 as i32) / 2;
                    self.fonts.put(c, &text, (b.r.x + u(8.0)) as f32, y, 13.5 * s, t.accent);
                }
                _ => {
                    if b.on || hot {
                        c.fill_rrect(b.r, 8.0 * s, if b.on { t.soft_accent } else { t.hover });
                    }
                    let (Face::Icon(ic), ink) = (b.face, if b.on || hot && b.cmd != Cmd::ReadClose { t.accent } else { t.faint }) else { continue };
                    icon(c, ic, b.r, u(17.0), ink);
                }
            }
        }
        let top = card.y + u(52.0) + r.codes.len() as i32 * u(CODE);
        let (text, lines) = self.reading_lines((card.w - u(32.0)) as f32, s);
        let room = ((card.bottom() - u(12.0) - top) / u(LINE)).max(0) as usize;
        let base = self.fonts.metrics(13.5 * s).0 as i32;
        let more = lines.len() > room;
        for (i, l) in lines.iter().take(room.saturating_sub(more as usize)).enumerate() {
            self.fonts.draw(c, l, (card.x + u(16.0)) as f32, top + i as i32 * u(LINE) + base, 13.5 * s, t.text);
        }
        if more && room > 0 {
            let left = lines.len() + 1 - room;
            let note = if tr("zh", "") == "zh" { format!("还有 {left} 行") } else { format!("{left} more lines") };
            self.fonts.put(c, &note, (card.x + u(16.0)) as f32, top + (room as i32 - 1) * u(LINE), 12.5 * s, t.faint);
        }
        let _ = text;
    }

    pub(super) fn fit(&self, text: &str, w: f32, px: f32) -> String {
        self.fonts.fit(text, w, px)
    }
}
