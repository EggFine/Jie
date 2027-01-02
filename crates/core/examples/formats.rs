//! Writes a picture in every format, to check them with other programs:
//! `cargo run --release -p jie-core --example formats -- picture.png out-dir`
use jie_core::codec::decode_png;
use jie_core::formats::FORMATS;

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let img = decode_png(&std::fs::read(&a[1]).unwrap()).unwrap();
    for f in FORMATS.iter().filter(|f| !f.is_borrowed()) {
        let t = std::time::Instant::now();
        let d = f.encode(&img, 1.0).unwrap();
        println!("{}: {} bytes, {:.0} ms", f.ext(), d.len(), t.elapsed().as_secs_f64() * 1000.0);
        std::fs::write(format!("{}/out.{}", a[2], f.ext()), d).unwrap();
    }
}
