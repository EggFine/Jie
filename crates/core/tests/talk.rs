//! A translation takes the place of the picture, and gives it back untouched.

use jie_core::editor::{Editor, Shot, Told};
use jie_core::geom::{pt, rect};
use jie_core::image::Image;
use jie_core::input::{Action, Button, Input, Key, Mods};
use jie_core::talk::place;
use jie_core::text::Fonts;
use jie_core::words::{Page, Row};
use std::rc::Rc;

fn key(c: char) -> Input {
    Input::Key(Key::Char(c), Mods::default())
}

#[test]
fn the_original_comes_back_as_it_was() {
    let mut img = Image::new(400, 300);
    img.px.fill(0xFFF4F4F4);
    // Something that could be letters: two rows of strokes.
    for y in [40, 90] {
        for x in (60..240).step_by(6) {
            (y..y + 14).for_each(|y| img.row_mut(y)[x..x + 2].fill(0xFF203040));
        }
    }
    let fonts = Rc::new(Fonts::new([]));
    let mut e = Editor::new(vec![Shot::new(img.clone(), pt(0, 0), 1.0)], vec![], pt(10, 10), fonts.clone(), Default::default());
    let m = Mods::default();
    for i in [
        Input::Down { at: pt(20, 20), button: Button::Left, clicks: 1, mods: m },
        Input::Move(pt(200, 100), m),
        Input::Move(pt(320, 200), m),
        Input::Up { at: pt(320, 200), button: Button::Left, mods: m },
    ] {
        e.input(i);
    }
    let at = e.selection();
    assert!(at.w > 290 && at.h > 170);
    assert_eq!(e.input(key('t')), Some(Action::Translate));
    let rows = vec![Row::word(rect(60 - at.x, 40 - at.y, 180, 14), "Good morning"), Row::word(rect(60 - at.x, 90 - at.y, 180, 14), "Good night")];
    let area = e.plain(true);
    let (blocks, bare) = place::study(&area, &Page::new(rows), &fonts);
    // Without fonts nothing can be measured, and then nothing is claimed.
    assert!(blocks.is_empty() && bare.px == area.px);
    let block = |y: i32, t: &str| place::Block {
        text: t.into(),
        code: false,
        rows: vec![rect(60 - at.x, y - at.y, 180, 14)],
        ink: 0xFF203040,
        px: 14.0,
        heavy: 1.0,
        base: y - at.y + 12,
        pitch: 0.0,
        side: place::Side::Left,
        room: rect(60 - at.x, y - at.y, 200, 20),
        rough: false,
    };
    let mut bare = area.clone();
    bare.px.fill(0xFFF4F4F4);
    let blocks = vec![block(40, "Good morning"), block(90, "Good night")];
    e.show_talk(Told { at, img: area.clone(), bare: bare.clone(), blocks, texts: vec![None, None], to: "de", busy: true });
    assert_eq!(e.plain(false).px, area.px, "nothing has come yet");
    e.more_talk(&[(0, "Guten Morgen".into())]);
    let half = e.plain(false);
    assert!(half.px != area.px && half.row(95)[45..220] == area.row(95)[45..220], "the other text still stands there");
    e.more_talk(&[(1, "Gute Nacht".into()), (7, "nobody asked".into())]);
    e.end_talk(None);
    assert_eq!(e.plain(false).px, bare.px, "no letters without fonts, but the old ones are gone");
    // Alt shows the original for as long as it is held, and T for as long as one likes.
    e.input(Input::Key(Key::Alt, m));
    assert_eq!(e.shots()[0].img.px, img.px);
    e.input(Input::Lift(Key::Alt));
    assert!(e.shots()[0].img.px != img.px);
    e.input(key('t'));
    assert_eq!(e.render().px, area.px);
    e.input(key('t'));
    assert!(e.render().px != area.px);
    // The right button takes only the translation away.
    assert_eq!(e.input(Input::Down { at: pt(300, 190), button: Button::Right, clicks: 1, mods: m }), None);
    assert_eq!(e.shots()[0].img.px, img.px);
    assert_eq!(e.selection(), at);
}
