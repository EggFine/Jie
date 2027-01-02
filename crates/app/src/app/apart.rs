//! Work for a second copy of the program that ends afterwards: reading text and codes, and
//! the picture formats of the system. What those load stays in memory for good otherwise.

use crate::platform::{self, Result, lacks_letters, read_text};
use jie_core::bars::read_bars;
use jie_core::codec::{decode_png, read_qr};
use jie_core::cutter::Out;
use jie_core::formats::Format;
use jie_core::geom::{Rect, rect};
use jie_core::image::Image;
use jie_core::ui::Lang;
use jie_core::words::{Page, Row};
use std::io::{Read, Write};
use std::path::Path;
use std::process::{Child, Command, Stdio};

/// What a picture says.
#[derive(Default, Debug)]
pub struct Said {
    pub rows: Vec<Row>,
    pub codes: Vec<(Rect, String)>,
    /// What went wrong, or what would make it better.
    pub note: Option<String>,
}

impl Said {
    pub fn offset(mut self, dx: i32, dy: i32) -> Said {
        self.rows.iter_mut().for_each(|r| r.offset(dx, dy));
        self.codes.iter_mut().for_each(|c| c.0 = c.0.offset(dx, dy));
        self
    }

    /// Everything as text to paste.
    pub fn text(self) -> String {
        let mut all: Vec<String> = self.codes.into_iter().map(|c| c.1).collect();
        all.push(Page::new(self.rows).shaped());
        all.retain(|t| !t.is_empty());
        all.join("\n")
    }
}

fn here(img: &Image) -> Said {
    let mut codes = read_qr(img);
    codes.extend(read_bars(img));
    #[cfg(debug_assertions)]
    eprintln!("codes {codes:?}");
    let mut said = Said { codes, note: lacks_letters(), ..Said::default() };
    match read_text(img) {
        // The squares of a code also read as letters, and the digits below a bar code are in it.
        Ok(rows) => said.rows = rows.into_iter().filter(|r| !said.codes.iter().any(|c| c.0.contains(r.r.center()))).collect(),
        Err(e) => said.note = Some(e.to_string()),
    }
    said
}

pub fn start(args: &[&str]) -> Result<Child> {
    Ok(Command::new(std::env::current_exe()?)
        .arg("--apart")
        .arg(jie_core::ui::lang().code())
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()?)
}

/// A picture as it goes from one process to the other.
pub(super) fn send(img: &Image, to: &mut impl Write) -> std::io::Result<()> {
    to.write_all(&img.w.to_le_bytes())?;
    to.write_all(&img.h.to_le_bytes())?;
    for part in img.px.chunks(16384) {
        let bytes: Vec<u8> = part.iter().flat_map(|p| p.to_le_bytes()).collect();
        to.write_all(&bytes)?;
    }
    Ok(())
}

pub(super) fn take(from: &mut impl Read) -> Result<Image> {
    let mut head = [0u8; 8];
    from.read_exact(&mut head)?;
    let n = |i: usize| i32::from_le_bytes([head[i], head[i + 1], head[i + 2], head[i + 3]]);
    let (w, h) = (n(0), n(4));
    if w <= 0 || h <= 0 || w as i64 * h as i64 > 1 << 29 {
        return Err("no picture came back".into());
    }
    let mut px = Vec::with_capacity(w as usize * h as usize);
    let mut row = vec![0u8; w as usize * 4];
    for _ in 0..h {
        from.read_exact(&mut row)?;
        px.extend(row.as_chunks::<4>().0.iter().map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]])));
    }
    Ok(Image { w, h, px })
}

/// Hand something over and take what comes back.
pub(super) fn tell(args: &[&str], what: &[u8]) -> Result<Vec<u8>> {
    let mut c = start(args)?;
    let sent = c.stdin.take().ok_or("no pipe")?.write_all(what);
    let d = finish(c)?;
    sent?;
    Ok(d)
}

/// The same for one that ends when nobody holds its input any more.
pub(super) fn wait_for(args: &[&str], what: &[u8]) -> Result<Vec<u8>> {
    let mut c = start(args)?;
    let mut to = c.stdin.take().ok_or("no pipe")?;
    to.write_all(what)?;
    to.flush()?;
    let d = finish(c);
    drop(to);
    d
}

/// The answer, once it has ended well.
fn finish(mut c: Child) -> Result<Vec<u8>> {
    let mut d = Vec::new();
    c.stdout.take().ok_or("no pipe")?.read_to_end(&mut d)?;
    if !c.wait()?.success() {
        // It says what went wrong in place of an answer.
        let text = String::from_utf8_lossy(&d).trim().to_string();
        return Err(if text.is_empty() { "it did not work".into() } else { text.into() });
    }
    Ok(d)
}

pub fn read(img: &Image) -> Said {
    let t = std::time::Instant::now();
    let go = || -> Result<Said> {
        let mut c = start(&["read"])?;
        send(img, &mut c.stdin.take().ok_or("no pipe")?)?;
        Ok(parse(&String::from_utf8_lossy(&finish(c)?)))
    };
    let said = go().unwrap_or_else(|e| Said { note: Some(e.to_string()), ..Said::default() });
    super::trace("read", t);
    said
}

