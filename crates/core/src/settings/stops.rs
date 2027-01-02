//! The settings as a list, for the Tab key and for screen readers.

use super::*;
use crate::stops::{Kind, Stop, View};

impl View for Settings {
    fn stops(&self, f: &Fonts) -> Vec<Stop> {
        let parts = self.parts(f);
        if let Some((_, field, rows)) = self.list() {
            let mut v = Vec::new();
            if let Some(r) = field {
                let box_ = &self.fields[talk::FILTER];
                v.push(Stop::new(Kind::Field, r, box_.hint).value(&box_.text).here(box_.focus));
            }
            v.extend(rows.into_iter().map(|(n, r)| {
                let here = self.hover == Some(Set::Item(n as u16));
                Stop::new(Kind::Row, r, self.item_text(n)).here(here)
            }));
            return v;
        }
        let mut v: Vec<Stop> = Vec::new();
        for (set, r, text, on) in parts.iter().filter(|p| !matches!(p.0, Set::Part(..) | Set::Close)) {
            v.push(match set {
                Set::Page(_) if self.page != Page::Welcome => Stop::new(Kind::Tab, *r, text).on(*on),
                _ => Stop::new(Kind::Button, *r, text),
            });
        }
        if self.page == Page::Welcome {
            // What it says comes before what can be pressed.
            let says = self.greeting().into_iter().enumerate().map(|(i, (y, a, b))| {
                let r = rect(self.u(40.0), self.u(y), self.u(460.0), self.u(40.0));
                Stop::new(Kind::Text, r, format!("{} {a}", i + 1)).help(b)
            });
            v.splice(0..0, says);
            let keys = parts.iter().filter(|p| matches!(p.0, Set::Part(..)));
            v.extend(keys.map(|p| self.key_stop(tr("截图", "Screenshot"), p)));
        }
        for l in self.lines() {
            let mine = parts.iter().filter(|p| matches!(p.0, Set::Part(w, _) if w == l.what));
            for p in mine {
                v.push(self.stop(&l, p));
            }
            if let Ctl::Note(t) = &l.ctl {
                let i = self.lines().iter().position(|x| x.what == l.what).unwrap_or(0);
                v.push(Stop::new(Kind::Text, self.row(i), &l.label).value(t).help(&l.sub));
            }
        }
        if self.page != Page::Welcome || !self.note.is_empty() {
            let (w, h) = self.size();
            v.push(Stop::new(Kind::Text, rect(self.u(SIDE + 24.0), h - self.u(32.0), w - self.u(SIDE + 48.0), self.u(20.0)), self.foot()));
        }
        let close = parts.iter().filter(|p| p.0 == Set::Close);
        v.extend(close.map(|p| Stop::new(Kind::Button, p.1, tr("关闭", "Close"))));
        v
    }
}

impl Settings {
    fn key_stop(&self, label: &str, (set, r, text, _): &(Set, Rect, String, bool)) -> Stop {
        match set {
            Set::Part(_, 1) => Stop::new(Kind::Button, *r, format!("{} {label}", tr("删除", "Delete"))),
            _ => Stop::new(Kind::Button, *r, label).value(text),
        }
    }

    fn stop(&self, l: &Line, p: &(Set, Rect, String, bool)) -> Stop {
        let (set, r, text, on) = (p.0, p.1, &p.2, p.3);
        let Set::Part(_, n) = set else { return Stop::new(Kind::Text, r, text) };
        let both = |word: &str| format!("{}{}{word}", l.label, tr("：", ": "));
        let s = match &l.ctl {
            Ctl::Toggle(_) => Stop::new(Kind::Toggle, r, &l.label).on(on),
            Ctl::Key(_) => self.key_stop(&l.label, p),
            Ctl::Field(_) | Ctl::Secret if n == 0 => {
                let box_ = Self::field_of(l.what).map(|n| &self.fields[n]);
                let (text, hint) = box_.map_or(("", ""), |b| if b.hidden || b.text.is_empty() { ("", b.hint) } else { (&*b.text, "") });
                let help = [hint, &*l.sub].into_iter().filter(|t| !t.is_empty()).collect::<Vec<_>>().join(tr("，", ", "));
                return Stop::new(Kind::Field, r, &l.label).value(text).help(help).here(box_.is_some_and(|b| b.focus));
            }
            Ctl::Drop(now) => Stop::new(Kind::Drop, r, &l.label).value(now),
            Ctl::Slide(v) => {
                let end = r.right() - self.u(44.0);
                let now = match l.what {
                    What::Shadow => format!("{}%", (v * 100.0).round()),
                    What::Radius => format!("{}", (v * 40.0).round()),
                    _ => format!("{}", (v * 120.0).round()),
                };
                Stop { track: Some((r.x, end, *v)), ..Stop::new(Kind::Slider, r, &l.label).value(now) }
            }
            Ctl::Pick(_) => Stop::new(Kind::Choice, r, both(text)).on(on),
            Ctl::Buttons(_) => Stop::new(Kind::Button, r, both(text)),
            Ctl::Blends => {
                let n = n as usize;
                let word = match n.checked_sub(1).and_then(|n| BLENDS.get(n)) {
                    Some(b) => tr(b.0, b.1),
                    None if n == 0 => tr("跟图片走", "As the picture"),
                    None if n == BLENDS.len() + 1 => tr("桌面壁纸", "The desktop's picture"),
                    None => tr("自己的图片，再点一下换一张", "A picture of yours; press again for another"),
                };
                Stop::new(Kind::Choice, r, both(word)).on(on)
            }
            Ctl::Presets if n < 100 => Stop::new(Kind::Choice, r, both(text)).on(on),
            Ctl::Presets | Ctl::Field(_) | Ctl::Secret => Stop::new(Kind::Button, r, format!("{} {}", tr("删除", "Delete"), l.label)),
            Ctl::Note(_) => Stop::new(Kind::Text, r, &l.label),
        };
        s.help(&l.sub)
    }
}
