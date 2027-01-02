//! Whatever the pointer can press in a window, the Tab key and a screen reader find too.
use jie_core::config::Config;
use jie_core::cutter::Cutter;
use jie_core::editor::{Editor, Shot};
use jie_core::geom::{Point, Rect, pt, rect};
use jie_core::image::Image;
use jie_core::input::{Button, Cursor, Input, Key, Mods};
use jie_core::settings::{PAGES, Settings};
use jie_core::stops::{Kind, Stop, View};
use jie_core::text::Fonts;
use std::rc::Rc;

fn fonts() -> Fonts {
    let d = std::fs::read("/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc").unwrap_or_default();
    Fonts::new([(&*d.leak(), 0)].into_iter().filter(|d| !d.0.is_empty()))
}

/// Goes over all of it in small steps; `hot` tells whether a press there does something.
fn all_found(what: &str, all: &[Stop], r: Rect, mut hot: impl FnMut(Point) -> bool) {
    for s in all {
        assert!(!s.name.trim().is_empty(), "{what}: {:?} at {:?} has no name", s.kind, s.r);
    }
    for y in (r.y..r.bottom()).step_by(5) {
        for x in (r.x..r.right()).step_by(5) {
            let p = pt(x, y);
            let found = all.iter().any(|s| s.kind != Kind::Text && s.r.grow(6).contains(p));
            assert!(found || !hot(p), "{what}: nothing is said of {p:?}");
        }
    }
    for s in all.iter().filter(|s| !s.off && s.kind != Kind::Text) {
        assert!(hot(s.spot()), "{what}: {} cannot be pressed at {:?}", s.name, s.spot());
    }
}

#[test]
fn settings() {
    let f = fonts();
    for page in PAGES {
        for more in [false, true] {
            let mut s = Settings::new(1.0, Config::default(), page);
            (s.more, s.config.talks.on) = (more, true);
            let (w, h) = s.size();
            let all = s.stops(&f);
            all_found(&format!("{page:?}"), &all, rect(0, 0, w, h), |p| {
                s.input(&Input::Move(p, Mods::default()), &f);
                s.cursor() != Cursor::Arrow
            });
        }
    }
}

#[test]
fn cutter() {
    let f = fonts();
    let mut s = Cutter::new(1.0, (1000, 760), "a.mp4".into(), (1280, 720), 9000, [true, true], true);
    let all = s.stops(&f);
    all_found("cutter", &all, rect(0, 0, 1000, 760), |p| {
        s.input(&Input::Move(p, Mods::default()), &f);
        s.cursor() == Cursor::Hand
    });
}

#[test]
fn editor() {
    let fonts = Rc::new(fonts());
    let m = Mods::default();
    for tool in "0123456789".chars() {
        let shot = Shot::new(Image::filled(1400, 900, 0xFF80_8080), pt(0, 0), 1.0);
        let mut e = Editor::new(vec![shot], Vec::new(), pt(0, 0), fonts.clone(), Default::default());
        e.input(Input::Down { at: pt(300, 300), button: Button::Left, clicks: 1, mods: m });
        e.input(Input::Move(pt(900, 600), m));
        e.input(Input::Up { at: pt(900, 600), button: Button::Left, mods: m });
        e.input(Input::Key(Key::Char(tool), m));
        let all = e.stops(&fonts);
        assert!(all.len() > 15, "{tool}: {}", all.len());
        all_found(&format!("tool {tool}"), &all, rect(280, 230, 700, 480), |p| {
            e.input(Input::Move(p, m));
            e.cursor() == Cursor::Hand
        });
    }
}
