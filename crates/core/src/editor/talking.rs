//! The area in another language, right where it stands: the original and the translation
//! take turns as the picture of the screen, so that everything else works on either.

use super::*;
use crate::field::{Field, Typed};
use crate::talk::lay::{self, Set};
use crate::talk::place::Block;
use crate::talk::tongue::{TONGUES, name};

/// What was found out about the area, and what is known of it by now.
pub struct Told {
    /// Where on the desktop.
    pub at: Rect,
    pub img: Image,
    /// Without any text.
    pub bare: Image,
    pub blocks: Vec<Block>,
    pub texts: Vec<Option<String>>,
    pub to: &'static str,
    /// More texts are on their way.
    pub busy: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum View {
    Old,
    New,
    Both,
}

pub(super) struct Talk {
    told: Told,
    /// What the user made of it; an empty one shows the original.
    own: Vec<Option<String>>,
    sets: Vec<Option<Set>>,
    view: View,
    /// Alt is held: the original for as long as that.
    peek: bool,
    /// The monitors as they were, and with the translation.
    was: Vec<Arc<Image>>,
    now: Vec<Arc<Image>>,
    pick: Option<usize>,
    edit: Option<Field>,
    /// The list of languages is open.
    tongues: bool,
    /// The original beside it, as large as there is room.
    small: std::cell::RefCell<Option<(u64, Rc<Image>)>>,
    rev: u64,
}

impl Talk {
    fn text(&self, i: usize) -> Option<&str> {
        self.own[i].as_deref().or(self.told.texts[i].as_deref()).filter(|t| !t.is_empty())
    }

    /// The chosen text, as it was and as it became.
    pub(super) fn picked(&self) -> Option<(&str, &str)> {
        let i = self.pick?;
        Some((&self.told.blocks[i].text, self.text(i).unwrap_or_default()))
    }

    pub(super) fn was(&self) -> &[Arc<Image>] {
        &self.was
    }

    pub(super) fn is_both(&self) -> bool {
        self.view == View::Both
    }

    /// What a text covers, as it was or as it is.
    fn area(&self, i: usize) -> Rect {
        let b = &self.told.blocks[i];
        self.sets[i].as_ref().map_or(b.area(), |s| s.area(b).union(&b.area()))
    }

    fn seen(&self) -> View {
        if self.peek { View::Old } else { self.view }
    }
}

/// Letters in a row of the card, and its height.
const LINE: f32 = 20.0;
const PX: f32 = 13.5;

impl Editor {
    // ---- news -----------------------------------------------------------------------------

    /// Show a translation, as far as it is there.
    pub fn show_talk(&mut self, told: Told) {
        self.drop_talk();
        self.toast = None;
        self.reading = None;
        self.styling = false;
        let n = told.blocks.len();
        let was: Vec<Arc<Image>> = self.shots.iter().map(|s| s.img.clone()).collect();
        self.talk = Some(Talk {
            own: vec![None; n],
            sets: Vec::new(),
            view: View::New,
            peek: false,
            now: was.clone(),
            was,
            pick: None,
            edit: None,
            tongues: false,
            small: Default::default(),
            rev: 0,
            told,
        });
        self.set_talk();
        self.refresh();
    }

    /// More of the answer.
    pub fn more_talk(&mut self, new: &[(usize, String)]) {
        let Some(mut t) = self.talk.take() else { return };
        let hidden = t.seen() == View::Old;
        for (i, text) in new {
            if *i >= t.told.blocks.len() {
                continue;
            }
            t.told.texts[*i] = Some(text.clone());
            if t.own[*i].is_some() {
                continue;
            }
            // Only this place changes, and the others stay as they are.
            let b = &t.told.blocks[*i];
            let Some(set) = lay::set(&self.fonts, b, text) else { continue };
            let at = t.told.at;
            self.shots.iter_mut().zip(&t.was).for_each(|(s, w)| s.img = w.clone());
            for (now, s) in t.now.iter_mut().zip(&self.shots) {
                let to = s.rect.intersect(&at);
                if to.is_empty() {
                    continue;
                }
                // Over more than one monitor a text is set as a whole, and each takes its part.
                let img = Arc::make_mut(now);
                let area = b.area().union(&set.area(b)).grow(b.px as i32 + 8).intersect(&t.told.img.rect());
                let mut part = img_part(img, area.offset(at.x - s.rect.x, at.y - s.rect.y));
                let bare = img_part(&t.told.bare, area);
                let moved = b.moved(-area.x, -area.y);
                lay::put(&self.fonts, &mut part, &bare, &moved, &set);
                img.blit(&part, area.x + at.x - s.rect.x, area.y + at.y - s.rect.y);
            }
            t.sets[*i] = Some(set);
            t.rev += 1;
        }
        if !hidden {
            self.shots.iter_mut().zip(&t.now).for_each(|(s, n)| s.img = n.clone());
        }
        self.damage.add(t.told.at);
        self.talk = Some(t);
        self.refresh();
    }

