//! Translations: reading the picture, going to ask, and bringing the answers to whoever
//! shows them. Asking is done by a process of its own, which alone sees the key.

use super::{App, Found, apart, tools};
use crate::platform::{self, Backend, Result, WinId, vault};
use jie_core::codec::{base64, encode_jpeg};
use jie_core::editor::Told;
use jie_core::geom::Rect;
use jie_core::image::Image;
use jie_core::secrets;
use jie_core::talk::errand::{self, Errand, Failure, News};
use jie_core::talk::job::{Job, Talks};
use jie_core::talk::json::{Json, n, obj, s};
use jie_core::talk::model::{self, Model, No, Piece, Request, SERVICES, Setup, Way};
use jie_core::talk::{lay, place};
use jie_core::ui::{Icon, tr};
use jie_core::words::Page;
use std::io::{BufRead, BufReader, Write};
use std::process::ChildStdin;
use std::sync::{Arc, Mutex};

/// For whom a translation is.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum For {
    /// The screenshot with this number.
    Shot(u64),
    /// The pinned picture with this number.
    Pin(WinId),
}

pub enum TalkNews {
    /// The texts are found, and what of them needed no asking.
    Told(Box<Told>),
    Texts(Vec<(usize, String)>),
    /// It is over; with what there is to say about it.
    End(Option<String>),
    /// Which way to say how much to think worked with this model.
    Effort(String, usize),
}

/// As long as this is held, somebody is being asked.
#[derive(Clone, Default)]
pub struct Hold(Arc<Mutex<(bool, Option<ChildStdin>)>>);

impl Hold {
    /// Nobody waits for the answer any more.
    pub fn drop(&self) {
        *self.0.lock().unwrap() = (true, None);
    }

    fn is_over(&self) -> bool {
        self.0.lock().unwrap().0
    }
}

/// What a translation is made with.
struct Means {
    talks: Talks,
    /// A key that has no place in the system.
    key: Option<String>,
    effort: usize,
    hold: Hold,
}

/// Everything from the picture to the last answer.
fn work(img: Image, at: Rect, app: &str, m: &Means, tell: &dyn Fn(TalkNews)) -> Option<String> {
    let (talks, hold) = (&m.talks, &m.hold);
    let said = apart::read(&img);
    if hold.is_over() {
        return None;
    }
    if said.rows.is_empty() {
        return Some(said.note.unwrap_or(tr("没认出文字", "No text found").into()));
    }
    #[cfg(debug_assertions)]
    if std::env::var_os("JIE_BLOCKS").is_some() {
        said.rows.iter().for_each(|r| eprintln!("row {:?} {}", r.r, r.text));
    }
    let places: Vec<Rect> =
        said.rows.iter().flat_map(|r| secrets::find(&r.text).into_iter().map(|f| r.span(f.start, f.end).grow(r.r.h / 6))).collect();
    let t = std::time::Instant::now();
    // Fonts of its own: those of the windows stay with them.
    let (blocks, bare) = place::study(&img, &Page::new(said.rows), &platform::fonts());
    super::trace("study", t);
    #[cfg(debug_assertions)]
    if std::env::var_os("JIE_BLOCKS").is_some() {
        for b in &blocks {
            eprintln!("{:?} {:06x} {}px {:.2} {:?} | {}", b.area(), b.ink & 0xFFFFFF, b.px, b.heavy, b.side, b.text);
        }
    }
    let job = Job::new(&blocks, talks);
    let texts = job.known();
    if job.pieces.is_empty() && texts.iter().all(|t| t.is_none()) {
        return Some(tr("这里没有要翻译的文字", "Nothing here to translate").into());
    }
    let ask = !job.pieces.is_empty();
    let why = if !ask {
        None
    } else if talks.is_kept_from(app) {
        Some(tr("这个软件的画面不会发出去翻译，在设置里可以改", "Pictures of this program are never sent; the settings list them").to_string())
    } else if !talks.ready() {
        Some(tr("要翻译，先在设置里选一个模型", "Choose a model in the settings to translate").to_string())
    } else {
        None
    };
    if why.is_some() && texts.iter().all(|t| t.is_none()) {
        return why;
    }
    let see = talks.setup.looks() && ask && why.is_none();
    let picture = see.then(|| covered(&img, &places));
    tell(TalkNews::Told(Box::new(Told { at, img, bare, blocks, texts, to: job.to, busy: ask && why.is_none() })));
    if !ask || why.is_some() {
        return why;
    }
    asked(&job, m, picture, tell)
}

