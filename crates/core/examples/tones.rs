//! The backdrops that go with pictures of every colour: `tones OUT.png [PICTURE.png...]`.
use jie_core::canvas::Canvas;
use jie_core::codec::{Effort, decode_png, encode_png};
use jie_core::geom::pt;
use jie_core::image::Image;
use jie_core::look::{Dress, Look, from_oklch};
use jie_core::text::Fonts;

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let mut pics: Vec<Image> =
        a[2..].iter().map(|f| decode_png(&std::fs::read(f).unwrap()).unwrap()).map(|p| p.resized(220, 220 * p.h / p.w)).collect();
    for i in 0..13 {
        let mut p = Image::filled(220, 130, 0xFFFFFFFF);
        let c = if i == 12 { 0xFF606060 } else { from_oklch(0.6, 0.17, i as f32 * 30.0) };
        p.blit(&Image::filled(220, 22, c), 0, 0);
        p.blit(&Image::filled(60, 60, c), 20, 46);
        pics.push(p);
    }
    let look = Look { dress: Dress::Back, ..Look::default() };
    let mut all = Image::filled(5 * 310, (pics.len() as i32 + 4) / 5 * 230, 0xFFFFFFFF);
    for (i, p) in pics.iter().enumerate() {
        let d = look.apply(p, 0.8, None, None, &Fonts::new([]));
        Canvas::on(&mut all, pt(0, 0)).blit(&d, pt(i as i32 % 5 * 310 + 5, i as i32 / 5 * 230 + 5));
    }
    std::fs::write(&a[1], encode_png(&all, Effort::Small).unwrap()).unwrap();
}