    /// Nothing more comes; with a word about it, if there is one to say.
    pub fn end_talk(&mut self, note: Option<String>) {
        if let Some(t) = &mut self.talk {
            t.told.busy = false;
            t.rev += 1;
        }
        self.toast = note;
        self.refresh();
    }

    /// Whether there is a translation of what is chosen now.
    pub fn has_talk(&self) -> bool {
        self.talk.as_ref().is_some_and(|t| t.told.at.contains_rect(&self.sel))
    }

    /// Everything new again: after the user changed something, and at the start.
    fn set_talk(&mut self) {
        let Some(mut t) = self.talk.take() else { return };
        self.shots.iter_mut().zip(&t.was).for_each(|(s, w)| s.img = w.clone());
        t.sets = (0..t.told.blocks.len()).map(|i| t.text(i).and_then(|x| lay::set(&self.fonts, &t.told.blocks[i], x))).collect();
        let pic = lay::paint(&self.fonts, &t.told.img, &t.told.bare, &t.told.blocks, &t.sets);
        for (now, s) in t.now.iter_mut().zip(&self.shots) {
            if s.rect.intersects(&t.told.at) {
                let mut img = (*s.img).clone();
                img.blit(&pic, t.told.at.x - s.rect.x, t.told.at.y - s.rect.y);
                *now = Arc::new(img);
            }
        }
        t.rev += 1;
        self.talk = Some(t);
        self.turn_talk();
    }

    /// The picture that fits what the user wants to see.
    fn turn_talk(&mut self) {
        if let Some(t) = &self.talk {
            let from = if t.seen() == View::Old { &t.was } else { &t.now };
            self.shots.iter_mut().zip(from).for_each(|(s, i)| s.img = i.clone());
            self.damage.add(t.told.at);
        }
    }

    /// Back to the screen as it was.
    pub(super) fn drop_talk(&mut self) {
        if let Some(t) = self.talk.take() {
            self.shots.iter_mut().zip(t.was).for_each(|(s, w)| s.img = w);
            self.damage.add(t.told.at);
        }
    }

    pub(super) fn peek(&mut self, on: bool) {
        if let Some(t) = &mut self.talk
            && t.peek != on
            && t.edit.is_none()
        {
            t.peek = on;
            self.turn_talk();
        }
    }

    // ---- what is done to it -----------------------------------------------------------------

    pub(super) fn talk_cmd(&mut self, c: Cmd) -> Option<Action> {
        match c {
            Cmd::Translate => {
                self.stop_typing();
                if !self.has_talk() {
                    return Some(Action::Translate);
                }
                let t = self.talk.as_mut()?;
                let next = if t.view == View::Old { View::New } else { View::Old };
                return self.talk_cmd(Cmd::View(next));
            }
            Cmd::View(v) => {
                self.end_edit();
                let t = self.talk.as_mut()?;
                (t.view, t.pick, t.peek) = (v, None, false);
                self.turn_talk();
            }
            Cmd::Tongues => {
                let t = self.talk.as_mut()?;
                t.tongues ^= true;
                t.pick = None;
            }
            Cmd::To(i) => {
                let t = self.talk.as_mut()?;
                t.tongues = false;
                return Some(Action::Into(TONGUES[i as usize % TONGUES.len()].0));
            }
            Cmd::TalkAgain => return Some(Action::Into(self.talk.as_ref()?.told.to)),
            Cmd::TalkCopy => {
                let t = self.talk.as_ref()?;
                let all: Vec<&str> = (0..t.sets.len()).map(|i| t.text(i).unwrap_or(&t.told.blocks[i].text)).collect();
                return Some(Action::CopyText(all.join("\n"), false));
            }
            Cmd::OneCopy | Cmd::OneOld => {
                self.end_edit();
                let t = self.talk.as_ref()?;
                let i = t.pick?;
                let old = &t.told.blocks[i].text;
                return Some(Action::CopyText(if c == Cmd::OneOld { old } else { t.text(i).unwrap_or(old) }.to_string(), false));
            }
            Cmd::OneEdit => {
                let t = self.talk.as_mut()?;
                let i = t.pick?;
                let mut f = Field::new(t.text(i).unwrap_or(&t.told.blocks[i].text), "");
                f.focus = true;
                t.edit = Some(f);
            }
            Cmd::OneBack => {
                let t = self.talk.as_mut()?;
                let i = t.pick?;
                t.edit = None;
                // Between the translation and the original.
                t.own[i] = if t.text(i).is_some() { Some(String::new()) } else { None };
                self.set_talk();
            }
            Cmd::OneWord => {
                self.end_edit();
                let t = self.talk.as_ref()?;
                let i = t.pick?;
                let old = t.told.blocks[i].text.clone();
                return Some(Action::Word(old.clone(), t.text(i).map_or(old, String::from)));
            }
            _ => {}
        }
        None
    }