/// What is private is not in the picture that leaves, and it is no larger than it must be.
fn covered(img: &Image, places: &[Rect]) -> Image {
    let mut out = img.clone();
    for r in places {
        let r = r.intersect(&out.rect());
        for y in r.y..r.bottom() {
            out.row_mut(y)[r.x as usize..r.right() as usize].fill(0xFF80_8080);
        }
    }
    let k = (1568.0 / out.w.max(out.h) as f32).min(1.0);
    if k < 1.0 { out.resized((out.w as f32 * k) as i32, (out.h as f32 * k) as i32) } else { out }
}

fn asked(job: &Job, m: &Means, picture: Option<Image>, tell: &dyn Fn(TalkNews)) -> Option<String> {
    let (talks, hold) = (&m.talks, &m.hold);
    let piece = |p: &Piece| obj([("id", n(p.id)), ("text", s(&p.text)), ("kind", s(p.kind)), ("room", n(p.room))]);
    let mut o = obj([
        ("to", s(job.to)),
        ("pieces", Json::List(job.pieces.iter().map(piece).collect())),
        ("words", Json::List(talks.words.iter().map(|w| Json::List(vec![s(&w.0), s(&w.1)])).collect())),
        ("effort", n(m.effort)),
        ("sees", Json::Bool(picture.is_some())),
    ]);
    o.merge(talks.setup.to_json());
    if let Some(k) = &m.key {
        o.set("key", s(k));
    }
    o.set("sees", Json::Bool(picture.is_some()));
    let go = || -> Result<Option<String>> {
        let mut c = apart::start(&["ask"])?;
        let mut to = c.stdin.take().ok_or("no pipe")?;
        to.write_all(o.write().as_bytes())?;
        to.write_all(b"\n")?;
        if let Some(p) = &picture {
            apart::send(p, &mut to)?;
        }
        to.flush()?;
        {
            let mut h = hold.0.lock().unwrap();
            // Left open: it ends when nobody holds the other side any more.
            if !h.0 {
                h.1 = Some(to);
            }
        }
        let (mut end, mut came) = (None, 0);
        for l in BufReader::new(c.stdout.take().ok_or("no pipe")?).lines() {
            let l = l?;
            let (what, rest) = l.split_once(' ').unwrap_or((&l, ""));
            match what {
                "piece" => {
                    let Some((id, t)) = rest.split_once(' ') else { continue };
                    let (Ok(id), Some(Json::Str(t))) = (id.parse(), Json::parse(t)) else { continue };
                    came += 1;
                    tell(TalkNews::Texts(job.answer(id, &t)));
                }
                "wait" => tell(TalkNews::Texts(Vec::new())),
                "effort" => tell(TalkNews::Effort(talks.setup.mark().into(), rest.parse().unwrap_or(0))),
                "no" => {
                    let (code, said) = rest.split_once(' ').unwrap_or((rest, ""));
                    end = Some(reason(&(No::from(code), said.into()), &talks.setup));
                }
                _ => {}
            }
        }
        let _ = c.wait();
        if end.is_none() && came < job.pieces.len() && !hold.is_over() {
            end = Some(tr("有几句没译出来，按“重新翻译”再试一次", "Some texts are missing; translate again to try them once more").into());
        }
        Ok(end)
    };
    let r = go();
    hold.drop();
    r.unwrap_or_else(|e| Some(e.to_string()))
}

