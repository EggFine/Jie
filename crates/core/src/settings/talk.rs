//! The page about translations, and the lists that open on it.

use super::*;
use crate::talk::model::{Model, SERVICES, THINKS, Way, service};
use crate::talk::tongue::{TONGUES, name};

pub(super) const KEY: usize = 4;
const ADDRESS: usize = 5;
const WORDBOOK: usize = 6;
const NEVER_SENT: usize = 7;
const WARMTH: usize = 8;
const MOST: usize = 9;
const EXTRA: usize = 10;
pub(super) const FILTER: usize = 11;

/// What the boxes of this page are for, from [`KEY`] on.
pub(super) const BOXES: [What; 8] =
    [What::TalkKey, What::TalkAddress, What::TalkWords, What::TalkNever, What::TalkWarmth, What::TalkMost, What::TalkExtra, What::Filter];

/// A list that is open over the page.
pub(super) struct Open {
    what: What,
    /// What is written, and a word about it.
    all: Vec<(String, String)>,
    /// What stands for it in the settings.
    values: Vec<String>,
    scroll: usize,
}

type Lies = (Rect, Option<Rect>, Vec<(usize, Rect)>);

/// Rows of a list that are seen at once.
const SEEN: usize = 9;
const ITEM: f32 = 32.0;

