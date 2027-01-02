//! One picture to translate: what of it needs asking, what Jie knows by itself, what never
//! leaves the computer, and whether an answer may be believed.

use super::json::{Json, n, obj, s};
use super::model::{Piece, Setup, Think, Way, host, service};
use super::place::{Block, Side};
use super::{hans, tongue};
use crate::secrets;

/// What the user wants, as the settings have it.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Talks {
    /// Nothing is ever sent before this is on.
    pub on: bool,
    pub setup: Setup,
    /// The language to translate into; empty for that of the interface.
    pub to: String,
    /// The one for texts that are in that language already.
    pub second: String,
    /// Words and what they become; the same word twice stays as it is.
    pub words: Vec<(String, String)>,
    /// Programs whose pictures are never sent.
    pub never: Vec<String>,
}

/// Programs that hold what nobody else should see.
pub const NEVER: [&str; 9] = ["1Password", "Bitwarden", "KeePassXC", "KeePass", "LastPass", "Dashlane", "Enpass", "Passwords", "Keychain Access"];

impl Talks {
    pub fn to(&self) -> &str {
        match self.to.as_str() {
            "" => match crate::ui::lang() {
                crate::ui::Lang::Zh => "zh-Hans",
                l => l.code(),
            },
            t => t,
        }
    }

    pub fn second(&self) -> &str {
        match (self.second.as_str(), self.to()) {
            ("", "en") => "zh-Hans",
            ("", _) => "en",
            (t, _) => t,
        }
    }

    /// Whether everything is there to ask somebody.
    pub fn ready(&self) -> bool {
        self.on && self.setup.may_go() && (self.setup.is_tool() || !self.setup.model.is_empty())
    }

    pub fn is_kept_from(&self, app: &str) -> bool {
        let app = app.to_lowercase();
        !app.is_empty()
            && NEVER.iter().map(|n| n.to_lowercase()).chain(self.never.iter().map(|n| n.to_lowercase())).any(|n| !n.is_empty() && app.contains(&n))
    }

    pub fn to_line(&self) -> String {
        let pairs = Json::List(self.words.iter().map(|w| Json::List(vec![s(&w.0), s(&w.1)])).collect());
        let mut o = obj([
            ("on", Json::Bool(self.on)),
            ("to", s(&self.to)),
            ("second", s(&self.second)),
            ("words", pairs),
            ("never", Json::List(self.never.iter().map(s).collect())),
        ]);
        o.merge(self.setup.to_json());
        o.write()
    }

    pub fn from_line(t: &str) -> Option<Talks> {
        let j = Json::parse(t)?;
        let text = |k: &str| j.text(k).unwrap_or("").to_string();
        let pair = |w: &Json| Some((w.list().first()?.str()?.to_string(), w.list().get(1)?.str()?.to_string()));
        Some(Talks {
            on: j.get("on") == Some(&Json::Bool(true)),
            setup: Setup::from_json(&j),
            to: text("to"),
            second: text("second"),
            words: j.get("words").map_or(Vec::new(), |w| w.list().iter().filter_map(pair).collect()),
            never: j.get("never").map_or(Vec::new(), |w| w.list().iter().filter_map(|w| w.str()).map(String::from).collect()),
        })
    }
}

impl Setup {
    pub fn to_json(&self) -> Json {
        let mut o = obj([
            ("service", s(&self.service)),
            ("base", s(&self.base)),
            ("model", s(&self.model)),
            ("think", s(self.think.code())),
            ("sees", Json::Bool(self.sees)),
            ("extra", s(&self.extra)),
        ]);
        if let Some(w) = self.way {
            o.set("way", s(w.code()));
        }
        if let Some(w) = self.warmth {
            o.set("warmth", n(w));
        }
        if let Some(m) = self.most {
            o.set("most", n(m));
        }
        o
    }

    pub fn from_json(j: &Json) -> Setup {
        let text = |k: &str| j.text(k).unwrap_or("").to_string();
        let int = |k: &str| j.get(k).and_then(Json::int);
        Setup {
            service: text("service"),
            base: text("base"),
            way: j.text("way").and_then(Way::from),
            model: text("model"),
            think: Think::from(&text("think")),
            sees: j.get("sees") == Some(&Json::Bool(true)),
            warmth: int("warmth").map(|w| w.clamp(0, 200) as u16),
            most: int("most").map(|m| m.clamp(1, 1 << 20) as u32),
            extra: text("extra"),
        }
    }

    /// Who reads what is sent, in words for the user.
    pub fn who(&self) -> String {
        match service(&self.service) {
            Some(s) if !s.name.is_empty() => s.name.into(),
            _ => host(&self.base).into(),
        }
    }
}

/// What becomes of one text.
#[derive(Clone, Debug, PartialEq)]
enum Fate {
    /// It stays as it is.
    Same,
    /// Known without asking.
    Known(String),
    /// To be asked, as this piece; with what its marks stand for.
    Ask(usize, Vec<String>),
}