    /// Take over what was typed.
    fn end_edit(&mut self) {
        let Some(t) = &mut self.talk else { return };
        let (Some(f), Some(i)) = (t.edit.take(), t.pick) else { return };
        let new = f.text.trim().to_string();
        if Some(new.as_str()) != t.text(i) && !new.is_empty() {
            t.own[i] = Some(new);
            self.set_talk();
        }
    }

    pub(super) fn talk_is_typing(&self) -> bool {
        self.talk.as_ref().is_some_and(|t| t.edit.is_some())
    }

    fn field_box(&self) -> Option<Rect> {
        let (card, s) = (self.talk_card()?, self.scale());
        let (_, y) = self.card_rows(card.w);
        Some(rect(card.x + (12.0 * s) as i32, card.y + y, card.w - (24.0 * s) as i32, (34.0 * s) as i32))
    }

    pub(super) fn talk_caret(&self) -> Option<Rect> {
        let f = self.talk.as_ref()?.edit.as_ref()?;
        Some(f.caret_rect(self.field_box()?, self.scale(), &self.fonts))
    }

    /// An input for the box in the card. True if it was one.
    pub(super) fn talk_type(&mut self, i: &Input) -> Option<Option<Action>> {
        let (r, s) = (self.field_box()?, self.scale());
        let f = self.talk.as_mut()?.edit.as_mut()?;
        let is_for = match i {
            Input::Key(..) | Input::Text(_) | Input::Preedit(..) => true,
            Input::Down { at, .. } => r.contains(*at),
            _ => false,
        };
        if !is_for {
            return None;
        }
        Some(match f.input(i, r, s, &self.fonts) {
            Typed::Enter => {
                self.end_edit();
                None
            }
            Typed::Esc => {
                self.talk.as_mut()?.edit = None;
                None
            }
            Typed::Copy | Typed::Cut if f.chosen().is_empty() => None,
            t @ (Typed::Copy | Typed::Cut) => {
                let text = f.chosen().to_string();
                if t == Typed::Cut {
                    f.cut();
                }
                Some(Action::CopyText(text, false))
            }
            Typed::Paste => Some(Action::PasteText),
            _ => None,
        })
    }

    /// Esc and the right button close what is open, one after the other.
    pub(super) fn talk_back(&mut self, leave: bool) -> bool {
        let Some(t) = &mut self.talk else { return false };
        if t.tongues {
            t.tongues = false;
        } else if t.pick.is_some() {
            t.pick = None;
        } else if !leave {
            self.drop_talk();
        } else {
            return false;
        }
        true
    }

    /// A press on the card, on the list, or beside them. True if that was all it was.
    pub(super) fn talk_press(&mut self, p: Point) -> bool {
        if self.talk_covers(p) {
            return true;
        }
        self.end_edit();
        let Some(t) = &mut self.talk else { return false };
        let open = std::mem::take(&mut t.tongues);
        t.pick = None;
        open
    }

    pub(super) fn talk_picked(&self) -> bool {
        self.talk.as_ref().is_some_and(|t| t.pick.is_some())
    }

    pub(super) fn talk_pick(&mut self, i: usize) {
        if let Some(t) = &mut self.talk {
            t.pick = Some(i);
        }
    }

    /// Whether the card or the list is there.
    pub(super) fn talk_covers(&self, p: Point) -> bool {
        self.talk_card().is_some_and(|r| r.contains(p)) || self.tongue_list().is_some_and(|l| l.0.contains(p))
    }

