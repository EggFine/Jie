//! Runs the small encoder over raw pictures: `enc W H QP IN.bgra OUT.h264 SEEN.yuv`. The last one
//! is what the encoder believes that players show.
use jie_film::h264::{Decoder, Encoder};
use jie_film::nal;
use jie_film::yuv::Planes;
use std::io::{Read, Write};

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let (w, h, qp): (usize, usize, usize) = (a[1].parse().unwrap(), a[2].parse().unwrap(), a[3].parse().unwrap());
    let mut from = std::io::BufReader::with_capacity(1 << 22, std::fs::File::open(&a[4]).unwrap());
    let mut to = std::io::BufWriter::new(std::fs::File::create(&a[5]).unwrap());
    let mut seen = std::io::BufWriter::new(std::fs::File::create(&a[6]).unwrap());
    let mut e = Encoder::new(w, h, qp);
    let mut back = Decoder::new(w, h);
    let mut undone = std::time::Duration::ZERO;
    let mut raw = vec![0u8; w * h * 4];
    let (mut n, mut bytes, mut took) = (0, 0, std::time::Duration::ZERO);
    while from.read_exact(&mut raw).is_ok() {
        let px: Vec<u32> = raw.as_chunks::<4>().0.iter().map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect();
        let t = std::time::Instant::now();
        let mut p = Planes::new(w.next_multiple_of(16), h.next_multiple_of(16));
        p.fill(&px, w, h);
        let (d, _) = e.encode(p, false);
        took += t.elapsed();
        (n, bytes) = (n + 1, bytes + d.len());
        to.write_all(&d).unwrap();
        let t = std::time::Instant::now();
        let again = back.decode(&nal::packed(&d, false)).expect("cannot read it again");
        undone += t.elapsed();
        assert!(again.p == e.seen().p, "picture {n} differs");
        for (i, p) in e.seen().p.iter().enumerate() {
            let (pw, w, h) = if i == 0 { (e.seen().w, w, h) } else { (e.seen().w / 2, w / 2, h / 2) };
            p.chunks_exact(pw).take(h).for_each(|r| seen.write_all(&r[..w]).unwrap());
        }
    }
    eprintln!("read again in {:.2} ms each", undone.as_secs_f64() * 1000.0 / n as f64);
    eprintln!("{n} pictures, {} KB, {:.2} ms each", bytes / 1000, took.as_secs_f64() * 1000.0 / n as f64);
}
