//! What was brighter than white on the screen stays so in the finished picture, wherever it
//! ends up in it, and what was drawn on it does not shine.

use jie_core::editor::{Editor, Shot};
use jie_core::geom::pt;
use jie_core::image::Image;
use jie_core::input::{Button, Input, Key, Mods};
use jie_core::look::{Dress, Look};
use jie_core::text::Fonts;
use std::rc::Rc;
use std::sync::Arc;

const DARK: u32 = 0xFF00_0000;
const LAMP: u32 = 0xFF50_5050;

/// A screen with a lamp at (400, 300), 100 wide and high, and an area chosen on it.
fn screen() -> Editor {
    chosen((300, 200), (900, 600))
}

fn chosen(a: (i32, i32), b: (i32, i32)) -> Editor {
    let (mut pic, mut glow) = (Image::filled(1400, 900, 0xFF30_6090), Image::filled(1400, 900, DARK));
    pic.blit(&Image::filled(100, 100, 0xFFFF_FFFF), 400, 300);
    glow.blit(&Image::filled(100, 100, LAMP), 400, 300);
    let mut s = Shot::new(pic, pt(0, 0), 1.0);
    s.glow = Some(Arc::new(glow));
    let mut e = Editor::new(vec![s], Vec::new(), pt(0, 0), Rc::new(Fonts::new([])), Default::default());
    drag(&mut e, a, b);
    e
}

fn drag(e: &mut Editor, a: (i32, i32), b: (i32, i32)) {
    let m = Mods::default();
    e.input(Input::Down { at: pt(a.0, a.1), button: Button::Left, clicks: 1, mods: m });
    e.input(Input::Move(pt((a.0 + b.0) / 2, (a.1 + b.1) / 2), m));
    e.input(Input::Move(pt(b.0, b.1), m));
    e.input(Input::Up { at: pt(b.0, b.1), button: Button::Left, mods: m });
}

fn lit(g: &Image) -> usize {
    g.px.iter().filter(|p| **p == LAMP).count()
}

#[test]
fn the_lamp_is_where_it_was() {
    let e = screen();
    let (pic, r) = (e.render(), e.selection());
    let g = e.glow(r, &pic).unwrap();
    assert_eq!((g.w, g.h), (pic.w, pic.h));
    assert_eq!(lit(&g), 10_000);
    assert_eq!((g.get(100, 100), g.get(199, 199), g.get(99, 99), g.get(200, 200)), (LAMP, LAMP, DARK, DARK));
}

#[test]
fn it_moves_with_the_look_around_it() {
    let mut e = screen();
    e.look = Look { dress: Dress::Back, pad: 40, ..Look::default() };
    let (pic, r) = (e.render(), e.selection());
    assert_eq!(pic.w, r.w + 80);
    let g = e.glow(r, &pic).unwrap();
    assert_eq!(lit(&g), 10_000);
    assert_eq!((g.get(140, 140), g.get(139, 139)), (LAMP, DARK));
}

#[test]
fn what_is_drawn_on_it_does_not_shine() {
    let mut e = screen();
    // A filled box over the lower half.
    e.input(Input::Key(Key::Char('1'), Mods::default()));
    drag(&mut e, (380, 350), (520, 420));
    let (pic, r) = (e.render(), e.selection());
    let g = e.glow(r, &pic).unwrap();
    let n = lit(&g);
    assert!(n < 10_000 && n > 4_000, "{n}");
    for (p, q) in g.px.iter().zip(&pic.px) {
        assert!(*p == DARK || *q == 0xFFFF_FFFF);
    }
}

#[test]
fn a_screen_without_lamps_says_nothing() {
    let e = chosen((1000, 700), (1300, 880));
    let (pic, r) = (e.render(), e.selection());
    assert!(e.glow(r, &pic).is_none(), "{r:?}");
}