    /// The text at `p`, as it is shown.
    pub(super) fn talk_at(&self, p: Point) -> Option<usize> {
        let t = self.talk.as_ref().filter(|t| t.seen() != View::Old && self.sel.contains(p))?;
        let q = p - pt(t.told.at.x, t.told.at.y);
        let talks = |i: &usize| t.told.texts[*i].is_some() || t.own[*i].is_some();
        (0..t.told.blocks.len()).filter(talks).find(|i| t.area(*i).grow(4).contains(q))
    }

    // ---- what is shown ------------------------------------------------------------------------

    /// The row below the picture while there is a translation.
    pub(super) fn talk_props(&self) -> Vec<Vec<(Cmd, Face, bool, String)>> {
        let Some(t) = &self.talk else { return Vec::new() };
        let view = |v: View, word: &'static str, tip: &str| (Cmd::View(v), Face::Word(word), t.view == v, tip.to_string());
        vec![
            vec![
                view(View::Old, tr("原文", "Original"), tr("也可以按住 Alt 看一眼", "Or hold Alt for a look")),
                view(View::New, tr("译文", "Translation"), tr("点一句可以复制或修改", "Click a text to copy or change it")),
                view(View::Both, tr("对照", "Both"), tr("原文和译文并排，复制、保存也是两张并排", "Side by side, also in what you copy or save")),
            ],
            vec![(Cmd::Tongues, Face::Word(name(t.told.to)), t.tongues, tr("换一种语言", "Another language").into())],
            vec![
                (Cmd::TalkCopy, Face::Icon(Icon::Copy), false, tr("复制全部译文", "Copy all of the translation").into()),
                (Cmd::TalkAgain, Face::Icon(Icon::Again), false, tr("重新翻译", "Translate again").into()),
                (Cmd::TalkSettings, Face::Icon(Icon::Sliders), false, tr("翻译设置", "Settings for translations").into()),
            ],
        ]
    }

    /// All languages, above the word that opened them.
    pub(super) fn tongue_list(&self) -> Option<(Rect, Vec<Btn>)> {
        let t = self.talk.as_ref().filter(|t| t.tongues)?;
        let s = self.scale();
        let u = |v: f32| (v * s).round() as i32;
        let (bars, btns) = self.layout();
        let from = btns.iter().find(|b| b.cmd == Cmd::Tongues)?.r;
        let (w, h, pad) = (u(132.0), u(30.0), u(8.0));
        let n = TONGUES.len() as i32;
        let rows = (n + 2) / 3;
        let (pw, ph) = (w * 3 + pad * 2, rows * h + pad * 2);
        let all = bars.iter().fold(Rect::EMPTY, |a, r| a.union(r));
        let mon = self.screen_at(from.center());
        let y = if all.bottom() + u(6.0) + ph <= mon.bottom() { all.bottom() + u(6.0) } else { all.y - u(6.0) - ph };
        let r = rect(from.center().x - pw / 2, y, pw, ph).clamp_into(&mon);
        let one = |i: i32| Btn {
            r: rect(r.x + pad + i / rows * w, r.y + pad + i % rows * h, w, h),
            cmd: Cmd::To(i as u8),
            face: Face::Word(TONGUES[i as usize].1),
            on: TONGUES[i as usize].0 == t.told.to,
            off: false,
            tip: String::new(),
        };
        Some((r, (0..n).map(one).collect()))
    }

    /// The original of the chosen text and its translation, in rows.
    fn card_texts(&self, w: i32) -> [Vec<crate::text::Line>; 2] {
        let none = || [Vec::new(), Vec::new()];
        let Some(t) = &self.talk else { return none() };
        let Some(i) = t.pick else { return none() };
        let s = self.scale();
        let wrap = |x: &str| self.fonts.wrap(x, PX * s, Some(w as f32 - 32.0 * s));
        [wrap(&t.told.blocks[i].text), t.text(i).filter(|_| t.edit.is_none()).map_or(Vec::new(), wrap)]
    }

    /// Where the original begins and where the translation does.
    fn card_rows(&self, w: i32) -> (i32, i32) {
        let s = self.scale();
        let top = (12.0 * s) as i32;
        (top, top + (self.card_texts(w)[0].len().min(5) as f32 * LINE * s) as i32 + (8.0 * s) as i32)
    }

