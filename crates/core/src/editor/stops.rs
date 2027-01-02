//! The bars and cards as a list, for the Tab key and for screen readers.

use super::*;
use crate::stops::{Kind as Is, Stop, View};

impl View for Editor {
    /// Places are those of the editor, as in its input.
    fn stops(&self, _: &Fonts) -> Vec<Stop> {
        let mut v = Vec::new();
        if self.help {
            let rows = self.help_rows().concat().into_iter().map(|(k, what)| format!("{k}: {what}")).collect::<Vec<_>>();
            return vec![Stop::new(Is::Text, self.screen_at(self.pointer), tr("怎么用", "How it works")).value(rows.join("\n"))];
        }
        if let Some(t) = &self.toast {
            v.push(Stop::new(Is::Text, self.toast_rect(t), t));
        }
        if !self.sel.is_empty() {
            // What is under the pointer while choosing, and what was chosen afterwards.
            v.push(Stop::new(Is::Text, self.sel, self.subject_name()).value(self.label().0).here(self.choosing));
            if self.shows_tools() {
                let (text, r) = self.label();
                v.push(Stop::new(Is::Button, r, tr("宽和高", "Width and height")).value(text));
            }
        }
        // Cards lie above the bars.
        let buttons = match self.tongue_list() {
            Some(l) => l.1,
            None => self.reading_buttons().into_iter().chain(self.talk_buttons()).chain(self.layout().1).collect(),
        };
        for b in buttons {
            let name = match (&b.cmd, b.face) {
                (Cmd::ReadClose, _) => tr("关闭", "Close").into(),
                (Cmd::ReadAll, _) => tr("复制全部", "Copy all").into(),
                (Cmd::Code(i), _) => self.reading.as_ref().and_then(|r| r.codes.get(*i)).map_or(String::new(), |c| c.1.clone()),
                (_, Face::Word(w)) if b.tip.is_empty() => w.into(),
                _ => b.tip.clone(),
            };
            let kind = match b.cmd {
                Cmd::Tool(_) | Cmd::Color(_) | Cmd::Size(_) | Cmd::Fill(_) | Cmd::Line(_) | Cmd::Text(_) => Is::Choice,
                Cmd::How(_) | Cmd::Brush(_) | Cmd::Dress(_) | Cmd::Pad(_) | Cmd::Ground(_) | Cmd::ReadShape(_) | Cmd::To(_) => Is::Choice,
                Cmd::Snap | Cmd::Translate | Cmd::Looks | Cmd::Ocr => Is::Toggle,
                _ => Is::Button,
            };
            v.push(Stop::new(kind, b.r, name).on(b.on).off(b.off));
        }
        if let Some(r) = &self.reading {
            let text = r.page.rows.iter().map(|w| w.text.as_str()).collect::<Vec<_>>().join("\n");
            if let Some(card) = self.reading_card().filter(|_| !text.is_empty()) {
                v.insert(0, Stop::new(Is::Text, card, text));
            }
        }
        if let (Some(card), Some((old, new))) = (self.talk_card(), self.talk.as_ref().and_then(|t| t.picked())) {
            v.insert(0, Stop::new(Is::Text, card, new).value(old));
        }
        v
    }
}

impl Editor {
    /// The window that was pointed at, or what else was chosen.
    fn subject_name(&self) -> String {
        let pointed = if self.choosing { !matches!(self.drag, Drag::Region { .. }) } else { self.sel == self.picked };
        if !pointed {
            return tr("选中的区域", "The chosen area").into();
        }
        let of = self.wins.iter().find(|w| w.rect.contains(self.sel.center()));
        let name = of.map_or("", |w| if w.title.is_empty() { &w.app } else { &w.title });
        if name.is_empty() { tr("整个屏幕", "Whole screen").into() } else { name.into() }
    }

    /// Whether the Tab key goes through the buttons now.
    pub fn walks(&self) -> bool {
        self.shows_tools() && self.typing.is_none() && self.sizing.is_none()
    }

    /// What should be said aloud when it changes: a short message, or the window that a click
    /// would take.
    pub fn says(&self) -> Option<String> {
        self.toast.clone().or_else(|| self.choosing.then(|| self.subject_name()))
    }

    /// Draw the ring of the Tab key around this.
    pub fn ring(&mut self, r: Option<Rect>) {
        if std::mem::replace(&mut self.ring, r) != r {
            self.refresh();
        }
    }
}
