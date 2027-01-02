//! A box to type one line into.

use crate::canvas::{Canvas, mix, with_alpha};
use crate::geom::{Point, Rect, rect};
use crate::input::{Input, Key};
use crate::text::Fonts;
use crate::ui::{ACCENT, theme};
use std::borrow::Cow;
use std::cell::Cell;

#[derive(Clone, Default, Debug)]
pub struct Field {
    pub text: String,
    pub hint: &'static str,
    pub focus: bool,
    /// Dots in place of the letters, for a key.
    pub hidden: bool,
    caret: usize,
    /// The other end of what is selected.
    from: usize,
    preedit: (String, usize),
    /// How far a long text has moved to the left.
    shift: Cell<f32>,
}

/// What a field wants after an input.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Typed {
    Nothing,
    Changed,
    Enter,
    Esc,
    /// Text for the clipboard is in [`Field::chosen`].
    Copy,
    Cut,
    Paste,
}

impl Field {
    pub fn new(text: &str, hint: &'static str) -> Field {
        Field { text: text.into(), hint, caret: text.len(), from: text.len(), ..Field::default() }
    }

    pub fn set(&mut self, text: &str) {
        self.text = text.into();
        (self.caret, self.from) = (text.len(), text.len());
    }

    fn range(&self) -> (usize, usize) {
        (self.caret.min(self.from), self.caret.max(self.from))
    }

    pub fn chosen(&self) -> &str {
        if self.hidden {
            return "";
        }
        let (a, b) = self.range();
        &self.text[a..b]
    }

    fn put(&mut self, s: &str) {
        let (a, b) = self.range();
        let s: String = s.chars().filter(|c| !c.is_control()).take(4000).collect();
        self.text.replace_range(a..b, &s);
        self.caret = a + s.len();
        self.from = self.caret;
    }

    fn step(&self, back: bool, word: bool) -> usize {
        let one = |at: usize| {
            if back {
                self.text[..at].char_indices().next_back().map(|c| (c.0, c.1))
            } else {
                self.text[at..].chars().next().map(|c| (at + c.len_utf8(), c))
            }
        };
        let mut at = self.caret;
        let mut seen = false;
        while let Some((to, c)) = one(at) {
            if word && seen && !c.is_alphanumeric() {
                break;
            }
            seen |= c.is_alphanumeric();
            at = to;
            if !word {
                break;
            }
        }
        at
    }