    pub(super) fn talk_card(&self) -> Option<Rect> {
        let t = self.talk.as_ref()?;
        let b = &t.told.blocks[t.pick?];
        let s = self.scale();
        let u = |v: f32| (v * s).round() as i32;
        let at = b.area().offset(t.told.at.x, t.told.at.y);
        let mon = self.screen_at(at.center());
        let w = u(400.0).min(mon.w - u(16.0));
        let new = if t.edit.is_some() { u(38.0) } else { (self.card_texts(w)[1].len().min(8) as f32 * LINE * s) as i32 };
        let h = self.card_rows(w).1 + new + u(50.0);
        let gap = u(10.0);
        let y = if at.bottom() + gap + h <= mon.bottom() { at.bottom() + gap } else { at.y - gap - h };
        Some(rect(at.x - u(16.0), y, w, h).clamp_into(&mon.grow(-u(6.0))))
    }

    pub(super) fn talk_buttons(&self) -> Vec<Btn> {
        let mut v = self.tongue_list().map_or(Vec::new(), |l| l.1);
        let (Some(card), Some(t)) = (self.talk_card(), &self.talk) else { return v };
        let Some(i) = t.pick else { return v };
        let s = self.scale();
        let u = |v: f32| (v * s).round() as i32;
        let has = t.text(i).is_some();
        let short = t.told.blocks[i].text.chars().count() <= 60;
        let mut x = card.x + u(10.0);
        let all = [
            (Cmd::OneCopy, tr("复制译文", "Copy"), has),
            (Cmd::OneOld, tr("复制原文", "Copy original"), true),
            (Cmd::OneEdit, tr("修改", "Change"), t.edit.is_none()),
            (Cmd::OneBack, if has { tr("用原文", "Use original") } else { tr("用译文", "Use translation") }, true),
            (Cmd::OneWord, tr("以后都这样译", "Always so"), short),
        ];
        for (cmd, word, _) in all.into_iter().filter(|a| a.2) {
            let w = self.fonts.width(word, 13.0 * s) as i32 + u(16.0);
            v.push(Btn { r: rect(x, card.bottom() - u(38.0), w, u(28.0)), cmd, face: Face::Word(word), on: false, off: false, tip: String::new() });
            x += w + u(2.0);
        }
        v
    }

    /// Where the original goes that stands beside the translation: the widest free place.
    fn beside(&self) -> Option<Rect> {
        self.talk.as_ref().filter(|t| t.view == View::Both && !t.peek)?;
        if !self.shows_tools() {
            return None;
        }
        let s = self.scale();
        let gap = (14.0 * s) as i32;
        let mon = self.screen_at(self.sel.center()).grow(-gap);
        let bars = self.layout().0.iter().fold(self.sel, |a, b| a.union(b));
        let sel = self.sel;
        let spots = [
            rect(sel.right() + gap, mon.y, mon.right() - sel.right() - gap, mon.h),
            rect(mon.x, mon.y, sel.x - gap - mon.x, mon.h),
            rect(mon.x, mon.y, mon.w, sel.y.min(bars.y) - gap - mon.y),
            rect(mon.x, bars.bottom() + gap, mon.w, mon.bottom() - bars.bottom() - gap),
        ];
        let size = |r: &Rect| (r.w as f32 / sel.w as f32).min(r.h as f32 / sel.h as f32).min(1.0);
        let best = (0..4).max_by(|a, b| size(&spots[*a]).total_cmp(&size(&spots[*b]))).unwrap_or(0);
        let k = size(&spots[best]);
        // No room at all: in a corner of it then, so that it is there at least.
        if k < 0.3 {
            let k = 0.45f32.min(mon.w as f32 / sel.w as f32);
            let (w, h) = ((sel.w as f32 * k) as i32, (sel.h as f32 * k) as i32);
            let on = sel.intersect(&mon);
            return Some(rect(on.right() - w - gap, on.y + gap, w, h.min(mon.h)));
        }
        let (w, h) = (((sel.w as f32 * k) as i32).max(8), ((sel.h as f32 * k) as i32).max(8));
        let r = spots[best];
        Some(match best {
            0 => rect(r.x, sel.y.clamp(mon.y, (mon.bottom() - h).max(mon.y)), w, h),
            1 => rect(r.right() - w, sel.y.clamp(mon.y, (mon.bottom() - h).max(mon.y)), w, h),
            2 => rect(sel.x.clamp(mon.x, (mon.right() - w).max(mon.x)), r.bottom() - h, w, h),
            _ => rect(sel.x.clamp(mon.x, (mon.right() - w).max(mon.x)), r.y, w, h),
        })
    }