/// What went wrong, and what to do about it.
pub fn reason(f: &Failure, c: &Setup) -> String {
    let who = c.who();
    let zh = tr("zh", "") == "zh";
    match (f.0, zh) {
        (No::NoTool, _) if c.is_apple() => f.1.clone(),
        (No::NoTool, true) => format!("这台电脑上没找到 {who}，先装好它，再在终端里运行一次 {} 登录", c.command()),
        (No::NoTool, false) => format!("{who} is not on this computer; install it and run {} once to sign in", c.command()),
        (No::Key, true) if c.is_tool() => format!("{who} 还没登录，在终端里运行一次 {} 就能登录", c.command()),
        (No::Key, false) if c.is_tool() => format!("{who} is not signed in; run {} once in a terminal", c.command()),
        (No::Key, true) if f.1.is_empty() => format!("还没填 {who} 的密钥，在翻译设置里填"),
        (No::Key, false) if f.1.is_empty() => format!("Enter a key for {who} in the settings"),
        (No::Key, true) => format!("{who} 不认这个密钥，看看有没有填错"),
        (No::Key, false) => format!("{who} does not take this key"),
        (No::Money, true) => format!("{who} 的余额或额度用完了"),
        (No::Money, false) => format!("The balance at {who} is used up"),
        (No::Busy, true) => format!("{who} 现在很忙，过一会儿再试"),
        (No::Busy, false) => format!("{who} is busy; try again in a moment"),
        (No::NoModel, true) => format!("{who} 没有叫“{}”的模型，在翻译设置里换一个", c.model),
        (No::NoModel, false) => format!("{who} has no model called {}", c.model),
        (No::TooMuch, true) => "文字太多了，这个模型装不下，框小一点再试".into(),
        (No::TooMuch, false) => "Too much text for this model; choose a smaller area".into(),
        (No::Down, true) => format!("连不上 {who}，看看网络"),
        (No::Down, false) => format!("{who} cannot be reached"),
        (_, true) if f.1.is_empty() => format!("{who} 的回答看不懂，再试一次或换个模型"),
        (_, false) if f.1.is_empty() => format!("The answer of {who} made no sense; try again or another model"),
        (_, true) => format!("{who} 说：{}", f.1),
        (_, false) => format!("{who} says: {}", f.1),
    }
}

// ---- in the process that asks ------------------------------------------------------------

fn first_line(from: &mut impl BufRead) -> Result<Json> {
    let mut l = String::new();
    from.read_line(&mut l)?;
    // PowerShell puts a mark in front of what it pipes.
    Json::parse(l.trim_start_matches('\u{feff}').trim()).ok_or_else(|| "nothing was asked".into())
}

/// The key goes only to the host it was kept for.
fn key_for(c: &Setup, j: &Json) -> Result<String> {
    if let Some(k) = j.text("key") {
        return Ok(k.into());
    }
    if c.is_local() {
        return Ok(vault::get(c.host()).ok().flatten().unwrap_or_default());
    }
    Ok(vault::get(c.host())?.unwrap_or_default())
}

fn say_no(to: &mut impl Write, f: &Failure) -> std::io::Result<()> {
    writeln!(to, "no {} {}", f.0.code(), f.1)
}

