//! Renders the small windows: `cargo run -p jie-core --example panels -- out-dir [scale] [dark] [en]`
use jie_core::canvas::Canvas;
use jie_core::codec::{Effort, encode_png};
use jie_core::config::Config;
use jie_core::geom::pt;
use jie_core::image::Image;
use jie_core::panels::*;
use jie_core::text::Fonts;
use jie_core::ui::Icon;

fn font(query: &str) -> (&'static [u8], u32) {
    let o = std::process::Command::new("fc-match").args(["-f", "%{file}\n%{index}", query]).output().unwrap();
    let s = String::from_utf8(o.stdout).unwrap();
    let (f, i) = s.split_once('\n').unwrap();
    (Vec::leak(std::fs::read(f).unwrap()), i.parse().unwrap())
}

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let scale: f32 = a.get(2).map_or(1.0, |s| s.parse().unwrap());
    jie_core::ui::set_dark(a.iter().any(|s| s == "dark"));
    jie_core::ui::set_english(a.iter().any(|s| s == "en"));
    let f = Fonts::new([font("sans-serif"), font("sans-serif:lang=zh-cn")]);
    let save = |name: &str, (w, h): (i32, i32), paint: &dyn Fn(&mut Canvas)| {
        let mut img = Image::new(w, h);
        paint(&mut Canvas::on(&mut img, pt(0, 0)));
        std::fs::write(format!("{}/{name}.png", a[1]), encode_png(&img, Effort::Small).unwrap()).unwrap();
    };
    let st = Settings {
        scale,
        config: Config { save_copies: true, ..Config::default() },
        folder: "/home/me/图片/截图".into(),
        listening: Some(2),
        hover: None,
        taken: [false, true, false, false, false],
        by_desktop: false,
        note: String::new(),
    };
    save("settings", st.size(), &|c| st.paint(c, &f));
    let sp = ScrollPanel {
        scale,
        preview: Image::filled((120.0 * scale) as i32, (300.0 * scale) as i32, 0xFFCCDDEE),
        height: 4210,
        auto: false,
        lost: false,
        can_auto: true,
        hover: None,
    };
    save("scroll", sp.size(), &|c| sp.paint(c, &f));
    let mut m = Menu::new(scale);
    m.add(Icon::Camera, "截图", "Ctrl+Shift+1", 0);
    m.add(Icon::Scroll, "长截图", "", 1);
    m.add(Icon::Pin, "贴剪贴板", "Ctrl+Shift+2", 2);
    m.add(Icon::Sliders, "设置", "", 3).split = true;
    m.add(Icon::Power, "退出", "", 4);
    m.hover = Some(1);
    save("menu", m.size(&f), &|c| m.paint(c, &f));
    let t = Toast { text: "已复制，也存到了 截图 文件夹".into(), scale, icon: Icon::Check };
    save("toast", t.size(&f), &|c| t.paint(c, &f));
    let l = logo_image(256);
    std::fs::write(format!("{}/logo.png", a[1]), encode_png(&l, Effort::Small).unwrap()).unwrap();
}
