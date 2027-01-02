//! Renders the overlay without a window system, to look at it:
//! `cargo run -p jie-core --example shots -- desktop.png out-dir [scale] [dark]`
use jie_core::canvas::Canvas;
use jie_core::codec::{Effort, decode_png, encode_png};
use jie_core::editor::{Cmd, Editor, Reading, Shot, Tool};
use jie_core::geom::{pt, rect};
use jie_core::image::Image;
use jie_core::input::*;
use jie_core::look::{Dress, Ground};
use jie_core::text::Fonts;
use jie_core::ui::Lang;
use jie_core::words::{Page, Row};
use std::rc::Rc;

fn font(query: &str) -> (&'static [u8], u32) {
    let o = std::process::Command::new("fc-match").args(["-f", "%{file}\n%{index}", query]).output().unwrap();
    let s = String::from_utf8(o.stdout).unwrap();
    let (f, i) = s.split_once('\n').unwrap();
    (Vec::leak(std::fs::read(f).unwrap()), i.parse().unwrap())
}

struct Stage {
    e: Editor,
    screen: Image,
    out: String,
}

impl Stage {
    fn go(&mut self, i: Input) -> Option<Action> {
        let a = self.e.input(i);
        self.flush();
        a
    }
    fn flush(&mut self) {
        for r in self.e.take_damage() {
            let mut c = Canvas::on(&mut self.screen, pt(0, 0));
            c.clip = r;
            self.e.paint(&mut c);
        }
    }
    fn drag(&mut self, a: (i32, i32), b: (i32, i32)) {
        let m = Mods::default();
        self.go(Input::Move(pt(a.0, a.1), m));
        self.go(Input::Down { at: pt(a.0, a.1), button: Button::Left, clicks: 1, mods: m });
        for i in 1..=12 {
            let t = i as f32 / 12.0;
            let wob = ((i as f32 * 1.1).sin() * 6.0) as i32;
            let _ = wob;
            self.go(Input::Move(pt(a.0 + ((b.0 - a.0) as f32 * t) as i32, a.1 + ((b.1 - a.1) as f32 * t) as i32), m));
        }
        self.go(Input::Up { at: pt(b.0, b.1), button: Button::Left, mods: m });
    }
    fn click(&mut self, p: (i32, i32)) {
        self.drag(p, p);
    }
    fn tool(&mut self, t: Tool) {
        self.e.run(Cmd::Tool(t));
    }
    /// Save the screen as built from partial repaints, and check it against a full one.
    fn save(&mut self, name: &str) {
        self.flush();
        let mut full = Image::new(self.screen.w, self.screen.h);
        self.e.paint(&mut Canvas::on(&mut full, pt(0, 0)));
        let bad = full.px.iter().zip(&self.screen.px).filter(|(a, b)| a != b).count();
        if bad > 0 {
            let i = full.px.iter().zip(&self.screen.px).position(|(a, b)| a != b).unwrap() as i32;
            println!("{name}: {bad} stale pixels, first at {},{}", i % full.w, i / full.w);
        }
        std::fs::write(format!("{}/{name}.png", self.out), encode_png(&self.screen, Effort::Instant).unwrap()).unwrap();
    }
}

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let img = decode_png(&std::fs::read(&a[1]).unwrap()).unwrap();
    let k: f32 = a.get(3).map_or(1.0, |s| s.parse().unwrap());
    jie_core::ui::set_taste(jie_core::ui::Taste { dark: a.get(4).is_some_and(|s| s == "dark"), ..Default::default() });
    jie_core::ui::set_lang(a.get(5).and_then(|s| Lang::read(s)).unwrap_or(Lang::Zh));
    let fonts = Rc::new(Fonts::new([font("sans-serif"), font("sans-serif:lang=zh-cn"), font("emoji")]));
    let (w, h) = (img.w, img.h);
    let shot = Shot::new(img, pt(0, 0), k);
    shot.find_edges_now();
    let e = Editor::new(vec![shot], vec![], pt(w / 2, h / 2), fonts, Prefs::default());
    let mut s = Stage { e, screen: Image::new(w, h), out: a[2].clone() };
    let m = Mods::default();
    let p = |x: f32, y: f32| ((w as f32 * x) as i32, (h as f32 * y) as i32);

    s.go(Input::Move(pt(p(0.3, 0.4).0, p(0.3, 0.4).1), m));
    s.save("1-hover");
    s.go(Input::Key(Key::F(1), m));
    s.save("2-help");
    s.go(Input::Key(Key::F(1), m));
    s.drag(p(0.12, 0.14), p(0.72, 0.72));
    s.save("3-selected");
    s.tool(Tool::Rect);
    s.drag(p(0.15, 0.2), p(0.3, 0.3));
    s.save("4-rect");
    s.tool(Tool::Arrow);
    s.drag(p(0.45, 0.5), p(0.31, 0.31));
    s.tool(Tool::Ellipse);
    s.e.run(Cmd::Color(0xFF1E88FF));
    s.drag(p(0.5, 0.2), p(0.65, 0.35));
    s.tool(Tool::Number);
    s.e.run(Cmd::Color(0xFFEF3340));
    s.click(p(0.16, 0.45));
    s.drag(p(0.16, 0.52), p(0.22, 0.56));
    s.click(p(0.16, 0.6));
    s.tool(Tool::Marker);
    s.e.run(Cmd::Color(0xFFFFC917));
    s.drag(p(0.5, 0.45), p(0.68, 0.45));
    s.tool(Tool::Hide);
    s.drag(p(0.5, 0.52), p(0.68, 0.58));
    s.e.run(Cmd::How(jie_core::annot::Hide::Blur));
    s.save("5-hide");
    s.e.run(Cmd::Color(0xFFEF3340));
    s.tool(Tool::Text);
    s.click(p(0.34, 0.6));
    for t in ["这里要改 ", "fix it", " 🎉"] {
        s.go(Input::Text(t.into()));
    }
    s.go(Input::Preedit("xiang su".into(), 8));
    s.save("6-typing");
    s.go(Input::Preedit(String::new(), 0));
    s.go(Input::Key(Key::Esc, m));
    for (i, look) in [jie_core::annot::TextLook::Outlined, jie_core::annot::TextLook::Filled].into_iter().enumerate() {
        s.e.run(Cmd::Text(look));
        s.click(p(0.34, 0.64 + i as f32 * 0.04));
        s.go(Input::Text("描边 and 底色 Ag".into()));
        s.go(Input::Key(Key::Esc, m));
    }
    s.tool(Tool::Pen);
    s.go(Input::Move(pt(p(0.3, 0.45).0, p(0.3, 0.45).1), m));
    s.go(Input::Down { at: pt(p(0.3, 0.45).0, p(0.3, 0.45).1), button: Button::Left, clicks: 1, mods: m });
    for i in 0..60 {
        let t = i as f32 / 60.0;
        let q = p(0.3 + 0.12 * t, 0.45 + 0.03 * (t * 14.0).sin());
        s.go(Input::Move(pt(q.0, q.1), m));
    }
    s.go(Input::Up { at: pt(p(0.42, 0.45).0, p(0.42, 0.45).1), button: Button::Left, mods: m });
    s.e.run(Cmd::Tool(Tool::Pen));
    s.save("7-all");
    s.e.run(Cmd::Tool(Tool::Glass));
    s.drag(p(0.16, 0.2), p(0.22, 0.25));
    s.e.run(Cmd::Line(1));
    s.tool(Tool::Arrow);
    s.e.run(Cmd::Line(1));
    s.drag(p(0.6, 0.66), p(0.42, 0.55));
    s.save("7b-glass");
    s.e.run(Cmd::Tool(Tool::Arrow));
    s.e.run(Cmd::Looks);
    for (i, d) in [Dress::Clear, Dress::Back].into_iter().enumerate() {
        s.e.run(Cmd::Dress(d));
        s.go(Input::Move(pt(5, 5), m));
        s.save(&format!("8-look{i}"));
        std::fs::write(format!("{}/9-result{i}.png", s.out), encode_png(&s.e.render(), Effort::Small).unwrap()).unwrap();
    }
    s.e.look.caption = "截图 by EggFine".into();
    s.e.run(Cmd::Ratio);
    s.e.run(Cmd::Ratio);
    s.e.run(Cmd::Ground(Ground::Blend(2)));
    s.save("8-look2");
    std::fs::write(format!("{}/9-result2.png", s.out), encode_png(&s.e.render(), Effort::Small).unwrap()).unwrap();
    s.e.run(Cmd::Dress(Dress::Plain));
    s.e.run(Cmd::Looks);
    let r = s.e.selection();
    let rows = vec![
        Row::word(rect(r.x + 20, r.y + 20, 200, 22), "第一行识别出来的文字"),
        Row::word(rect(r.x + 20, r.y + 50, 460, 22), "The second recognised line is a good deal longer than the card"),
        Row::word(rect(r.x + 20, r.y + 76, 160, 22), "and goes on here."),
    ];
    s.e.show_reading(Reading::new(Page::new(rows), vec![(rect(r.x + 500, r.y + 120, 90, 90), "https://example.com/some/page".into())]));
    s.drag((r.x + 90, r.y + 30), (r.x + 200, r.y + 60));
    s.save("10-reading");
    s.go(Input::Key(Key::Esc, m));
    s.go(Input::Key(Key::Esc, m));
    // A second area, and the ruler.
    let sh = Mods { shift: true, ..m };
    for i in [
        Input::Down { at: pt(p(0.76, 0.1).0, p(0.76, 0.1).1), button: Button::Left, clicks: 1, mods: sh },
        Input::Move(pt(p(0.9, 0.3).0, p(0.9, 0.3).1), sh),
        Input::Up { at: pt(p(0.9, 0.3).0, p(0.9, 0.3).1), button: Button::Left, mods: sh },
    ] {
        s.go(i);
    }
    s.save("11-areas");
    std::fs::write(format!("{}/11-result.png", s.out), encode_png(&s.e.render(), Effort::Small).unwrap()).unwrap();
    s.go(Input::Key(Key::Char('m'), m));
    s.go(Input::Move(pt(p(0.5, 0.3).0, p(0.5, 0.3).1), m));
    s.save("12-ruler");
}
