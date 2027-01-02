//! The finished picture that waits in a corner of the screen for a moment.

use super::*;
use jie_core::panels::{Card, CardCmd};

pub struct Corner {
    pub win: WinId,
    pub r: Rect,
    pub card: Card,
    done: Done,
    /// Where it was saved, if it was.
    file: Option<PathBuf>,
    press: Option<Point>,
    number: u32,
    /// Its time is up, but the pointer is on it.
    late: bool,
}

impl App {
    /// Show what was just finished. Where there is no room for it, say `text` instead,
    /// unless nobody needs to hear it.
    pub(super) fn show_corner(&mut self, b: &mut dyn Backend, done: Done, text: String, file: Option<PathBuf>, needed: bool) {
        self.close_corner(b);
        self.close_toast(b);
        let p = b.pointer();
        let (screen, scale) = b.screen_at(p);
        if self.config.thumb > 0 && self.resident {
            let can_share = b.can_share();
            let card = Card { scale, pic: Card::fit(&done.pic, scale), text: text.clone(), hover: None, near: false, can_share };
            let (w, h) = card.size();
            let gap = (16.0 * scale) as i32;
            let x = if self.config.thumb_left { screen.x + gap } else { screen.right() - w - gap };
            let r = rect(x, screen.bottom() - h - gap, w, h);
            if let Ok(win) = b.open(Role::Corner, r) {
                self.corners = (self.corners + 1) % 0xFFFF;
                let number = self.corners;
                self.corner = Some(Corner { win, r, card, done, file, press: None, number, late: false });
                self.paint_corner(b);
                return b.after(self.config.thumb as u32 * 1000, T_CORNER + number);
            }
        }
        if needed {
            self.tell(b, Icon::Check, &text);
        }
    }

    fn paint_corner(&mut self, b: &mut dyn Backend) {
        if let Some(k) = &self.corner {
            let f = self.fonts.clone();
            b.paint(k.win, &[k.r], &mut |c| k.card.paint(c, &f));
        }
    }

    pub(super) fn close_corner(&mut self, b: &mut dyn Backend) {
        if let Some(k) = self.corner.take() {
            b.close(k.win);
        }
    }

    pub(super) fn corner_timer(&mut self, b: &mut dyn Backend, number: u32) {
        let Some(k) = self.corner.as_mut().filter(|k| k.number == number) else { return };
        if k.card.near {
            k.late = true;
        } else {
            self.close_corner(b);
        }
    }

    pub(super) fn corner_left(&mut self, b: &mut dyn Backend) {
        let Some(k) = &mut self.corner else { return };
        (k.card.near, k.card.hover) = (false, None);
        if std::mem::take(&mut k.late) {
            b.after(1500, T_CORNER + k.number);
        }
        self.paint_corner(b);
    }

    pub(super) fn corner_input(&mut self, b: &mut dyn Backend, i: Input) {
        let Some(k) = &mut self.corner else { return };
        let o = pt(k.r.x, k.r.y);
        match i {
            Input::Move(p, _) => {
                if let Some(from) = k.press
                    && (p.x - from.x).abs().max((p.y - from.y).abs()) > 6
                {
                    k.press = None;
                    return self.pull_corner(b);
                }
                let h = k.card.at(p - o);
                if h != k.card.hover || !k.card.near {
                    (k.card.hover, k.card.near) = (h, true);
                    b.cursor(k.win, if h.is_some() { Cursor::Hand } else { Cursor::Arrow });
                    self.paint_corner(b);
                }
            }
            Input::Down { at, button: Button::Left, .. } => k.press = Some(at),
            Input::Down { button: Button::Middle | Button::Right, .. } => self.close_corner(b),
            Input::Up { at, button: Button::Left, .. } => {
                if k.press.take().is_some()
                    && let Some(c) = k.card.at(at - o)
                {
                    self.corner_do(b, c);
                }
            }
            _ => {}
        }
    }

    /// Drag the picture into another program, as a file.
    fn pull_corner(&mut self, b: &mut dyn Backend) {
        let Some(k) = &self.corner else { return };
        let (win, small) = (k.win, k.card.pic.clone());
        let file = match &k.file {
            Some(f) if f.exists() => Ok(f.clone()),
            _ => self.file_for_others(&k.done.pic, k.done.glow(0), &k.done.about),
        };
        match file {
            Ok(f) => {
                let t = std::time::Instant::now();
                let taken = b.drag_out(win, &f, &small);
                trace(if taken { "dropped" } else { "dropped nowhere" }, t);
                if taken {
                    self.close_corner(b);
                } else {
                    self.corner_left(b);
                }
            }
            Err(e) => self.tell(b, Icon::Close, &e.to_string()),
        }
    }

    /// A file that another program can take, among the temporary ones.
    pub(super) fn file_for_others(&self, img: &Image, glow: Option<&Image>, about: &About) -> Result<PathBuf> {
        let name = store::new_file(&self.config, about, img);
        let to = store::loose_dir().join(name.file_name().unwrap_or_default());
        self.write(&to, img, glow, about.scale)?;
        Ok(to)
    }

    fn corner_do(&mut self, b: &mut dyn Backend, c: CardCmd) {
        let Some(k) = self.corner.take() else { return };
        match c {
            CardCmd::Close => b.close(k.win),
            CardCmd::Copy => {
                if b.copy_image(&k.done.pic).is_ok() {
                    self.copied = true;
                }
                self.corner = Some(Corner { card: Card { text: tr("已复制", "Copied").into(), near: false, ..k.card }, ..k });
                self.paint_corner(b);
            }
            CardCmd::Save => {
                b.close(k.win);
                match k.file {
                    // It is there already: show where.
                    Some(f) if f.exists() => b.open_file(f.parent().unwrap_or(&f)),
                    _ => self.save_done(b, k.done, None),
                }
            }
            CardCmd::Pin => {
                b.close(k.win);
                self.pin(b, k.done.pic, None);
            }
            CardCmd::Share => {
                match self.file_for_others(&k.done.pic, k.done.glow(0), &k.done.about) {
                    Ok(f) => b.share(k.win, &f),
                    Err(e) => self.tell(b, Icon::Close, &e.to_string()),
                }
                self.corner = Some(k);
            }
            CardCmd::Edit => {
                b.close(k.win);
                // Several areas: what was made of them.
                match &k.done.books[..] {
                    [book] => self.open_book(b, book),
                    _ => self.open_board(b, k.done.pic, Some(k.done.about), false),
                }
            }
        }
    }
}