pub fn ask(to: &mut (impl Write + Send)) -> Result<()> {
    let mut from = BufReader::new(std::io::stdin());
    let j = first_line(&mut from)?;
    let c = Setup::from_json(&j);
    let picture = if c.sees { Some(apart::take(&mut from)?) } else { None };
    // When the other side is gone, so is the reason to ask.
    std::thread::spawn(move || {
        let _ = std::io::copy(&mut from, &mut std::io::sink());
        tools::stop();
        std::process::exit(0);
    });
    if !c.may_go() {
        say_no(to, &(No::Down, String::new()))?;
        return Ok(());
    }
    #[cfg(target_os = "macos")]
    if c.is_apple() {
        return of_the_system(&j, to);
    }
    if c.is_tool() && tools::find(c.command()).is_none() {
        say_no(to, &(No::NoTool, String::new()))?;
        return Ok(());
    }
    let key = if c.is_tool() { String::new() } else { key_for(&c, &j)? };
    if key.is_empty() && !c.is_local() && !c.is_tool() {
        say_no(to, &(No::Key, String::new()))?;
        return Ok(());
    }
    let kind = |t: &str| ["title", "button", "line", "text"].into_iter().find(|k| *k == t).unwrap_or("line");
    let one = |p: &Json| {
        let int = |k: &str| p.get(k).and_then(Json::int).unwrap_or(0).max(0) as usize;
        Some(Piece { id: int("id"), text: p.text("text")?.into(), kind: kind(p.text("kind").unwrap_or("")), room: int("room") })
    };
    let pieces: Vec<Piece> = j.get("pieces").map_or(Vec::new(), |p| p.list().iter().filter_map(one).collect());
    let pair = |w: &Json| Some((w.list().first()?.str()?.to_string(), w.list().get(1)?.str()?.to_string()));
    let words: Vec<(String, String)> = j.get("words").map_or(Vec::new(), |w| w.list().iter().filter_map(pair).collect());
    // Small enough to be quick, good enough to be read.
    let picture = picture.map(|p| encode_jpeg(&p, 82)).transpose()?;
    let coded = picture.as_ref().map(|p| base64(p));
    let e = Errand {
        setup: &c,
        key: &key,
        to: j.text("to").unwrap_or("en"),
        pieces: &pieces,
        words: &words,
        picture: coded.as_ref().map(|p| (p.as_str(), "image/jpeg")),
        effort: j.get("effort").and_then(Json::int).unwrap_or(0).max(0) as usize,
    };
    let net = |q: &Request, take: &mut dyn FnMut(u16, &[u8])| {
        if c.is_tool() { tools::ask(q, picture.as_deref(), take) } else { platform::fetch(q, take) }.map_err(|e| e.to_string())
    };
    let out = Mutex::new(to);
    let tell = |x: News| {
        let mut to = out.lock().unwrap();
        let _ = match x {
            News::Piece(id, t) => writeln!(to, "piece {id} {}", s(t).write()),
            News::Wait(n) => writeln!(to, "wait {n}"),
            News::Effort(n) => writeln!(to, "effort {n}"),
        };
        let _ = to.flush();
    };
    let r = e.run(&net, &mut |x| tell(x), &|n| std::thread::sleep(std::time::Duration::from_secs(n)));
    if let Err(f) = r {
        say_no(*out.lock().unwrap(), &f)?;
    }
    Ok(())
}

/// The translator of macOS. It knows nothing of marks: where it loses one, the words between
/// them are translated on their own.
#[cfg(target_os = "macos")]
fn of_the_system(j: &Json, to: &mut (impl Write + Send)) -> Result<()> {
    use jie_core::talk::{job, tongue};
    let into = j.text("to").unwrap_or("en");
    let texts: Vec<(i64, &str)> =
        j.get("pieces").map_or(Vec::new(), |p| p.list().iter().filter_map(|p| Some((p.get("id")?.int()?, p.text("text")?))).collect());
    let all = texts.iter().map(|t| t.1).collect::<Vec<_>>().join(" ");
    let from = tongue::of(&all).filter(|f| *f != into).unwrap_or(if into == "en" { "zh-Hans" } else { "en" });
    let mut left = Vec::new();
    let whole: Vec<&str> = texts.iter().map(|t| t.1).collect();
    let mut code = platform::own_words(from, into, &whole, &mut |n, t| {
        let Some((id, asked)) = texts.get(n) else { return };
        if job::is_sound(asked, t, into) {
            let _ = writeln!(to, "piece {id} {}", s(t).write());
            let _ = to.flush();
        } else {
            left.push((*id, *asked));
        }
    });
    for (id, asked) in left {
        let cut: Vec<&str> = tongue::between(asked);
        let words: Vec<&str> = cut.iter().copied().filter(|c| !c.starts_with('⟦') && !c.trim().is_empty()).collect();
        let mut said = vec![String::new(); words.len()];
        code = code.max(platform::own_words(from, into, &words, &mut |n, t| said[n] = t.to_string()));
        let mut said = said.into_iter();
        let out: String =
            cut.iter().map(|c| if c.starts_with('⟦') || c.trim().is_empty() { c.to_string() } else { said.next().unwrap_or_default() }).collect();
        writeln!(to, "piece {id} {}", s(out).write())?;
    }
    let name = |c: &str| tongue::name(c);
    let note = match code {
        0 => return Ok(()),
        1 => tr(
            "还没下载“{a}”到“{b}”的翻译：系统设置 > 通用 > 语言与地区 > 翻译语言",
            "{a} to {b} is not on this Mac yet: System Settings > General > Language & Region > Translation Languages",
        ),
        2 => tr("macOS 不会把“{a}”译成“{b}”，换个服务试试", "macOS does not translate {a} into {b}; try another service"),
        3 => tr("macOS 26 起才有自带的翻译，换个服务试试", "This needs macOS 26; try another service"),
        _ => tr("macOS 的翻译出错了，再试一次", "The translator of macOS failed; try again"),
    };
    say_no(to, &(No::NoTool, note.replace("{a}", name(from)).replace("{b}", name(into))))?;
    Ok(())
}

