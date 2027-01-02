//! Going to a service and coming back with every piece: in parcels, several at a time, once
//! more where something got lost, and in other words where a model does not know some. The
//! network itself is somebody else's.

use super::job::{is_sound, mended};
use super::json::Json;
use super::model::{Answer, Ask, No, Piece, Request, Setup, ask, efforts, why};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed};

/// How a question ended: the number of the answer, and after how many seconds to come back.
pub struct Got {
    pub status: u16,
    pub wait: Option<u64>,
}

/// Put a question; what comes is handed over as it comes, with the number of the answer.
pub type Net<'a> = &'a (dyn Fn(&Request, &mut dyn FnMut(u16, &[u8])) -> Result<Got, String> + Sync);

#[derive(Debug, PartialEq)]
pub enum News {
    /// The text of a piece, with its marks.
    Piece(usize, String),
    /// The service is busy; it goes on after so many seconds.
    Wait(u64),
    /// Which of [`efforts`] the model took.
    Effort(usize),
}

pub struct Errand<'a> {
    pub setup: &'a Setup,
    pub key: &'a str,
    pub to: &'a str,
    pub pieces: &'a [Piece],
    pub words: &'a [(String, String)],
    pub picture: Option<(&'a str, &'a str)>,
    /// The one that worked last time.
    pub effort: usize,
}

/// In one question: more makes the first words late, and models forget some.
const LETTERS: usize = 2600;
const PIECES: usize = 45;
const AT_ONCE: usize = 4;
/// A program takes seconds to start, so it gets more at a time.
const TOOL: (usize, usize, usize) = (9000, 160, 2);

fn parcels(pieces: &[Piece], most: usize, many: usize) -> Vec<Vec<Piece>> {
    let mut out: Vec<Vec<Piece>> = Vec::new();
    let mut size = 0;
    for p in pieces {
        let n = p.text.chars().count() + 12;
        if out.is_empty() || size + n > most || out.last().is_some_and(|l| l.len() >= many) {
            out.push(Vec::new());
            size = 0;
        }
        size += n;
        out.last_mut().unwrap().push(p.clone());
    }
    out
}

/// What went wrong, and what the service said about it.
pub type Failure = (No, String);