    /// A part of the text as it is shown.
    fn seen<'a>(&self, t: &'a str) -> Cow<'a, str> {
        if self.hidden { "•".repeat(t.chars().count()).into() } else { t.into() }
    }

    fn origin(&self, r: Rect, s: f32) -> f32 {
        r.x as f32 + 10.0 * s - self.shift.get()
    }

    /// The text at 13.5 units, `r` being the whole box.
    pub fn input(&mut self, i: &Input, r: Rect, s: f32, f: &Fonts) -> Typed {
        let at = |p: Point| {
            let n = f.line(&self.seen(&self.text), 13.5 * s).byte_at(p.x as f32 - self.origin(r, s));
            if !self.hidden {
                return n;
            }
            self.text.char_indices().nth(n / '•'.len_utf8()).map_or(self.text.len(), |c| c.0)
        };
        match i {
            Input::Down { at: p, clicks, mods, .. } => {
                let to = at(*p);
                self.caret = to;
                if !mods.shift {
                    self.from = to;
                }
                if *clicks >= 2 {
                    (self.from, self.caret) = (0, self.text.len());
                }
                Typed::Nothing
            }
            Input::Move(p, _) => {
                self.caret = at(*p);
                Typed::Nothing
            }
            Input::Text(t) => {
                self.preedit = Default::default();
                self.put(t);
                Typed::Changed
            }
            Input::Preedit(t, c) => {
                if !t.is_empty() && self.caret != self.from {
                    self.put("");
                }
                self.preedit = (t.clone(), (*c).min(t.len()));
                Typed::Nothing
            }
            Input::Key(k, m) => {
                let word = if cfg!(target_os = "macos") { m.alt } else { m.ctrl };
                let to = match k {
                    Key::Enter => return Typed::Enter,
                    Key::Esc => return Typed::Esc,
                    Key::Back | Key::Delete => {
                        if self.caret == self.from {
                            self.from = self.step(*k == Key::Back, word);
                        }
                        if self.caret == self.from {
                            return Typed::Nothing;
                        }
                        self.put("");
                        return Typed::Changed;
                    }
                    Key::Char('a') if m.ctrl => {
                        (self.from, self.caret) = (0, self.text.len());
                        return Typed::Nothing;
                    }
                    Key::Char('c') if m.ctrl => return Typed::Copy,
                    Key::Char('x') if m.ctrl => return Typed::Cut,
                    Key::Char('v') if m.ctrl => return Typed::Paste,
                    Key::Left | Key::Right if !m.shift && !word && self.caret != self.from => {
                        let (a, b) = self.range();
                        if *k == Key::Left { a } else { b }
                    }
                    Key::Left => self.step(true, word),
                    Key::Right => self.step(false, word),
                    Key::Home | Key::Up => 0,
                    Key::End | Key::Down => self.text.len(),
                    _ => return Typed::Nothing,
                };
                self.caret = to;
                if !m.shift {
                    self.from = to;
                }
                Typed::Nothing
            }
            _ => Typed::Nothing,
        }
    }

    /// Remove what was selected, after it was copied.
    pub fn cut(&mut self) {
        self.put("");
    }

    /// Where the letters go, for an input method's window.
    pub fn caret_rect(&self, r: Rect, s: f32, f: &Fonts) -> Rect {
        let x = self.origin(r, s) + f.width(&self.seen(&self.text[..self.caret]), 13.5 * s) + f.width(&self.preedit.0[..self.preedit.1], 13.5 * s);
        rect(x as i32, r.y + (5.0 * s) as i32, (1.5 * s).max(1.0) as i32, r.h - (10.0 * s) as i32)
    }

    pub fn paint(&self, c: &mut Canvas, r: Rect, s: f32, f: &Fonts, hot: bool) {
        let t = theme();
        let px = 13.5 * s;
        c.fill_rrect(r, 7.0 * s, t.hover);
        if self.focus || hot {
            c.stroke_rrect(r, 7.0 * s, 1.0, if self.focus { t.accent } else { mix(t.panel, t.text, 70) });
        }
        let inner = rect(r.x + (9.0 * s) as i32, r.y, r.w - (18.0 * s) as i32, r.h);
        let y = r.y + (r.h - f.metrics(px).1 as i32) / 2;
        let mut shown = self.text.clone();
        if self.focus {
            shown.insert_str(self.caret, &self.preedit.0);
        }
        // Keep the caret in view.
        let at = f.width(&self.seen(&shown[..self.caret + if self.focus { self.preedit.1 } else { 0 }]), px);
        let shown = self.seen(&shown);
        let all = f.width(&shown, px);
        let room = inner.w as f32 - 4.0 * s;
        let mut shift = self.shift.get();
        if !self.focus {
            shift = 0.0;
        }
        shift = shift.min((all - room).max(0.0)).max(at - room).min(at).max(0.0);
        if !self.focus {
            shift = 0.0;
        }
        self.shift.set(shift);
        let x = self.origin(r, s);
        c.with_clip(inner, |c| {
            if shown.is_empty() {
                f.put(c, self.hint, x, y, px, t.faint);
            }
            let (a, b) = self.range();
            if self.focus && a != b {
                let (xa, xb) = (x + f.width(&self.seen(&self.text[..a]), px), x + f.width(&self.seen(&self.text[..b]), px));
                c.fill_rect(rect(xa as i32, r.y + (5.0 * s) as i32, (xb - xa).ceil() as i32, r.h - (10.0 * s) as i32), with_alpha(ACCENT, 70));
            }
            f.put(c, &shown, x, y, px, t.text);
            if self.focus && !self.preedit.0.is_empty() {
                let xa = x + f.width(&self.seen(&self.text[..self.caret]), px);
                let w = f.width(&self.preedit.0, px);
                c.fill_rect(rect(xa as i32, r.bottom() - (7.0 * s) as i32, w as i32, 1), t.text);
            }
        });
        if self.focus {
            c.fill_rect(self.caret_rect(r, s, f), t.accent);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::input::Mods;

    #[test]
    fn typing() {
        let f = Fonts::new([]);
        let r = rect(0, 0, 100, 30);
        let mut a = Field::new("截图 two", "");
        let none = Mods::default();
        let (shift, ctrl) = (Mods { shift: true, ..none }, Mods { ctrl: true, ..none });
        let key = |a: &mut Field, k, m| a.input(&Input::Key(k, m), r, 1.0, &f);
        assert_eq!(key(&mut a, Key::Back, none), Typed::Changed);
        assert_eq!(a.text, "截图 tw");
        key(&mut a, Key::Home, none);
        key(&mut a, Key::Right, shift);
        assert_eq!(a.chosen(), "截");
        key(&mut a, Key::Delete, none);
        assert_eq!(a.text, "图 tw");
        assert_eq!(key(&mut a, Key::Delete, Mods { ctrl: true, alt: true, ..none }), Typed::Changed);
        assert_eq!(a.text, " tw");
        key(&mut a, Key::Char('a'), ctrl);
        a.input(&Input::Text("a\nb".into()), r, 1.0, &f);
        assert_eq!(a.text, "ab");
        key(&mut a, Key::Home, none);
        assert_eq!(key(&mut a, Key::Back, none), Typed::Nothing);
    }
}