/// The models of a service, one in a line: what it is called, and whether it sees.
pub fn list(to: &mut impl Write) -> Result<()> {
    let j = first_line(&mut BufReader::new(std::io::stdin()))?;
    let c = Setup::from_json(&j);
    if !c.may_go() || c.is_tool() {
        say_no(to, &(No::Down, String::new()))?;
        return Ok(());
    }
    let key = key_for(&c, &j)?;
    if key.is_empty() && !c.is_local() {
        say_no(to, &(No::Key, String::new()))?;
        return Ok(());
    }
    let mut d = Vec::new();
    let got = platform::fetch(&model::list(&c, &key), &mut |_, b| {
        if d.len() < 8 << 20 {
            d.extend_from_slice(b);
        }
    });
    let text = String::from_utf8_lossy(&d);
    match got {
        Err(e) => say_no(to, &(No::Down, e.to_string()))?,
        Ok(g) if g.status / 100 != 2 => say_no(to, &(model::why(g.status, &text), errand::said(&text)))?,
        Ok(_) => {
            for m in model::models(&text) {
                writeln!(to, "model {} {}", m.sees.map_or('?', |s| if s { 'y' } else { 'n' }), m.id)?;
            }
        }
    }
    Ok(())
}

/// What the vault is asked for: whether it has a key, to keep one, to forget one.
pub fn keys(what: &str, host: &str, to: &mut impl Write) -> Result<()> {
    match what {
        "has" => to.write_all(if vault::get(host)?.is_some() { b"yes" } else { b"no" })?,
        "put" => {
            let mut k = String::new();
            BufReader::new(std::io::stdin()).read_line(&mut k)?;
            vault::put(host, k.trim())?;
        }
        "drop" => vault::drop(host)?,
        _ => return Err("nothing to do".into()),
    }
    Ok(())
}

// ---- in the program ----------------------------------------------------------------------

/// Which models there are, asked by the other process.
pub fn models(c: &Setup, key: Option<&str>) -> std::result::Result<Vec<Model>, String> {
    let mut o = c.to_json();
    if let Some(k) = key {
        o.set("key", s(k));
    }
    let d = apart::tell(&["models"], format!("{}\n", o.write()).as_bytes()).map_err(|e| e.to_string())?;
    let mut all = Vec::new();
    for l in String::from_utf8_lossy(&d).lines() {
        match l.split_once(' ') {
            Some(("model", m)) => {
                if let Some((sees, id)) = m.split_once(' ') {
                    all.push(Model::new(id, if sees == "?" { None } else { Some(sees == "y") }));
                }
            }
            Some(("no", r)) => {
                let (code, said) = r.split_once(' ').unwrap_or((r, ""));
                return Err(reason(&(No::from(code), said.into()), c));
            }
            _ => {}
        }
    }
    Ok(all)
}

