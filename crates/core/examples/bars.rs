//! What is taken for a bar code: `bars FILE.png...`, with every part of a picture tried too.
fn main() {
    for f in std::env::args().skip(1) {
        let img = jie_core::codec::decode_png(&std::fs::read(&f).unwrap()).unwrap();
        for (r, t) in jie_core::bars::read_bars(&img) {
            println!("{f} {r:?} {t}");
        }
    }
}