    /// What the picture beside it depends on.
    fn beside_key(&self) -> u64 {
        let drawn = self.annots.iter().fold(7u64, |h, a| h.wrapping_mul(31) ^ a.rev);
        drawn ^ (self.sel.x as u64) << 40 ^ (self.sel.y as u64) << 20 ^ (self.sel.w as u64) << 30 ^ self.sel.h as u64
    }

    pub(super) fn talk_zones(&self, z: &mut dyn FnMut(u32, Rect, u64)) {
        let Some(t) = &self.talk else { return };
        let s = self.scale();
        let hot = sig(&format!("{:?}", self.hover));
        if let Some(c) = self.talk_card() {
            let typed = t.edit.as_ref().map_or(0, |f| sig(&format!("{f:?}")));
            z(K_TALK, panel_bounds(c, s), hot ^ typed ^ t.rev << 8);
        }
        if let Some((r, _)) = self.tongue_list() {
            z(K_TALK + 1, panel_bounds(r, s), hot);
        }
        if let Some(r) = self.beside() {
            z(K_TALK + 2, panel_bounds(r, s), self.beside_key());
        }
        if let Some(r) = t.pick.map(|i| t.area(i).offset(t.told.at.x, t.told.at.y)) {
            z(K_TALK + 3, r.grow((8.0 * s) as i32), t.rev);
        }
    }

    pub(super) fn paint_talk(&self, c: &mut Canvas, s: f32) {
        let Some(t) = &self.talk else { return };
        let th = theme();
        let u = |v: f32| (v * s).round() as i32;
        if let Some(r) = self.beside()
            && c.sees(panel_bounds(r, s))
        {
            let key = self.beside_key();
            let old = t.small.borrow().clone().filter(|i| i.0 == key && (i.1.w, i.1.h) == (r.w, r.h));
            let img = old.map(|i| i.1).unwrap_or_else(|| {
                let whole = self.flat_of(self.sel, true);
                Rc::new(if (whole.w, whole.h) == (r.w, r.h) { whole } else { whole.resized(r.w, r.h) })
            });
            panel(c, r.grow(u(4.0)), 8.0 * s, s);
            c.blit(&img, pt(r.x, r.y));
            *t.small.borrow_mut() = Some((key, img));
        }
        if let Some((r, btns)) = self.tongue_list()
            && c.sees(panel_bounds(r, s))
        {
            panel(c, r, 11.0 * s, s);
            btns.iter().for_each(|b| self.paint_word(c, b, s));
        }
        let (Some(card), Some(i)) = (self.talk_card(), t.pick) else { return };
        let at = t.area(i).offset(t.told.at.x, t.told.at.y).grow(u(4.0));
        c.stroke_rrect(at, 4.0 * s, 1.5 * s, ui::ACCENT);
        if !c.sees(panel_bounds(card, s)) {
            return;
        }
        panel(c, card, 12.0 * s, s);
        let [old, new] = self.card_texts(card.w);
        let (a, b) = self.card_rows(card.w);
        let base = self.fonts.metrics(PX * s).0 as i32;
        for (lines, y, most, ink) in [(&old, a, 5, th.faint), (&new, b, 8, th.text)] {
            for (k, l) in lines.iter().take(most).enumerate() {
                let y = card.y + y + (k as f32 * LINE * s) as i32 + base;
                self.fonts.draw(c, l, (card.x + u(16.0)) as f32, y, PX * s, ink);
            }
        }
        if let (Some(f), Some(r)) = (&t.edit, self.field_box()) {
            f.paint(c, r, s, &self.fonts, false);
        }
        self.talk_buttons().iter().filter(|b| card.contains_rect(&b.r)).for_each(|b| self.paint_word(c, b, s));
    }

    /// A button that is a word.
    pub(super) fn paint_word(&self, c: &mut Canvas, b: &Btn, s: f32) {
        let Face::Word(w) = b.face else { return };
        let t = theme();
        let hot = self.hover == Some(b.cmd);
        let r = b.r.grow(-(1.0 * s) as i32);
        if b.on || hot {
            c.fill_rrect(r, 7.0 * s, if b.on { t.soft_accent } else { t.hover });
        }
        self.fonts.put_centered(c, w, r, 13.0 * s, if b.on { t.accent } else { t.text });
    }
}

fn img_part(img: &Image, r: Rect) -> Image {
    let mut out = Image::new(r.w, r.h);
    out.blit(img, -r.x, -r.y);
    out
}