pub fn has_key(host: &str) -> bool {
    apart::tell(&["key", "has", host], b"").is_ok_and(|d| d == b"yes")
}

/// Keep a key, or forget it when it is empty.
pub fn keep_key(host: &str, key: &str) -> Result<()> {
    if key.is_empty() { apart::tell(&["key", "drop", host], b"") } else { apart::tell(&["key", "put", host], format!("{key}\n").as_bytes()) }
        .map(|_| ())
}

/// A few words there and back, and how long it took.
fn try_out(talks: &Talks, key: Option<&str>) -> std::result::Result<String, String> {
    let to = talks.to();
    let text = if to == "en" { "早上好，今天想做点什么？" } else { "Good morning! What would you like to do today?" };
    let mut o = obj([("to", s(to)), ("pieces", Json::List(vec![obj([("id", n(1)), ("text", s(text)), ("kind", s("line")), ("room", n(60))])]))]);
    o.merge(talks.setup.to_json());
    o.set("sees", Json::Bool(false));
    if let Some(k) = key {
        o.set("key", s(k));
    }
    let t = std::time::Instant::now();
    let d = apart::wait_for(&["ask"], format!("{}\n", o.write()).as_bytes()).map_err(|e| e.to_string())?;
    let (mut came, mut no) = (None, None);
    for l in String::from_utf8_lossy(&d).lines() {
        if let Some(Json::Str(t)) = l.strip_prefix("piece 1 ").and_then(Json::parse) {
            came = Some(t);
        } else if let Some(r) = l.strip_prefix("no ") {
            let (code, said) = r.split_once(' ').unwrap_or((r, ""));
            no = Some(reason(&(No::from(code), said.into()), &talks.setup));
        }
    }
    let secs = t.elapsed().as_secs_f32();
    came.map(|c| format!("{}{c}  {secs:.1} s", tr("通了：", "It works: ")))
        .ok_or(no.unwrap_or_else(|| reason(&(No::Other, String::new()), &talks.setup)))
}

/// News for the page about translations; each says for which host it is.
pub enum PageNews {
    Key(String, bool),
    /// It was kept, or there is no place for it, and then here it is.
    Kept(String, std::result::Result<(), (String, String)>),
    Models(String, std::result::Result<Vec<Model>, String>),
    Tried(std::result::Result<String, String>),
}

impl App {
    fn for_page(&mut self, b: &mut dyn Backend, f: impl FnOnce() -> PageNews + Send + 'static) {
        let (tx, wake) = (self.found.0.clone(), b.waker());
        self.spawn(move || {
            let _ = tx.send(Found::TalkPage(f()));
            wake();
        });
    }

    /// Look whether there is a key for the chosen service, and then which models.
    pub(super) fn talk_page(&mut self, b: &mut dyn Backend) {
        let Some(s) = &mut self.settings else { return };
        let there = |t: &str| if t == "apple" { platform::has_own_words() } else { tools::find(Setup::named(t).command()).is_some() };
        s.view.tools = SERVICES.iter().filter(|s| s.way == Way::Tool).map(|t| t.code).filter(|t| there(t)).collect();
        let setup = s.view.config.talks.setup.clone();
        let host = setup.host().to_string();
        s.view.key_there = self.keys.contains_key(&host);
        if host.is_empty() || !s.view.config.talks.on {
            return;
        }
        if setup.is_local() || s.view.key_there {
            return self.ask_models(b);
        }
        self.for_page(b, move || PageNews::Key(host.clone(), has_key(&host)));
    }

    pub(super) fn ask_models(&mut self, b: &mut dyn Backend) {
        let setup = self.config.talks.setup.clone();
        if !setup.may_go() || setup.is_tool() {
            return;
        }
        let key = self.keys.get(setup.host()).cloned();
        self.for_page(b, move || PageNews::Models(setup.host().into(), models(&setup, key.as_deref())));
    }