pub struct Job {
    pub to: &'static str,
    /// What has to be asked. Nothing private is in there.
    pub pieces: Vec<Piece>,
    fates: Vec<Fate>,
}

fn code(t: &str) -> &'static str {
    tongue::TONGUES.iter().find(|x| x.0 == t).map_or("en", |x| x.0)
}

fn is_chinese(t: &str) -> bool {
    t.starts_with("zh")
}

impl Job {
    pub fn new(blocks: &[Block], talks: &Talks) -> Job {
        let keep: Vec<&str> = talks.words.iter().filter(|w| w.0 == w.1).map(|w| w.0.as_str()).collect();
        let speaks = |b: &Block| !b.code && tongue::has_words(&b.text, &keep);
        // The language of the whole tells what single words leave open.
        let mut votes: Vec<(&str, usize)> = Vec::new();
        for b in blocks.iter().filter(|b| speaks(b)) {
            if let Some(l) = tongue::of(&b.text) {
                let n = b.text.chars().filter(|c| c.is_alphabetic()).map(|c| if c as u32 >= 0x2E80 { 3 } else { 1 }).sum::<usize>();
                match votes.iter_mut().find(|v| v.0 == l) {
                    Some(v) => v.1 += n,
                    None => votes.push((l, n)),
                }
            }
        }
        let all: usize = votes.iter().map(|v| v.1).sum();
        let main = votes.iter().max_by_key(|v| v.1).map(|v| v.0);
        let first = code(talks.to());
        // It is in that language already, all but some names: then the other one.
        let there = votes.iter().filter(|v| v.0 == first).map(|v| v.1).sum::<usize>() * 10 >= all * 7 && all > 0;
        let to = if there { code(talks.second()) } else { first };

        let mut pieces: Vec<Piece> = Vec::new();
        let mut asked: Vec<(&str, usize, Vec<String>)> = Vec::new();
        let mut fates = Vec::with_capacity(blocks.len());
        for b in blocks {
            let own = tongue::of(&b.text).or(main);
            fates.push(if !speaks(b) || own == Some(to) {
                Fate::Same
            } else if own.is_some_and(is_chinese) && is_chinese(to) {
                Fate::Known(hans::turn(&b.text, to == "zh-Hant", true))
            } else if let Some(w) = talks.words.iter().find(|w| w.0.trim() == b.text.trim()) {
                Fate::Known(w.1.clone())
            } else if let Some(a) = asked.iter().find(|a| a.0 == b.text) {
                Fate::Ask(a.1, a.2.clone())
            } else {
                let mut hidden = secrets::find(&b.text);
                let more = tongue::fixed(&b.text, &keep).into_iter().filter(|f| !hidden.iter().any(|h| h.start < f.end && f.start < h.end));
                let more: Vec<_> = more.collect();
                hidden.extend(more);
                crate::order(&mut hidden, |r| r.start as i64);
                let (text, kept) = tongue::shield(&b.text, &hidden);
                let bare: String = text.split('⟦').map(|p| p.split_once('⟧').map_or(p, |p| p.1)).collect();
                if !tongue::has_words(&bare, &[]) {
                    fates.push(Fate::Same);
                    continue;
                }
                let id = pieces.len() + 1;
                let room = letters(b, to);
                pieces.push(Piece { id, text, kind: kind(b, blocks), room });
                asked.push((&b.text, id, kept.clone()));
                Fate::Ask(id, kept)
            });
        }
        Job { to, pieces, fates }
    }

    /// What is known before anybody was asked, for each text of the picture.
    pub fn known(&self) -> Vec<Option<String>> {
        let text = |f: &Fate| if let Fate::Known(t) = f { Some(t.clone()) } else { None };
        self.fates.iter().map(text).collect()
    }

    /// Which texts of the picture this answer is for, and how they read now.
    pub fn answer(&self, id: usize, said: &str) -> Vec<(usize, String)> {
        let fits = |(i, f): (usize, &Fate)| match f {
            Fate::Ask(a, kept) if *a == id => tongue::unshield(said, kept).map(|t| (i, t)),
            _ => None,
        };
        self.fates.iter().enumerate().filter_map(fits).collect()
    }
}

/// What a text is in the picture, for those who translate it without seeing it.
fn kind(b: &Block, all: &[Block]) -> &'static str {
    let big = all.iter().filter(|o| o.px * 1.3 < b.px).count() * 2 > all.len();
    match b {
        b if b.rows.len() > 1 => "text",
        _ if big => "title",
        b if b.side == Side::Center && b.text.chars().count() < 30 => "button",
        _ => "line",
    }
}

/// About how many letters fit where the text stands.
fn letters(b: &Block, to: &str) -> usize {
    let wide = if matches!(to, "zh-Hans" | "zh-Hant" | "ja" | "ko") { 1.0 } else { 0.52 };
    let rows = (b.room.h as f32 / (b.px * 1.4).max(1.0)).floor().clamp(1.0, b.rows.len() as f32 + 1.0);
    (b.room.w as f32 / (b.px * wide).max(1.0) * rows) as usize
}