/// A picture file of any kind the system knows.
pub fn open(f: &Path) -> Result<Image> {
    let mut head = [0u8; 4];
    std::fs::File::open(f)?.read_exact(&mut head)?;
    if head == *b"\x89PNG" {
        return decode_png(&std::fs::read(f)?);
    }
    let mut c = start(&["open", &f.to_string_lossy()])?;
    drop(c.stdin.take());
    let img = take(c.stdout.as_mut().ok_or("no pipe")?);
    if img.is_err() {
        finish(c)?;
        return Err("no picture came back".into());
    }
    let _ = c.wait();
    img
}

/// A format that the system writes for us.
pub fn encode(img: &Image, glow: Option<&Image>, f: Format) -> Result<Vec<u8>> {
    let mut c = start(&["encode", f.ext(), if glow.is_some() { "glow" } else { "" }])?;
    // A failure is told at the end, not by a broken pipe.
    let mut to = c.stdin.take().ok_or("no pipe")?;
    let sent = send(img, &mut to).and_then(|_| glow.map_or(Ok(()), |g| send(g, &mut to)));
    drop(to);
    let d = finish(c)?;
    sent?;
    if d.is_empty() { Err("it did not work".into()) } else { Ok(d) }
}

/// A screen that can be brighter than white, and how much brighter it was.
#[cfg(windows)]
pub fn light(from: &mut impl Read) -> Result<(Image, Option<Image>)> {
    let pic = take(from)?;
    let mut there = [0];
    from.read_exact(&mut there)?;
    let glow = if there[0] == 1 { Some(take(from)?) } else { None };
    Ok((pic, glow))
}

/// Which of the borrowed formats there are.
pub fn can_encode() -> Vec<Format> {
    let d = start(&["formats"]).and_then(finish).unwrap_or_default();
    String::from_utf8_lossy(&d).split_whitespace().filter_map(Format::from_ext).collect()
}

/// What a film can be made into.
pub fn outs() -> Vec<Out> {
    let d = start(&["outs"]).and_then(finish).unwrap_or_default();
    String::from_utf8_lossy(&d).split_whitespace().filter_map(Out::from_code).collect()
}

/// Windows lists what a program can do when its icon on the taskbar is clicked.
pub fn offer_tasks() {
    #[cfg(windows)]
    let _ = start(&["tasks"]).and_then(finish);
}

fn parse(text: &str) -> Said {
    let mut said = Said::default();
    for l in text.lines() {
        match l.split_once(' ') {
            Some(("row", r)) => said.rows.extend(Row::from_line(r)),
            Some(("note", n)) => said.note = Some(n.into()),
            Some(("code", c)) => {
                let v: Vec<&str> = c.splitn(5, ' ').collect();
                let n = |i: usize| v.get(i).and_then(|n| n.parse().ok()).unwrap_or(0);
                if let Some(s) = v.get(4) {
                    said.codes.push((rect(n(0), n(1), n(2), n(3)), s.replace('\u{1}', "\n")));
                }
            }
            _ => {}
        }
    }
    said
}

fn write(said: &Said) -> String {
    let mut out = String::new();
    for r in &said.rows {
        out += &format!("row {}\n", r.to_line());
    }
    for (r, s) in &said.codes {
        out += &format!("code {} {} {} {} {}\n", r.x, r.y, r.w, r.h, s.replace(['\n', '\r'], "\u{1}"));
    }
    if let Some(n) = &said.note {
        out += &format!("note {}\n", n.replace('\n', " "));
    }
    out
}