    pub(super) fn keep_typed_key(&mut self, b: &mut dyn Backend, key: Option<String>) {
        let host = self.config.talks.setup.host().to_string();
        let Some(key) = key.filter(|_| !host.is_empty()) else { return };
        self.for_page(b, move || {
            let r = keep_key(&host, &key).map_err(|e| (e.to_string(), key));
            PageNews::Kept(host, r)
        });
    }

    pub(super) fn drop_key(&mut self, b: &mut dyn Backend) {
        let host = self.config.talks.setup.host().to_string();
        self.keys.remove(&host);
        if let Some(s) = &mut self.settings {
            s.view.key_there = false;
            s.view.models.clear();
        }
        self.for_page(b, move || {
            let gone = keep_key(&host, "").is_ok();
            PageNews::Key(host.clone(), !gone && has_key(&host))
        });
    }

    pub(super) fn try_talk(&mut self, b: &mut dyn Backend) {
        let talks = self.config.talks.clone();
        let key = self.keys.get(talks.setup.host()).cloned();
        if let Some(s) = &mut self.settings {
            (s.view.note, s.view.good) = (tr("正在问…", "Asking…").into(), true);
        }
        self.for_page(b, move || {
            PageNews::Tried(if talks.ready() {
                try_out(&talks, key.as_deref())
            } else {
                Err(tr("先选好服务和模型", "Choose a service and a model first").into())
            })
        });
    }

    pub(super) fn talk_page_news(&mut self, b: &mut dyn Backend, n: PageNews) {
        let here = self.config.talks.setup.host().to_string();
        match n {
            PageNews::Key(host, there) if host == here => {
                if let Some(s) = &mut self.settings {
                    s.view.key_there = there;
                }
                if there {
                    self.ask_models(b);
                }
            }
            PageNews::Kept(host, r) => {
                let note = match r {
                    Ok(()) => {
                        self.keys.remove(&host);
                        None
                    }
                    Err((why, key)) => {
                        self.keys.insert(host.clone(), key);
                        Some(format!("{why}{}", tr("，密钥只记到 Jie 退出为止", "; the key is remembered until Jie quits")))
                    }
                };
                if let Some(s) = &mut self.settings
                    && host == here
                {
                    s.view.key_there = true;
                    (s.view.note, s.view.good) = (note.unwrap_or_default(), false);
                }
                self.ask_models(b);
            }
            PageNews::Models(host, r) if host == here => {
                let Some(s) = &mut self.settings else { return };
                match r {
                    Ok(all) => {
                        if s.view.set_models(all) {
                            return self.grant(b, jie_core::settings::Wish::Changed);
                        }
                    }
                    Err(e) => (s.view.note, s.view.good) = (e, false),
                }
            }
            PageNews::Tried(r) => {
                if let Some(s) = &mut self.settings {
                    s.view.good = r.is_ok();
                    s.view.note = r.unwrap_or_else(|e| e);
                }
            }
            _ => return,
        }
        self.paint_settings(b);
    }

    /// Begin a translation of `img`, which stands at `at`.
    pub(super) fn talk(&mut self, b: &mut dyn Backend, whom: For, img: Image, at: Rect, app: String, to: Option<&'static str>) {
        self.talking.1.drop();
        self.talking = (Some(whom), Hold::default());
        let mut talks = self.config.talks.clone();
        if let Some(t) = to {
            talks.to = t.into();
            // Asked for by name: even where the picture is in that language.
            talks.second = t.into();
        }
        let key = self.keys.get(talks.setup.host()).cloned();
        let effort = self.efforts.get(talks.setup.mark()).copied().unwrap_or(0);
        let (tx, wake) = (self.found.0.clone(), b.waker());
        let m = Means { talks, key, effort, hold: self.talking.1.clone() };
        self.spawn(move || {
            let tell = |n: TalkNews| {
                let _ = tx.send(Found::Talk(whom, n));
                wake();
            };
            let end = work(img, at, &app, &m, &tell);
            tell(TalkNews::End(end));
        });
    }

