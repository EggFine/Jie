//! Random hands on the editor. Nothing they do may crash it, and painting only what changed
//! must give the same picture as painting everything.

use jie_core::canvas::Canvas;
use jie_core::editor::{Editor, Reading, Shot, Told};
use jie_core::geom::{Rect, pt, rect};
use jie_core::image::Image;
use jie_core::input::{Action, Button, Input, Key, Mods, WinInfo};
use jie_core::look::Paper;
use jie_core::talk::place;
use jie_core::text::Fonts;
use jie_core::words::{Page, Row};
use std::rc::Rc;

struct Dice(u64);

impl Dice {
    fn roll(&mut self, n: i32) -> i32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        ((self.0 >> 20) % n as u64) as i32
    }
}

fn picture(d: &mut Dice, w: i32, h: i32) -> Image {
    let mut img = Image::new(w, h);
    img.px.fill(0xFFE8ECF0);
    for _ in 0..40 {
        let (x, y) = (d.roll(w), d.roll(h));
        let (rw, rh) = (1 + d.roll(w / 3), 1 + d.roll(h / 6));
        let c = 0xFF000000 | d.roll(0xFFFFFF) as u32;
        for yy in y..(y + rh).min(h) {
            for xx in x..(x + rw).min(w) {
                img.px[(yy * w + xx) as usize] = c;
            }
        }
    }
    img
}

/// What a translation of the area begins with: some texts where there is nothing but colours.
fn told(d: &mut Dice, e: &Editor, f: &Fonts) -> Option<Told> {
    let (img, at) = (e.plain(true), e.selection());
    let rows = (0..d.roll(5)).map(|i| Row::word(rect(6 + d.roll(60), 5 + i * 24, 40 + d.roll(160), 9 + d.roll(8)), "some text"));
    let (blocks, bare) = place::study(&img, &Page::new(rows.collect()), f);
    (!blocks.is_empty()).then(|| Told { at, img, bare, texts: vec![None; blocks.len()], blocks, to: "ar", busy: true })
}

/// More than a rounding step apart.
fn differ(a: u32, b: u32) -> bool {
    [0, 8, 16].iter().any(|s| ((a >> s & 255) as i32 - (b >> s & 255) as i32).abs() > 2)
}