impl Errand<'_> {
    /// Ask for everything. How many pieces came back, or why none did.
    pub fn run(&self, net: Net, tell: &mut (dyn FnMut(News) + Send), sleep: &(dyn Fn(u64) + Sync)) -> Result<usize, Failure> {
        // A model on this computer does one thing after the other anyway.
        let (letters, many, at_once) = match (self.setup.is_tool(), self.setup.is_local()) {
            (true, _) => TOOL,
            (_, local) => (LETTERS, PIECES, if local { 1 } else { AT_ONCE }),
        };
        let parcels = parcels(self.pieces, letters, many);
        let (next, effort, blind, came) = (AtomicUsize::new(0), AtomicUsize::new(self.effort), AtomicBool::new(false), AtomicUsize::new(0));
        let tell = Mutex::new(tell);
        let wrong: Mutex<Option<Failure>> = Mutex::new(None);
        let work = || {
            while let Some(parcel) = parcels.get(next.fetch_add(1, Relaxed)) {
                let mut left = parcel.clone();
                // What is missing after the first time is asked once more.
                for _ in 0..2 {
                    let r = self.one(&left, net, &tell, sleep, &effort, &blind);
                    left.retain(|p| !r.0.contains(&p.id));
                    came.fetch_add(r.0.len(), Relaxed);
                    if let Some(e) = r.1 {
                        // The others would hear the same.
                        next.store(usize::MAX / 2, Relaxed);
                        wrong.lock().unwrap().get_or_insert(e);
                        return;
                    }
                    if left.is_empty() {
                        break;
                    }
                }
            }
        };
        std::thread::scope(|s| {
            for _ in 1..at_once.min(parcels.len()) {
                s.spawn(work);
            }
            work();
        });
        let came = came.into_inner();
        match wrong.into_inner().unwrap() {
            Some(e) => Err(e),
            None if came == 0 && !self.pieces.is_empty() => Err((No::Other, String::new())),
            None => Ok(came),
        }
    }

    /// One parcel, with as many tries as it takes to find words that the model knows.
    fn one(
        &self,
        parcel: &[Piece],
        net: Net,
        tell: &Mutex<&mut (dyn FnMut(News) + Send)>,
        sleep: &(dyn Fn(u64) + Sync),
        effort: &AtomicUsize,
        blind: &AtomicBool,
    ) -> (Vec<usize>, Option<Failure>) {
        let ways = efforts(self.setup);
        let mut came: Vec<usize> = Vec::new();
        let (mut waits, mut tries) = (0, 0);
        loop {
            tries += 1;
            let way = effort.load(Relaxed).min(ways.len() - 1);
            let seeing = self.picture.filter(|_| !blind.load(Relaxed));
            let left: Vec<Piece> = parcel.iter().filter(|p| !came.contains(&p.id)).cloned().collect();
            let q = ask(self.setup, self.key, &Ask { to: self.to, pieces: &left, words: self.words, picture: seeing }, &ways[way]);
            let (mut answer, mut refusal) = (Answer::new(self.setup.way()), Vec::new());
            let mut take = |all: Vec<(usize, String)>| {
                for (id, t) in all {
                    let Some(p) = left.iter().find(|p| p.id == id) else { continue };
                    let t = mended(&t, self.to);
                    if !came.contains(&id) && is_sound(&p.text, &t, self.to) {
                        came.push(id);
                        (tell.lock().unwrap())(News::Piece(id, t));
                    }
                }
            };
            let got = net(&q, &mut |status, bytes| {
                if status / 100 == 2 {
                    take(answer.feed(bytes));
                } else if refusal.len() < 1 << 16 {
                    refusal.extend_from_slice(bytes);
                }
            });
            take(answer.end());
            let got = match got {
                Ok(g) => g,
                Err(e) if !came.is_empty() || tries > 1 => return (came, Some((No::Down, e))),
                // Connections break; once is nothing.
                Err(_) => continue,
            };
            if got.status / 100 == 2 {
                if way != self.effort {
                    (tell.lock().unwrap())(News::Effort(way));
                }
                let wrong = answer.wrong.filter(|_| came.is_empty());
                return (came, wrong.map(|w| (why(400, &w), w)));
            }
            let body = String::from_utf8_lossy(&refusal).into_owned();
            let no = why(got.status, &body);
            let said = said(&body);
            match no {
                _ if tries >= 8 => return (came, Some((no, said))),
                No::Blind if seeing.is_some() => blind.store(true, Relaxed),
                No::Setting if way + 1 < ways.len() => {
                    let _ = effort.compare_exchange(way, way + 1, Relaxed, Relaxed);
                }
                // It may be the picture that it does not say.
                No::Setting if seeing.is_some() => blind.store(true, Relaxed),
                No::Busy | No::Down if waits < 3 => {
                    waits += 1;
                    let n = got.wait.unwrap_or(1 << waits).clamp(1, 120);
                    if n > 90 {
                        return (came, Some((no, said)));
                    }
                    if n > 2 {
                        (tell.lock().unwrap())(News::Wait(n));
                    }
                    sleep(n);
                }
                _ => return (came, Some((no, said))),
            }
        }
    }
}

