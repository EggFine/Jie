//! Plain sound into a film without pictures: `snd IN.s16 OUT.mp4`, then read again and compared.
use jie_film::mp4::{Codec, Sample, Track, Writer};
use jie_film::{flac, read::Film};

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let s: Vec<i16> = std::fs::read(&a[1]).unwrap().as_chunks::<2>().0.iter().map(|b| i16::from_le_bytes(*b)).collect();
    let track = Track { codec: Codec::Flac, setup: flac::setup(48000), rate: 48000, size: (2, 0), name: "Sound" };
    let mut w = Writer::new(std::fs::File::create(&a[2]).unwrap(), vec![track], false).unwrap();
    for (i, b) in s.chunks(flac::BLOCK * 2).enumerate() {
        w.push(Sample { track: 0, at: (i * flac::BLOCK) as u64, key: true, data: flac::encode(b, 48000, i as u32) }).unwrap();
    }
    if a.len() > 3 {
        w.flush().unwrap()
    } else {
        drop(w.finish().unwrap())
    }
    let mut f = Film::open(std::fs::File::open(&a[2]).unwrap()).unwrap();
    let back: Vec<i16> = (0..f.samples[0].len()).flat_map(|k| flac::decode(&f.data(0, k).unwrap()).unwrap()).collect();
    println!("{:?} {} parts, same: {}", f.tracks, f.samples[0].len(), back == s);
}