fn play(seed: u64, fonts: &Rc<Fonts>) {
    // One seed by itself is looked at after every step, and its pictures are kept.
    let slow = std::env::var_os("SEED").is_some();
    let mut d = Dice(seed * 7919 + 1);
    let board = seed % 4 == 3;
    let scale = [1.0, 1.25, 2.0][(seed % 3) as usize];
    let mut e = if board {
        let (w, h) = (100 + d.roll(900), 100 + d.roll(1500));
        Editor::board(picture(&mut d, w, h), rect(0, 0, 640, 480), scale, fonts.clone(), Default::default())
    } else {
        let a = Shot::new(picture(&mut d, 400, 360), pt(-400, 40), 1.0);
        let b = Shot::new(picture(&mut d, 640, 480), pt(0, 0), scale);
        let win = WinInfo { id: 1, rect: rect(50, 60, 300, 200), title: "a".into(), app: "A".into() };
        Editor::new(vec![a, b], vec![win], pt(100, 100), fonts.clone(), Default::default())
    };
    let window = |e: &Editor| match e.origin() {
        Some(o) => rect(o.x, o.y, 640, 480),
        None => rect(-400, 0, 1040, 480),
    };
    let size = window(&e);
    let (mut kept, mut whole) = (vec![0u32; (size.w * size.h) as usize], vec![0u32; (size.w * size.h) as usize]);
    let keys = "1234567890cztrfsaelyxmopdmmf0tt";
    let mut down = false;
    let mut story = Vec::new();
    let mut coming: Option<usize> = None;
    for step in 0..260 {
        let w = window(&e);
        let at = pt(w.x + d.roll(w.w), w.y + d.roll(w.h));
        let mods = Mods { ctrl: d.roll(6) == 0, shift: d.roll(6) == 0, alt: d.roll(12) == 0 };
        let input = match d.roll(21) {
            0..6 => Input::Move(at, mods),
            6..9 if down => Input::Up { at, button: Button::Left, mods },
            6..12 => {
                down = true;
                Input::Down { at, button: Button::Left, clicks: 1 + d.roll(3) as u8 / 2, mods }
            }
            12 => Input::Down { at, button: [Button::Right, Button::Middle][d.roll(2) as usize], clicks: 1, mods },
            13 => Input::Wheel { at, steps: [1.0, -1.0, 0.3, -3.0][d.roll(4) as usize], mods },
            14 => Input::Text(["a", "你好", "x y", "\n", "🙂", ""][d.roll(6) as usize].into()),
            15 => Input::Preedit(["ni", "", "你h"][d.roll(3) as usize].into(), d.roll(4) as usize),
            16 => {
                let all = [
                    Key::Esc,
                    Key::Enter,
                    Key::Tab,
                    Key::Back,
                    Key::Delete,
                    Key::Left,
                    Key::Right,
                    Key::Up,
                    Key::Down,
                    Key::Home,
                    Key::End,
                    Key::PageUp,
                    Key::PageDown,
                    Key::Space,
                    Key::Shift,
                    Key::Alt,
                    Key::F(1),
                    Key::F(3),
                ];
                Input::Key(all[d.roll(all.len() as i32) as usize], mods)
            }
            17 => Input::Lift([Key::Space, Key::Alt][d.roll(2) as usize]),
            _ => Input::Key(Key::Char(keys.as_bytes()[d.roll(keys.len() as i32) as usize] as char), mods),
        };
        down &= !matches!(input, Input::Up { .. });
        story.push(format!("{input:?}"));
        if slow {
            eprintln!("{step}: {}", story.last().unwrap());
        }
        let did = e.input(input);
        if matches!(did, Some(Action::Copy | Action::Save | Action::Pin)) {
            let img = e.render();
            assert!(img.w > 0 && img.h > 0);
            for k in e.keep() {
                assert_eq!(k.marks.is_empty(), k.under.is_none());
            }
        }
        // The answer comes piece by piece, whatever happens meanwhile.
        if let Some(n) = coming {
            let text = ["short", "", "一段长得多的译文，比原来的地方宽出好几倍，只能折行", "🙂"][d.roll(4) as usize];
            match d.roll(4) {
                0 => e.more_talk(&[(n, text.into()), (n + 1, "two".into())]),
                1 if n > 3 => {
                    e.end_talk((n > 4).then(|| "that was all".into()));
                    coming = None;
                }
                _ => {}
            }
            coming = coming.map(|n| n + 1);
        }
        match (did, d.roll(3)) {
            (Some(Action::Translate | Action::Into(_)), _) => {
                if let Some(t) = told(&mut d, &e, fonts) {
                    e.show_talk(t);
                    coming = Some(0);
                }
            }
            (Some(Action::Cover), n) => {
                let r = e.selection();
                let some: Vec<Rect> = (0..n).map(|i| rect(r.x + i * 30, r.y + 5, 24, 9).intersect(&r)).filter(|r| !r.is_empty()).collect();
                e.cover(&some);
            }
            (Some(Action::Ocr), n) => {
                let r = e.selection();
                let rows = (0..n * 3).map(|i| Row::word(rect(r.x + 4, r.y + i * 20, 70, 14), ["some text", "一行文字", "x = 1;"][i as usize % 3]));
                let codes = if n == 1 { vec![(rect(r.x, r.y, 30, 30), "https://example.com".to_string())] } else { vec![] };
                e.show_reading(Reading::new(Page::new(rows.collect()), codes));
            }
            (Some(Action::Paper(_)), n) => e.set_paper((n > 0).then(|| Rc::new(Paper::new(picture(&mut d, 90, 70))))),
            (Some(Action::PasteImage), _) if e.desk_size() < 4_000_000 => e.append(&picture(&mut d, 200, 90)),
            _ => {}
        }
        let now: Rect = window(&e);
        for r in e.take_damage() {
            let mut c = Canvas::new(&mut kept, now.w as usize, now);
            c.clip = r.intersect(&now);
            e.paint(&mut c);
        }
        if step % 8 == 7 || slow {
            e.paint(&mut Canvas::new(&mut whole, now.w as usize, now));
            // Parts of the plane that no screen shows do not matter.
            for i in (0..whole.len()).filter(|_| !board) {
                let p = pt(now.x + i as i32 % now.w, now.y + i as i32 / now.w);
                if !e.shots().iter().any(|s| s.rect.contains(p)) {
                    (whole[i], kept[i]) = (0, 0);
                }
            }
            if let Some(i) = (0..whole.len()).find(|&i| differ(whole[i], kept[i])) {
                if slow {
                    for (name, px) in [("whole", &whole), ("kept", &kept)] {
                        let img = Image { w: now.w, h: now.h, px: px.clone() };
                        std::fs::write(format!("/tmp/{name}.png"), jie_core::codec::encode_png(&img, jie_core::codec::Effort::Instant).unwrap())
                            .unwrap();
                    }
                }
                let p = pt(now.x + i as i32 % now.w, now.y + i as i32 / now.w);
                let n = (0..whole.len()).filter(|&i| differ(whole[i], kept[i])).count();
                panic!("seed {seed} step {step}: {n} stale pixels, first at {p:?}, after\n{}", story[story.len().saturating_sub(9)..].join("\n"));
            }
        }
    }
}

#[test]
fn random_hands() {
    let files = ["/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf", "/System/Library/Fonts/Helvetica.ttc", "C:\\Windows\\Fonts\\arial.ttf"];
    let data = files.iter().find_map(|f| std::fs::read(f).ok()).map(|d| &*d.leak());
    let fonts = Rc::new(Fonts::new(data.map(|d: &'static [u8]| (d, 0))));
    let only = std::env::var("SEED").ok().and_then(|s| s.parse().ok());
    let from = std::env::var("FROM").ok().and_then(|s| s.parse().ok()).unwrap_or(0);
    for seed in only.map_or(from..from + 40, |s: u64| s..s + 1) {
        if std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| play(seed, &fonts))).is_err() {
            panic!("\nseed {seed} broke, run again with SEED={seed}");
        }
    }
}