    /// The area of the screenshot, into the language of the settings or into `to`.
    pub(super) fn translate(&mut self, b: &mut dyn Backend, to: Option<&'static str>) {
        let Some(s) = &mut self.session else { return };
        let (img, at) = (s.editor.plain(true), s.editor.selection());
        s.editor.quick = None;
        s.editor.say(tr("正在翻译…", "Translating…"));
        let app = super::about(&s.editor).app;
        self.ticket += 1;
        self.talk(b, For::Shot(self.ticket), img, at, app, to);
        self.repaint(b);
    }

    /// Between a pinned picture and its translation, which is made at the first time.
    pub(super) fn pin_translate(&mut self, b: &mut dyn Backend, n: usize) {
        let p = &mut self.pins[n];
        if let Some(o) = &mut p.other {
            std::mem::swap(o, &mut p.img);
            return self.refresh_pin(b, n);
        }
        let (img, win) = (p.img.clone(), p.win);
        let at = img.rect();
        self.tell(b, Icon::Translate, tr("正在翻译…", "Translating…"));
        self.talk(b, For::Pin(win), img, at, String::new(), None);
    }

    fn pin_talk(&mut self, b: &mut dyn Backend, win: WinId, news: TalkNews) {
        let Some(n) = self.pins.iter().position(|p| p.win == win) else { return };
        let p = &mut self.pins[n];
        match news {
            TalkNews::Told(t) => {
                // It was turned in the meantime.
                if t.img.rect() != p.img.rect() {
                    return self.talking.1.drop();
                }
                (p.other, p.told) = (Some(p.img.clone()), Some(t));
            }
            TalkNews::Texts(v) => {
                if let Some(t) = &mut p.told {
                    v.into_iter().for_each(|(i, x)| t.texts[i] = Some(x));
                }
                return;
            }
            TalkNews::End(note) => {
                self.pin_told(b, n);
                self.pins[n].told = None;
                match note {
                    Some(t) => self.tell(b, Icon::Translate, &t),
                    None => self.close_toast(b),
                }
                return;
            }
            TalkNews::Effort(..) => return,
        }
        self.pin_told(b, n);
    }

    /// Paint what is known of a pinned picture's translation.
    fn pin_told(&mut self, b: &mut dyn Backend, n: usize) {
        let p = &mut self.pins[n];
        let (Some(t), Some(_)) = (&p.told, &p.other) else { return };
        let sets: Vec<_> = t.blocks.iter().zip(&t.texts).map(|(b, x)| x.as_ref().and_then(|x| lay::set(&self.fonts, b, x))).collect();
        p.img = lay::paint(&self.fonts, &t.img, &t.bare, &t.blocks, &sets);
        self.refresh_pin(b, n);
    }

    fn refresh_pin(&mut self, b: &mut dyn Backend, n: usize) {
        let p = &self.pins[n];
        let (c, z) = (p.r.center(), p.zoom);
        self.pin_zoom(b, n, z, c);
    }

    /// Everything that came at once is painted once.
    pub(super) fn talk_settled(&mut self, b: &mut dyn Backend) {
        if let Some(For::Pin(win)) = self.talking.0
            && let Some(n) = self.pins.iter().position(|p| p.win == win && p.told.is_some())
        {
            self.pin_told(b, n);
        }
    }

    pub(super) fn talk_news(&mut self, b: &mut dyn Backend, whom: For, n: TalkNews) {
        if let TalkNews::Effort(model, way) = n {
            self.efforts.insert(model, way);
            return;
        }
        match whom {
            For::Shot(t) if t == self.ticket => {
                let Some(s) = &mut self.session else { return };
                match n {
                    TalkNews::Told(t) => s.editor.show_talk(*t),
                    TalkNews::Texts(v) => s.editor.more_talk(&v),
                    TalkNews::End(note) => s.editor.end_talk(note),
                    TalkNews::Effort(..) => {}
                }
                self.repaint(b);
            }
            For::Shot(_) => {}
            For::Pin(id) => self.pin_talk(b, id, n),
        }
    }
}