/// The second copy: does one thing and says it on its standard output.
pub fn serve(args: &[String]) {
    jie_core::ui::set_lang(args.first().and_then(|l| Lang::read(l)).unwrap_or(Lang::En));
    let words: Vec<&str> = args.iter().skip(1).map(String::as_str).collect();
    #[cfg(windows)]
    platform::win::settled();
    let (mut from, mut to) = (std::io::stdin(), std::io::stdout());
    let mut go = |to: &mut std::io::Stdout| -> Result<()> {
        match words[..] {
            ["read"] => to.write_all(write(&here(&take(&mut from)?)).as_bytes())?,
            ["open", f] => send(&platform::decode(Path::new(f))?, to)?,
            ["encode", f, glow] => {
                let f = Format::from_ext(f).ok_or("no such format")?;
                let img = take(&mut from)?;
                let glow = if glow.is_empty() { None } else { Some(take(&mut from)?) };
                to.write_all(&platform::encode(&img, glow.as_ref(), f)?)?;
            }
            #[cfg(windows)]
            ["light", x, y, w, h, white] => {
                let n = |s: &str| s.parse().unwrap_or(0);
                let mut next = || {
                    let mut b = [0];
                    from.read_exact(&mut b).is_ok()
                };
                let mut give = |pic: &Image, glow: Option<&Image>| {
                    send(pic, to)?;
                    to.write_all(&[glow.is_some() as u8])?;
                    glow.map_or(Ok(()), |g| send(g, to))?;
                    Ok(to.flush()?)
                };
                platform::film::light(jie_core::geom::rect(n(x), n(y), n(w), n(h)), white.parse()?, &mut next, &mut give)?;
            }
            ["take", ref rest @ ..] => super::take::serve(rest)?,
            ["hands"] => super::take::watch_hands()?,
            ["listen"] => super::take::listen()?,
            ["lens", ref look @ ..] => super::camera::serve(look)?,
            ["cut", f] => super::cutting::serve(f)?,
            ["make", f, new, ref order @ ..] => super::cutting::make(f, new, order)?,
            ["ask"] => super::talk::ask(to)?,
            ["models"] => super::talk::list(to)?,
            ["key", what, host] => super::talk::keys(what, host, to)?,
            ["outs"] => {
                let all: Vec<&str> = super::cutting::outs().iter().map(|o| o.code()).collect();
                to.write_all(all.join(" ").as_bytes())?;
            }
            ["formats"] => {
                let all: Vec<&str> = platform::can_encode().iter().map(|f| f.ext()).collect();
                to.write_all(all.join(" ").as_bytes())?;
            }
            #[cfg(windows)]
            ["tasks"] => platform::win::files::jump_list()?,
            _ => return Err("nothing to do".into()),
        }
        Ok(())
    };
    if let Err(e) = go(&mut to) {
        let _ = to.write_all(e.to_string().as_bytes());
        let _ = to.flush();
        std::process::exit(1);
    }
    let _ = to.flush();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_was_read_crosses_over() {
        let said =
            Said {
                rows: vec![Row::word(rect(1, 2, 30, 10), "两个 字")], codes: vec![(rect(5, 6, 7, 8), "a b\nc".into())], note: Some("x".into())
            };
        let back = parse(&write(&said));
        assert_eq!((back.rows[0].text.as_str(), back.rows[0].r), ("两个 字", rect(1, 2, 30, 10)));
        assert_eq!(back.codes, vec![(rect(5, 6, 7, 8), "a b\nc".into())]);
        assert_eq!(back.text(), "a b\nc\n两个 字");
        let img = Image { w: 3, h: 2, px: (0..6).collect() };
        let mut d = Vec::new();
        send(&img, &mut d).unwrap();
        assert!(take(&mut &d[..]).unwrap().px == img.px);
        assert!(take(&mut &d[..20]).is_err());
    }
}

#[cfg(test)]
mod look {
    /// JIE_LOOK=picture.png JIE_WORDS=words.tsv: writes picture.png.out.png with every text
    /// replaced, to be looked at.
    #[test]
    fn at_a_translated_picture() {
        let Ok(file) = std::env::var("JIE_LOOK") else { return };
        use jie_core::talk::{lay, place, tongue};
        let img = jie_core::codec::decode_png(&std::fs::read(&file).unwrap()).unwrap();
        let words = std::fs::read_to_string(std::env::var("JIE_WORDS").unwrap_or_default()).unwrap_or_default();
        let fonts = crate::platform::fonts();
        let t = std::time::Instant::now();
        let said = super::here(&img);
        eprintln!("read {:?}", t.elapsed());
        let page = jie_core::words::Page::new(said.rows);
        let t = std::time::Instant::now();
        let (blocks, bare) = place::study(&img, &page, &fonts);
        eprintln!("study {:?}", t.elapsed());
        let find = |t: &str| words.lines().filter_map(|l| l.split_once('\t')).find(|l| l.0 == t).map(|l| l.1.to_string());
        let texts: Vec<Option<String>> =
            blocks.iter().map(|b| if tongue::has_words(&b.text, &[]) && !b.code { find(&b.text) } else { None }).collect();
        for (b, t) in blocks.iter().zip(&texts) {
            eprintln!(
                "{:?} {:06x} {}px {:.2} base {} pitch {:.1} {:?} room {:?}{}{} | {} => {:?}",
                b.area(),
                b.ink & 0xFFFFFF,
                b.px,
                b.heavy,
                b.base,
                b.pitch,
                b.side,
                b.room,
                if b.rough { " rough" } else { "" },
                if b.code { " code" } else { "" },
                b.text,
                t
            );
        }
        let t = std::time::Instant::now();
        let sets: Vec<_> = blocks.iter().zip(&texts).map(|(b, t)| t.as_ref().and_then(|t| lay::set(&fonts, b, t))).collect();
        let out = lay::paint(&fonts, &img, &bare, &blocks, &sets);
        eprintln!("paint {:?}", t.elapsed());
        std::fs::write(format!("{file}.out.png"), jie_core::codec::encode_png(&out, jie_core::codec::Effort::Instant).unwrap()).unwrap();
        std::fs::write(format!("{file}.bare.png"), jie_core::codec::encode_png(&bare, jie_core::codec::Effort::Instant).unwrap()).unwrap();
    }
}