/// Whether an answer can be a translation of that at all.
pub fn is_sound(asked: &str, said: &str, to: &str) -> bool {
    let (a, b) = (asked.trim(), said.trim());
    let marks = |t: &str| t.matches('⟦').count();
    let (n, m) = (a.chars().count(), b.chars().count());
    // A sign of ours says what several letters of theirs do, and the other way round.
    let most = if matches!(to, "zh-Hans" | "zh-Hant" | "ja" | "ko") { n * 2 + 24 } else { n * 8 + 40 };
    let all_there = (1..=marks(a)).all(|i| b.contains(&format!("⟦{i}⟧")));
    !b.is_empty() && m <= most && marks(a) <= marks(b) && all_there && !b.contains("\"id\":")
}

/// The same with what is easily mended: one script of Chinese taken for the other, and
/// what models put around an answer.
pub fn mended(said: &str, to: &str) -> String {
    let t = said.trim();
    match to {
        "zh-Hans" if hans::leaning(t).1 > 0 && tongue::of(t) != Some("ja") => hans::turn(t, false, false),
        "zh-Hant" if hans::leaning(t).0 > 0 && tongue::of(t) != Some("ja") => hans::turn(t, true, false),
        _ => t.into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::rect;

    fn block(t: &str) -> Block {
        let r = rect(10, 10, t.len() as i32 * 8, 14);
        let room = rect(10, 10, 300, 20);
        Block { text: t.into(), code: false, rows: vec![r], ink: 0, px: 15.0, heavy: 1.0, base: 24, pitch: 0.0, side: Side::Left, room, rough: false }
    }

    fn talks(to: &str) -> Talks {
        Talks { to: to.into(), words: vec![("Aurora".into(), "Aurora".into()), ("Build".into(), "构建".into())], ..Talks::default() }
    }

    #[test]
    fn only_what_has_to_be_asked_is_asked() {
        let all: Vec<Block> =
            ["Open the folder", "打开", "Aurora", "Build", "Open the folder", "Mail anna@example.org about main.rs", "anna. b@example.org"]
                .map(block)
                .into();
        let j = Job::new(&all, &talks("zh-Hans"));
        assert_eq!(j.to, "zh-Hans");
        let texts: Vec<&str> = j.pieces.iter().map(|p| p.text.as_str()).collect();
        assert_eq!(texts, ["Open the folder", "Mail ⟦1⟧ about ⟦2⟧"]);
        assert_eq!(j.known()[3].as_deref(), Some("构建"));
        assert_eq!(j.known().iter().flatten().count(), 1);
        assert_eq!(j.answer(1, "打开文件夹"), vec![(0, "打开文件夹".into()), (4, "打开文件夹".into())]);
        assert_eq!(j.answer(2, "关于 ⟦2⟧，写信给 ⟦1⟧"), vec![(5, "关于 main.rs，写信给 anna@example.org".into())]);
        assert!(j.answer(2, "写信").is_empty() && j.answer(9, "x").is_empty());
    }

    #[test]
    fn a_picture_in_that_language_goes_into_the_other() {
        let all: Vec<Block> = ["打开文件夹里的图片", "设置", "Aurora"].map(block).into();
        let j = Job::new(&all, &talks("zh-Hans"));
        assert_eq!((j.to, j.pieces.len()), ("en", 2));
        // Between the two kinds of Chinese nobody is asked.
        let all: Vec<Block> = ["開啟資料夾裡的圖片", "設定"].map(block).into();
        let j = Job::new(&all, &talks("zh-Hans"));
        assert_eq!((j.to, j.pieces.len()), ("zh-Hans", 0));
        assert_eq!(j.known()[1].as_deref(), Some("设置"));
    }

    #[test]
    fn answers_are_looked_at() {
        assert!(is_sound("Save", "保存", "zh-Hans") && is_sound("保存", "Save changes to the file", "en"));
        assert!(!is_sound("Save", "", "zh-Hans") && !is_sound("Put ⟦1⟧ here", "放在这里", "zh-Hans"));
        assert!(!is_sound("Save", &"好的，我来为你翻译这段文字。".repeat(5), "zh-Hans"));
        assert_eq!(mended(" 開啟文件夹 ", "zh-Hans"), "开启文件夹");
        assert_eq!(mended("設定を変更", "ja"), "設定を変更");
    }

    #[test]
    fn settings_round_trip() {
        let mut t = talks("ja");
        t.on = true;
        t.setup =
            Setup { service: "kimi".into(), base: "https://x.y/v1".into(), model: "m".into(), warmth: Some(30), most: Some(900), ..Setup::default() };
        t.never = vec!["网银".into()];
        assert_eq!(Talks::from_line(&t.to_line()), Some(t.clone()));
        assert!(t.ready() && t.is_kept_from("My 网银") && t.is_kept_from("bitwarden.exe") && !t.is_kept_from(""));
        t.setup.base = "http://x.y".into();
        assert!(!t.ready());
    }
}