pub(super) fn fields(c: &Config) -> [Field; 8] {
    let t = &c.talks;
    let number = |n: Option<String>| n.unwrap_or_default();
    let own = tr("不填就用它自己的", "Empty for its own");
    let mut key = Field::new("", tr("粘贴在这里", "Paste it here"));
    key.hidden = true;
    [
        key,
        Field::new(&t.setup.base, "https://…/v1"),
        Field::new(&words_to_text(&t.words), tr("pull request=合并请求，Aurora", "Aurora, build=compilation")),
        Field::new(&t.never.join(", "), tr("软件名，用逗号隔开", "Program names, with commas")),
        Field::new(&number(t.setup.warmth.map(|w| format!("{}", w as f32 / 100.0))), own),
        Field::new(&number(t.setup.most.map(|m| m.to_string())), own),
        Field::new(&t.setup.extra, r#"{"top_p": 0.9}"#),
        Field::new("", tr("输入几个字来找", "Type to find")),
    ]
}

/// "a=b, c": what becomes of a word, or a word that stays.
fn words_to_text(w: &[(String, String)]) -> String {
    w.iter().map(|w| if w.0 == w.1 { w.0.clone() } else { format!("{}={}", w.0, w.1) }).collect::<Vec<_>>().join(", ")
}

fn words_from_text(t: &str) -> Vec<(String, String)> {
    let one = |p: &str| {
        let (a, b) = p.split_once(['=', '＝']).unwrap_or((p, p));
        (a.trim().to_string(), b.trim().to_string())
    };
    t.split([',', '，', '、', '\n']).map(one).filter(|w| !w.0.is_empty() && !w.1.is_empty()).collect()
}

impl Settings {
    pub(super) fn talk_lines(&self) -> Vec<Line> {
        let t = &self.config.talks;
        let l = |what: What, label: &str, sub: &str, ctl: Ctl| Line { what, label: label.into(), sub: sub.into(), ctl };
        let pick = |all: &[(&str, bool)]| Ctl::Pick(all.iter().map(|a| (a.0.to_string(), a.1)).collect());
        let it = service(&t.setup.service);
        let local = t.setup.is_local() || it.is_some_and(|s| s.local);
        let tool = t.setup.is_tool();
        if self.more {
            let way = t.setup.way();
            let mut v = Vec::new();
            if !tool {
                let ways = pick(&[("Chat", way == Way::Chat), ("Responses", way == Way::Responses), ("Messages", way == Way::Messages)]);
                v.push(l(What::TalkWay, tr("接口", "Interface"), "", ways));
            }
            if !tool && it.is_none_or(|s| s.code != "other") {
                v.push(l(What::TalkAddress, tr("地址", "Address"), tr("有中转时才改", "Only for a relay"), Ctl::Field(ADDRESS as u8)));
            }
            let over_the_net = [
                l(What::TalkWarmth, tr("随意程度", "Temperature"), tr("0 最死板，2 最放飞", "0 is strict, 2 is wild"), Ctl::Field(WARMTH as u8)),
                l(What::TalkMost, tr("回答最长多少 token", "Longest answer, in tokens"), "", Ctl::Field(MOST as u8)),
                l(
                    What::TalkExtra,
                    tr("附加参数", "More parameters"),
                    tr("JSON，会合进每次请求", "JSON that goes into every request"),
                    Ctl::Field(EXTRA as u8),
                ),
            ];
            v.extend(over_the_net.into_iter().filter(|_| !tool));
            v.extend([
                l(What::TalkWords, tr("固定译法", "Glossary"), tr("只写原词就保持不变", "A word alone stays as it is"), Ctl::Field(WORDBOOK as u8)),
                l(
                    What::TalkNever,
                    tr("这些软件的画面不发", "Never send these programs"),
                    tr("密码管理器本来就不发", "Password managers never are"),
                    Ctl::Field(NEVER_SENT as u8),
                ),
                l(What::TalkMore, "", "", Ctl::Buttons(vec![tr("返回", "Back").into()])),
            ]);
            return v;
        }
        let sub = match (t.on, local) {
            (true, _) if tool => tr(
                "文字会交给下面的程序，由它去问；邮箱、电话、卡号、密码遮住再给",
                "Text goes to the program below, without addresses, numbers and passwords",
            ),
            (true, true) => tr("问的是本机的模型，什么都不发出去", "Asks a model on this computer; nothing leaves it"),
            (true, false) => {
                tr("文字会发给下面的服务；邮箱、电话、卡号、密码遮住再发", "Text goes to the service below, without addresses, numbers and passwords")
            }
            _ => tr(
                "没开之前什么都不发出去，只有简体和繁体能互换",
                "Nothing leaves before this is on; only the two kinds of Chinese turn into each other",
            ),
        };
        let mut v = vec![
            l(What::TalkOn, tr("用大模型翻译", "Translate with a model"), sub, Ctl::Toggle(t.on)),
            l(What::TalkTo, tr("译成", "Into"), "", Ctl::Drop(name(t.to()).into())),
            l(What::TalkSecond, tr("原文已经是这种语言时，译成", "If it is in that already, into"), "", Ctl::Drop(name(t.second()).into())),
        ];
        if !t.on {
            return v;
        }
        let who = match it {
            Some(s) if s.code == "other" => tr("别的服务", "Another service").to_string(),
            Some(s) => s.name.to_string(),
            None => tr("选一个", "Choose one").into(),
        };
        v.push(l(What::TalkService, tr("服务", "Service"), "", Ctl::Drop(who)));
        let Some(s) = it else { return v };
        if s.code == "other" {
            let sub = tr("兼容 OpenAI 或 Claude 接口的都行", "Anything that speaks like OpenAI or Claude");
            v.push(l(What::TalkAddress, tr("地址", "Address"), sub, Ctl::Field(ADDRESS as u8)));
        } else if s.homes.len() > 1 {
            let all: Vec<(&str, bool)> = s.homes.iter().map(|h| (tr(h.0, h.1), h.2 == t.setup.base)).collect();
            v.push(l(What::TalkHome, tr("地区", "Region"), tr("跟申请密钥的网站一致", "Where the key comes from"), pick(&all)));
        }
        if tool {
            let sub = match s.code {
                "apple" => tr(
                    "macOS 26 起能用；语言在“系统设置 > 通用 > 语言与地区 > 翻译语言”里下载",
                    "From macOS 26 on; fetch languages in System Settings > General > Language & Region",
                ),
                "agy" => tr(
                    "谷歌不一定许别的软件这样用它，账号有被停的可能",
                    "Google may not allow other programs to use it like this, and may suspend the account",
                ),
                _ => tr("用你自己登录的账号和额度，要等几秒", "With your own account and allowance; takes some seconds"),
            };
            let there = self.tools.contains(&s.code);
            let apple = t.setup.is_apple();
            let note = match (there, apple) {
                (true, true) => tr("能用", "Ready"),
                (true, _) => tr("装好了", "Installed"),
                (_, true) => tr("用不了", "Not available"),
                _ => tr("没找到", "Not found"),
            };
            let label = if apple {
                tr("系统自带，不联网", "Part of the system, offline")
            } else {
                tr("这台电脑上的程序", "On this computer")
            };
            v.push(l(What::TalkTool, label, sub, Ctl::Note(note.into())));
        } else if !local {
            let sub = if self.key_there {
                tr("存在系统自带的密码柜里", "Kept in the system's own keyring")
            } else {
                tr("会存进系统自带的密码柜，不写进文件", "Goes into the keyring, never into a file")
            };
            v.push(l(What::TalkKey, tr("密钥", "Key"), sub, Ctl::Secret));
        }
        let none = if tool { tr("它自己的", "Its own") } else { tr("选一个", "Choose one") };
        let model = if t.setup.model.is_empty() { none.to_string() } else { t.setup.model.clone() };
        if !matches!(s.code, "dsh" | "apple") {
            v.push(l(What::TalkModel, tr("模型", "Model"), "", Ctl::Drop(model)));
        }
        let words = [tr("自动", "Auto"), tr("不想", "Off"), tr("少", "Low"), tr("中", "Medium"), tr("多", "High")];
        let all: Vec<(&str, bool)> = THINKS.iter().zip(words).map(|(k, w)| (w, *k == t.setup.think)).collect();
        if !tool || matches!(s.code, "codex" | "agy") {
            v.push(l(What::TalkThink, tr("想多久再译", "Thinking"), tr("想得少就快", "Less is faster"), pick(&all)));
        }
        let sub = tr("更懂语境，也更慢更贵；隐私内容同样遮住", "It sees what a word is for; slower and dearer, private things are covered");
        if !tool || s.code == "codex" {
            v.push(l(What::TalkSees, tr("把截图也给它看", "Let it see the picture"), sub, Ctl::Toggle(t.setup.sees)));
        }
        v.push(l(What::TalkMore, "", "", Ctl::Buttons(vec![tr("试一下", "Try it").into(), tr("更多设置", "More").into()])));
        v
    }

    /// A press on one of the rows.
    pub(super) fn talk_press(&mut self, what: What, n: usize) -> Wish {
        let t = &mut self.config.talks;
        match what {
            What::TalkOn => t.on ^= true,
            What::TalkHome => {
                if let Some(h) = service(&t.setup.service).and_then(|s| s.homes.get(n)) {
                    t.setup.base = h.2.into();
                    let base = t.setup.base.clone();
                    self.fields[ADDRESS].set(&base);
                }
            }
            What::TalkKey if n == 1 => return Wish::DropKey,
            What::TalkThink => t.setup.think = THINKS[n],
            What::TalkSees => t.setup.sees ^= true,
            What::TalkWay => {
                let way = [Way::Chat, Way::Responses, Way::Messages][n];
                let own = service(&t.setup.service).map(|s| s.way);
                t.setup.way = (own != Some(way)).then_some(way);
            }
            What::TalkMore if !self.more && n == 0 => return Wish::TryTalk,
            What::TalkMore => {
                self.more ^= true;
                return Wish::Repaint;
            }
            What::TalkTo | What::TalkSecond | What::TalkService | What::TalkModel => {
                self.open_list(what);
                return if what == What::TalkModel && self.models.is_empty() && !self.config.talks.setup.is_tool() {
                    Wish::Models
                } else {
                    Wish::Repaint
                };
            }
            _ => {
                if let Some(n) = Self::field_of(what) {
                    self.fields[n].focus = true;
                }
                return Wish::Repaint;
            }
        }
        Wish::Changed
    }

    pub(super) fn talk_typed(&mut self, n: usize) -> Wish {
        let text = self.fields[n].text.trim().to_string();
        let t = &mut self.config.talks;
        match n {
            ADDRESS => t.setup.base = text.trim_end_matches('/').into(),
            WORDBOOK => t.words = words_from_text(&text),
            NEVER_SENT => t.never = text.split([',', '，', '、']).map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect(),
            WARMTH => t.setup.warmth = text.parse::<f32>().ok().map(|w| (w.clamp(0.0, 2.0) * 100.0).round() as u16),
            MOST => t.setup.most = text.parse().ok().filter(|m| (1..=1 << 20).contains(m)),
            EXTRA => {
                self.note = if text.is_empty() || crate::talk::json::Json::parse(&text).is_some_and(|j| matches!(j, crate::talk::json::Json::Obj(_)))
                {
                    String::new()
                } else {
                    tr("这还不是完整的 JSON", "This is not JSON yet").into()
                };
                t.setup.extra = text;
            }
            FILTER => {
                if let Some(o) = &mut self.open {
                    o.scroll = 0;
                }
                return Wish::Repaint;
            }
            _ => return Wish::Repaint,
        }
        Wish::Changed
    }

    /// The key that was typed, once: it is not kept in here.
    pub fn take_key(&mut self) -> Option<String> {
        let t = std::mem::take(&mut self.fields[KEY].text);
        self.fields[KEY].set("");
        let t: String = t.chars().filter(|c| !c.is_whitespace()).collect();
        (!t.is_empty()).then_some(t)
    }

    /// Which models there are, now that the service was asked.
    pub fn set_models(&mut self, all: Vec<Model>) -> bool {
        self.models = all;
        if self.open.as_ref().is_some_and(|o| o.what == What::TalkModel) {
            self.open_list(What::TalkModel);
        }
        let now = &self.config.talks.setup.model;
        if now.is_empty()
            && let Some(m) = crate::talk::model::usual(&self.models)
        {
            self.config.talks.setup.model = m.id.clone();
            return true;
        }
        false
    }

    // ---- lists ------------------------------------------------------------------------------

    fn open_list(&mut self, what: What) {
        let plain = |t: &str| (t.to_string(), String::new());
        let (all, values): (Vec<(String, String)>, Vec<String>) = match what {
            What::TalkService => SERVICES
                .iter()
                .filter(|s| s.code != "apple" || cfg!(target_os = "macos"))
                .map(|s| {
                    let about = match s.way {
                        Way::Tool if s.local => tr("系统自带，不联网", "Part of the system"),
                        Way::Tool if self.tools.contains(&s.code) => tr("电脑里的程序", "A program of yours"),
                        Way::Tool => tr("电脑里没有", "Not installed"),
                        _ if s.local => tr("在本机，不联网", "On this computer"),
                        _ => "",
                    };
                    let name = if s.code == "other" { tr("别的服务", "Another service") } else { s.name };
                    ((name.to_string(), about.to_string()), s.code.to_string())
                })
                .unzip(),
            // A program doesn't tell which ones it has; a name can be typed.
            What::TalkModel if self.config.talks.setup.is_tool() => (vec![plain(tr("它自己的", "Its own"))], vec![String::new()]),
            What::TalkModel => self
                .models
                .iter()
                .map(|m| ((m.id.clone(), if m.sees == Some(true) { tr("能看图", "sees").to_string() } else { String::new() }), m.id.clone()))
                .unzip(),
            _ => TONGUES.iter().map(|t| (plain(t.1), t.0.to_string())).unzip(),
        };
        let filters = what == What::TalkModel;
        if !self.open.as_ref().is_some_and(|o| o.what == what) {
            self.fields[FILTER].set("");
        }
        self.fields.iter_mut().for_each(|f| f.focus = false);
        self.fields[FILTER].focus = filters;
        let now = self.value_of(what);
        let at = values.iter().position(|v| *v == now).unwrap_or(0);
        let scroll = at.saturating_sub(SEEN / 2).min(all.len().saturating_sub(SEEN));
        self.open = Some(Open { what, all, values, scroll });
    }

    fn value_of(&self, what: What) -> String {
        let t = &self.config.talks;
        match what {
            What::TalkService => t.setup.service.clone(),
            What::TalkModel => t.setup.model.clone(),
            What::TalkTo => t.to().into(),
            _ => t.second().into(),
        }
    }

    /// What of the list fits the words in its box.
    fn found(&self) -> Vec<usize> {
        let Some(o) = &self.open else { return Vec::new() };
        let find = self.fields[FILTER].text.trim().to_lowercase();
        (0..o.all.len()).filter(|i| o.what != What::TalkModel || o.all[*i].0.to_lowercase().contains(&find)).collect()
    }

    pub(super) fn item_text(&self, n: usize) -> String {
        self.open.as_ref().and_then(|o| o.all.get(n)).map_or(String::new(), |t| format!("{} {}", t.0, t.1).trim().into())
    }

    /// Where the list lies, its box for words, and its rows.
    pub(super) fn list(&self) -> Option<Lies> {
        let o = self.open.as_ref()?;
        let i = self.lines().iter().position(|l| l.what == o.what)?;
        let row = self.row(i);
        let filters = o.what == What::TalkModel;
        let found = self.found();
        let n = found.len().clamp(1, SEEN);
        let (w, pad) = (self.u(300.0), self.u(6.0));
        let top = if filters { self.u(42.0) } else { 0 };
        let high = |n: usize| n as i32 * self.u(ITEM) + pad * 2 + top;
        let h = high(n);
        // Above or below goes by all of it, so that it stays there while words narrow it down.
        let fits = row.bottom() + high(o.all.len().clamp(1, SEEN)) <= self.u(TALL - 8.0);
        let y = if fits { row.bottom() - self.u(6.0) } else { (row.y + self.u(6.0) - h).max(self.u(8.0)) };
        let r = rect(row.right() - w, y, w, h);
        let field = filters.then(|| rect(r.x + pad + self.u(4.0), r.y + pad + self.u(2.0), r.w - 2 * pad - self.u(8.0), self.u(32.0)));
        let one = |(k, i): (usize, usize)| (i, rect(r.x + pad, r.y + pad + top + k as i32 * self.u(ITEM), r.w - 2 * pad, self.u(ITEM)));
        Some((r, field, found.into_iter().skip(o.scroll).take(SEEN).enumerate().map(one).collect()))
    }

    pub(super) fn close_list(&mut self) {
        self.open = None;
        self.fields[FILTER].focus = false;
    }

    /// Everything goes to the list while one is open.
    pub(super) fn list_input(&mut self, i: &Input, f: &Fonts) -> Option<Wish> {
        let (all, field, rows) = self.list()?;
        match i {
            Input::Move(p, _) => {
                let h = rows.iter().find(|r| r.1.contains(*p)).map(|r| Set::Item(r.0 as u16));
                (std::mem::replace(&mut self.hover, h) != h).then_some(Wish::Repaint)
            }
            Input::Wheel { steps, .. } => {
                let n = self.found().len();
                let o = self.open.as_mut()?;
                o.scroll = (o.scroll as i32 - steps.round() as i32 * 3).clamp(0, n.saturating_sub(SEEN) as i32) as usize;
                Some(Wish::Repaint)
            }
            Input::Down { at, button: Button::Left, .. } => {
                if let Some((n, _)) = rows.iter().find(|r| r.1.contains(*at)) {
                    return Some(self.take_item(*n));
                }
                if let Some(r) = field.filter(|r| r.contains(*at)) {
                    self.fields[FILTER].input(i, r, self.scale, f);
                } else if !all.contains(*at) {
                    self.close_list();
                }
                Some(Wish::Repaint)
            }
            Input::Key(Key::Esc, _) => {
                self.close_list();
                Some(Wish::Repaint)
            }
            Input::Key(Key::Enter, _) => Some(self.enter_item()),
            Input::Key(k @ (Key::Up | Key::Down), _) => {
                // The keys walk through what is found.
                let found = self.found();
                let now = if let Some(Set::Item(n)) = self.hover { found.iter().position(|i| *i == n as usize) } else { None };
                let next = match (now, k) {
                    (None, _) => 0,
                    (Some(n), Key::Up) => n.saturating_sub(1),
                    (Some(n), _) => (n + 1).min(found.len().saturating_sub(1)),
                };
                self.hover = found.get(next).map(|i| Set::Item(*i as u16));
                let o = self.open.as_mut()?;
                o.scroll = o.scroll.clamp((next + 1).saturating_sub(SEEN), next);
                Some(Wish::Repaint)
            }
            Input::Up { .. } | Input::Down { .. } => None,
            _ => {
                let r = field?;
                Some(match self.fields[FILTER].input(i, r, self.scale, f) {
                    Typed::Changed => self.talk_typed(FILTER),
                    Typed::Copy => Wish::Copy,
                    Typed::Cut => Wish::Cut,
                    Typed::Paste => Wish::Paste,
                    _ => Wish::Repaint,
                })
            }
        }
    }

    fn enter_item(&mut self) -> Wish {
        let typed = self.fields[FILTER].text.trim().to_string();
        let found = self.found();
        if let Some(Set::Item(n)) = self.hover {
            return self.take_item(n as usize);
        }
        match (found.first(), &self.open) {
            (Some(n), _) => self.take_item(*n),
            // A name that the list does not have may be right all the same.
            (None, Some(o)) if o.what == What::TalkModel && !typed.is_empty() => {
                self.config.talks.setup.model = typed;
                self.close_list();
                Wish::Changed
            }
            _ => Wish::Repaint,
        }
    }

    fn take_item(&mut self, n: usize) -> Wish {
        let Some(o) = self.open.take() else { return Wish::Repaint };
        self.close_list();
        let Some(v) = o.values.get(n).cloned() else { return Wish::Repaint };
        let t = &mut self.config.talks;
        match o.what {
            What::TalkTo => {
                if t.second() == v {
                    t.second = t.to().into();
                }
                t.to = v;
            }
            What::TalkSecond => t.second = v,
            What::TalkModel => t.setup.model = v,
            _ => {
                let Some(s) = service(&v).filter(|s| s.code != t.setup.service) else { return Wish::Repaint };
                // Nothing of the last one fits the next.
                (t.setup.service, t.setup.base) = (v, s.homes[0].2.into());
                (t.setup.way, t.setup.model) = (None, String::new());
                let base = t.setup.base.clone();
                self.fields[ADDRESS].set(&base);
                self.fields[KEY].set("");
                self.models.clear();
                self.key_there = false;
            }
        }
        Wish::Changed
    }

    pub(super) fn paint_list(&self, c: &mut Canvas, f: &Fonts, o: Point) {
        let (Some((r, field, rows)), Some(open)) = (self.list(), &self.open) else { return };
        let (t, s) = (theme(), self.scale);
        crate::ui::panel(c, r.offset(o.x, o.y), 10.0 * s, s);
        if let Some(b) = field {
            self.fields[FILTER].paint(c, b.offset(o.x, o.y), s, f, false);
        }
        let px = 13.5 * s;
        let now = self.value_of(open.what);
        for (i, b) in &rows {
            let b = b.offset(o.x, o.y);
            let on = open.values[*i] == now;
            if on || self.hover == Some(Set::Item(*i as u16)) {
                c.fill_rrect(b, 7.0 * s, if on { t.soft_accent } else { t.hover });
            }
            let y = b.y + (b.h - f.metrics(px).1 as i32) / 2;
            let (text, about) = &open.all[*i];
            let w = f.width(about, 11.5 * s);
            f.put(c, &f.fit(text, b.w as f32 - w - 30.0 * s, px), (b.x + self.u(10.0)) as f32, y, px, if on { t.accent } else { t.text });
            f.put(c, about, b.right() as f32 - w - 10.0 * s, y + self.u(1.0), 11.5 * s, t.faint);
        }
        if rows.is_empty() {
            let text = match (self.models.is_empty() && !self.config.talks.setup.is_tool(), self.fields[FILTER].text.trim().is_empty()) {
                (_, false) => tr("列表里没有，按 Enter 就用这个名字", "Not in the list; Enter takes the name as it is"),
                (true, _) => tr("正在问有哪些模型…", "Asking which models there are…"),
                _ => "",
            };
            let at = r.offset(o.x, o.y);
            f.put(c, text, (at.x + self.u(18.0)) as f32, at.bottom() - self.u(30.0), 12.0 * s, t.faint);
        }
        // How far down the list goes.
        let n = self.found().len();
        if n > SEEN {
            let at = r.offset(o.x, o.y);
            let track = (rows.len() as i32 * self.u(ITEM)) as f32;
            let top = at.bottom() as f32 - self.u(6.0) as f32 - track;
            let h = (track * SEEN as f32 / n as f32).max(20.0 * s);
            let y = top + (track - h) * open.scroll as f32 / (n - SEEN) as f32;
            c.fill_rrect(rect(at.right() - self.u(5.0), y as i32, self.u(3.0), h as i32), 1.5 * s, mix(t.panel, t.text, 70));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_go_both_ways() {
        let t = "pull request=合并请求, Aurora";
        assert_eq!(words_to_text(&words_from_text(t)), t);
        assert_eq!(words_from_text(" a＝b，，=c, d "), vec![("a".into(), "b".into()), ("d".into(), "d".into())]);
    }

    #[test]
    fn a_service_is_chosen_from_the_list() {
        let f = Fonts::new([]);
        let mut s = Settings::new(1.0, Config::default(), Page::Talk);
        s.talk_press(What::TalkOn, 0);
        s.talk_press(What::TalkService, 0);
        let (_, _, rows) = s.list().unwrap();
        let p = rows[1].1.center();
        let w = s.input(&Input::Down { at: p, button: Button::Left, clicks: 1, mods: Mods::default() }, &f);
        assert_eq!(w, Some(Wish::Changed));
        assert!(!s.config.talks.setup.service.is_empty());
        assert!(s.open.is_none() && s.config.talks.setup.may_go());
        // Its models, and one that the list does not know.
        let m = |id: &str| Model::new(id, None);
        assert!(s.set_models(vec![m("big-max"), m("small-flash")]));
        assert_eq!(s.config.talks.setup.model, "small-flash");
        s.talk_press(What::TalkModel, 0);
        s.input(&Input::Text("mine".into()), &f);
        assert_eq!(s.input(&Input::Key(Key::Enter, Mods::default()), &f), Some(Wish::Changed));
        assert_eq!(s.config.talks.setup.model, "mine");
        // The key is handed over once and never shown.
        s.talk_press(What::TalkKey, 0);
        s.input(&Input::Text(" sk-a b\n".into()), &f);
        assert_eq!(s.take_key().as_deref(), Some("sk-ab"));
        assert_eq!(s.take_key(), None);
    }
}
