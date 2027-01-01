//! Joins numbered frames from a folder: `cargo run -p jie-core --example stitch -- frames out.png`
use jie_core::codec::{Effort, decode_png, encode_png};
use jie_core::stitch::{Step, Stitcher};

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let mut f: Vec<_> = std::fs::read_dir(&a[1]).unwrap().map(|e| e.unwrap().path()).collect();
    f.sort();
    let mut s: Option<Stitcher> = None;
    for p in f {
        let img = decode_png(&std::fs::read(&p).unwrap()).unwrap();
        match &mut s {
            None => s = Some(Stitcher::new(&img)),
            Some(s) => {
                let t = std::time::Instant::now();
                let step = s.push(&img);
                if !matches!(step, Step::Still | Step::Gliding) {
                    println!("{} {step:?} height {} in {:.1} ms", p.file_name().unwrap().display(), s.height(), t.elapsed().as_secs_f64() * 1e3);
                }
            }
        }
    }
    std::fs::write(&a[2], encode_png(&s.unwrap().finish(), Effort::Small).unwrap()).unwrap();
}
