//! Paints every page of the small windows, to look at them without a desktop:
//! `cargo run -p jie-core --example windows -- font.ttc out-dir [dark]`
use jie_core::canvas::Canvas;
use jie_core::codec::{Effort, encode_png};
use jie_core::config::Config;
use jie_core::gallery::Gallery;
use jie_core::geom::{pt, rect};
use jie_core::image::Image;
use jie_core::input::{Input, Mods};
use jie_core::look::{Dress, Look};
use jie_core::settings::{Page, Settings};
use jie_core::shelf::{Info, small};
use jie_core::text::Fonts;

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let font: &'static [u8] = Box::leak(std::fs::read(&a[1]).unwrap().into_boxed_slice());
    let fonts = Fonts::new([(font, 0)]);
    jie_core::ui::set_taste(jie_core::ui::Taste { dark: a.len() > 3, ..Default::default() });
    for (i, p) in [Page::Welcome, Page::Keys, Page::Shot, Page::Look, Page::Save, Page::History, Page::General].into_iter().enumerate() {
        let mut c = Config { look: Look { dress: Dress::Back, caption: "Jie 截的图".into(), ..Look::default() }, ..Config::default() };
        c.looks = vec![("给 PPT 用".into(), c.look.clone()), ("发朋友圈".into(), Look::default())];
        let mut s = Settings::new(1.5, c, p);
        s.folder = "/home/eggfine/图片/Jie".into();
        s.stored = (132, 210 << 20);
        s.taken[3] = true;
        s.locked = true;
        let (w, h) = s.size();
        let mut img = Image::new(w, h);
        s.paint(&mut Canvas::on(&mut img, pt(0, 0)), &fonts);
        std::fs::write(format!("{}/w{i}.png", a[2]), encode_png(&img, Effort::Instant).unwrap()).unwrap();
    }
    // A page of the history, filled with cuts from one picture.
    let Ok(d) = std::fs::read("/tmp/page.png") else { return };
    let page = jie_core::codec::decode_png(&d).unwrap();
    let cuts = [rect(0, 0, 1600, 900), rect(300, 60, 700, 400), rect(200, 0, 260, 900), rect(0, 860, 1600, 40), rect(600, 200, 300, 200)];
    let apps = ["Google Chrome", "微信", "", "Visual Studio Code"];
    let mut all = Vec::new();
    let mut pics = Vec::new();
    for i in 0..30usize {
        let r = cuts[i * 7 % 5];
        let title = ["账单明细", "main.rs 改到一半的那个窗口，名字很长很长很长", ""][i % 3];
        let info = Info { id: i as u64, w: r.w, h: r.h, app: apps[i * i % 4].into(), title: title.into(), ..Info::default() };
        pics.push((i as u64, Some(small(&page.crop(r)))));
        all.push((
            info,
            ["今天", "昨天", "2026 年 12 月 28 日"][(i + 1).ilog2().saturating_sub(1).min(2) as usize].to_string(),
            format!("14:{:02}", 59 - i),
        ));
    }
    let mut g = Gallery::new(1.5, (1380, 930), all);
    g.can_share = true;
    g.small.extend(pics);
    for p in [pt(500, 300), pt(470, 345)] {
        g.input(&Input::Move(p, Mods::default()), &fonts);
    }
    let mut img = Image::new(1380, 930);
    g.paint(&mut Canvas::on(&mut img, pt(0, 0)), &fonts);
    std::fs::write(format!("{}/gallery.png", a[2]), encode_png(&img, Effort::Instant).unwrap()).unwrap();
}
