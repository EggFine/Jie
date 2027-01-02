//! Puts a raw H.264 or HEVC stream and plain sound into a file: `mux IN.h264 SOUND.pcm OUT.mp4 [cut]`.
use jie_film::mp4::{Codec, Sample, Track, Writer};
use jie_film::nal;

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let d = std::fs::read(&a[1]).unwrap();
    let hevc = a[1].ends_with("hevc");
    // A picture begins with its first slice.
    let mut pics: Vec<Vec<u8>> = vec![Vec::new()];
    for u in nal::units(&d) {
        let slice = if hevc { u[0] >> 1 & 63 < 32 } else { matches!(u[0] & 31, 1 | 5) };
        let first = slice && u[if hevc { 2 } else { 1 }] & 0x80 != 0;
        let last = pics.last().unwrap();
        let has = nal::units(last).iter().any(|u| if hevc { u[0] >> 1 & 63 < 32 } else { matches!(u[0] & 31, 1 | 5) });
        if has && (first || !slice) {
            pics.push(Vec::new());
        }
        let p = pics.last_mut().unwrap();
        p.extend([0, 0, 1]);
        p.extend(u);
    }
    let setup = if hevc { nal::hevc_setup(&d) } else { nal::avc_setup(&d) }.unwrap();
    let mov = a[3].ends_with("mov");
    let mut tracks = vec![Track { codec: if hevc { Codec::Hevc } else { Codec::H264 }, setup, rate: 90000, size: (320, 180), name: "Picture" }];
    if mov {
        tracks.push(Track { codec: Codec::Pcm, setup: Vec::new(), rate: 48000, size: (2, 0), name: "Sound" });
    }
    let mut w = Writer::new(std::fs::File::create(&a[3]).unwrap(), tracks, mov).unwrap();
    let sound = std::fs::read(&a[2]).unwrap();
    let mut parts = sound.chunks(4 * 1600).enumerate();
    for (i, p) in pics.iter().enumerate() {
        w.push(Sample { track: 0, at: i as u64 * 3000, key: nal::is_key(p, hevc), data: nal::packed(p, hevc) }).unwrap();
        if let Some((k, s)) = parts.next().filter(|_| mov) {
            w.push(Sample { track: 1, at: k as u64 * 1600, key: true, data: s.to_vec() }).unwrap();
        }
    }
    if a.len() > 4 {
        // As if the power went.
        return w.flush().unwrap();
    }
    w.finish().unwrap();
}