/// What the service itself says, short enough to show.
pub fn said(body: &str) -> String {
    let j = Json::parse(body.trim());
    let j = j.as_ref().map(|j| if let [first, ..] = j.list() { first } else { j });
    let text = j.and_then(|j| ["error.message", "message", "error", "msg"].iter().find_map(|k| j.text(k))).unwrap_or("");
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if text.chars().count() > 160 { text.chars().take(159).chain(['…']).collect() } else { text }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::talk::json::{n, obj, s};

    fn pieces(n: usize) -> Vec<Piece> {
        (1..=n).map(|i| Piece { id: i, text: format!("Word number {i}"), kind: "line", room: 20 }).collect()
    }

    fn setup() -> Setup {
        Setup { service: "deepseek".into(), base: "https://api.deepseek.com".into(), model: "m".into(), ..Setup::default() }
    }

    /// What a question asks for: the numbers of its pieces.
    fn ids(q: &Request) -> Vec<i64> {
        let body = Json::parse(q.body.as_ref().unwrap()).unwrap();
        let said = body.text("messages.1.content").map(String::from).or(body.text("messages.1.content.1.text").map(String::from)).unwrap();
        Json::parse(&said).unwrap().get("pieces").unwrap().list().iter().filter_map(|p| p.get("id")?.int()).collect()
    }

    fn line(id: i64, t: &str) -> Vec<u8> {
        let one = obj([("id", n(id)), ("text", s(t))]).write();
        let d = obj([("choices", Json::List(vec![obj([("delta", obj([("content", s(one + "\n"))]))])]))]);
        format!("data: {}\n\n", d.write()).into_bytes()
    }

    fn go(e: &Errand, net: Net) -> (Result<usize, Failure>, Vec<News>, Vec<u64>) {
        let (mut news, slept) = (Vec::new(), Mutex::new(Vec::new()));
        let r = e.run(net, &mut |x| news.push(x), &|t| slept.lock().unwrap().push(t));
        (r, news, slept.into_inner().unwrap())
    }

    #[test]
    fn everything_comes_back_in_several_parcels() {
        let (p, c) = (pieces(200), setup());
        let e = Errand { setup: &c, key: "k", to: "zh-Hans", pieces: &p, words: &[], picture: None, effort: 0 };
        let asked = AtomicUsize::new(0);
        let (r, news, _) = go(&e, &|q, take| {
            asked.fetch_add(1, Relaxed);
            let ids = ids(q);
            // The first of each parcel gets lost the first time.
            for &i in ids.iter().skip((ids.len() > 1) as usize) {
                take(200, &line(i, &format!("第 {i} 个词")));
            }
            Ok(Got { status: 200, wait: None })
        });
        assert_eq!((r, news.len()), (Ok(200), 200));
        assert!(news.contains(&News::Piece(1, "第 1 个词".into())) && asked.into_inner() == 10);
    }

    #[test]
    fn other_words_for_models_that_know_fewer() {
        let (p, c) = (pieces(2), setup());
        let e = Errand { setup: &c, key: "k", to: "zh-Hans", pieces: &p, words: &[], picture: Some(("AA==", "image/png")), effort: 0 };
        let (r, news, slept) = go(&e, &|q, take| {
            let b = q.body.as_ref().unwrap();
            let (status, no) = match () {
                _ if b.contains("\"thinking\"") => (400, r#"{"error":{"message":"Unknown parameter: thinking"}}"#),
                _ if b.contains("image_url") => (400, r#"{"error":{"message":"this model does not support image input"}}"#),
                _ if !q.headers.iter().any(|h| h.1 == "Bearer k") => (401, ""),
                _ => (200, ""),
            };
            take(status, no.as_bytes());
            if status == 200 {
                ids(q).into_iter().for_each(|i| take(200, &line(i, "词")));
            }
            Ok(Got { status, wait: None })
        });
        assert_eq!((r, slept.len()), (Ok(2), 0));
        assert!(news.iter().any(|n| matches!(n, News::Effort(1))));
    }

    #[test]
    fn busy_and_broken() {
        let (p, c) = (pieces(1), setup());
        let e = Errand { setup: &c, key: "k", to: "zh-Hans", pieces: &p, words: &[], picture: None, effort: 0 };
        let asked = AtomicUsize::new(0);
        let (r, _, slept) = go(&e, &|q, take| match asked.fetch_add(1, Relaxed) {
            0 => Err("reset".into()),
            1 => Ok(Got { status: 429, wait: Some(7) }),
            _ => {
                take(200, &line(ids(q)[0], "词"));
                Ok(Got { status: 200, wait: None })
            }
        });
        assert_eq!((r, slept), (Ok(1), vec![7]));
        let (r, ..) = go(&e, &|_, take| {
            take(402, br#"{"error":{"message":"Insufficient  Balance"}}"#);
            Ok(Got { status: 402, wait: None })
        });
        assert_eq!(r, Err((No::Money, "Insufficient Balance".into())));
        // An answer that is none.
        let (r, news, _) = go(&e, &|q, take| {
            take(200, &line(ids(q)[0], ""));
            Ok(Got { status: 200, wait: None })
        });
        assert_eq!((r, news.len()), (Err((No::Other, String::new())), 0));
    }
}
