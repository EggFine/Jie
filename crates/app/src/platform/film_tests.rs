//! Whether what the system's encoders write comes back from its decoders as it was: in the
//! right colours, in order and at the right time.

use super::Lent;
use jie_film::cut::Rate;
use jie_film::make::Kit;
use jie_film::mp4::Sample;
use jie_film::take::RATE;

/// Flat colours that change from picture to picture, and a sharp edge that moves.
fn scene(w: usize, h: usize, t: usize) -> Vec<u32> {
    let back = [0xFF20_40E0u32, 0xFFE0_4020, 0xFF20_A040, 0xFF80_8080][t / 5 % 4];
    (0..w * h).map(|i| if i % w < 20 + t * 4 && i / w > h / 2 { 0xFFFF_FFFF } else { back }).collect()
}

pub fn pictures(hevc: bool) {
    let (w, h) = (322, 182);
    for rate in [Rate::Good, Rate::Bits(400_000)] {
        let mut p = match Lent.pack((w, h), 30, hevc, rate) {
            Ok(p) => p,
            // Not every machine has an encoder for it.
            Err(e) if hevc => return println!("no HEVC: {e}"),
            Err(e) => panic!("{e}"),
        };
        let mut kept = Vec::new();
        for t in 0..30 {
            p.pack(&scene(w, h, t), t as u64 * 3000, &mut kept).unwrap();
        }
        p.rest(&mut kept).unwrap();
        assert_eq!(kept.iter().map(|k| k.at).collect::<Vec<_>>(), (0..30).map(|t| t * 3000).collect::<Vec<_>>());
        assert!(kept[0].key);
        let track = p.track().unwrap();
        assert_eq!(track.size, (w as u32, h as u32));
        let bytes: usize = kept.iter().map(|k| k.data.len()).sum();
        println!("{rate:?}: {bytes} bytes, keys {:?}", (0..30).filter(|t| kept[*t].key).collect::<Vec<_>>());
        let mut s = match Lent.show(&track) {
            Ok(s) => s,
            Err(e) if hevc => return println!("HEVC cannot be read: {e}"),
            Err(e) => panic!("{e}"),
        };
        let mut shown = Vec::new();
        for k in &kept {
            s.show(k.at, &k.data, &mut shown).unwrap();
        }
        s.rest(&mut shown).unwrap();
        assert_eq!(shown.iter().map(|k| k.0).collect::<Vec<_>>(), (0..30).map(|t| t * 3000).collect::<Vec<_>>());
        let mut worst = 0.0f64;
        for (t, (_, px)) in shown.iter().enumerate() {
            let want = scene(w, h, t);
            assert_eq!(px.len(), want.len());
            let far = |a: u32, b: u32| (0..3).map(|i| ((a >> (i * 8) & 255) as f64 - (b >> (i * 8) & 255) as f64).abs()).sum::<f64>() / 3.0;
            let off = px.iter().zip(&want).map(|(a, b)| far(*a, *b)).sum::<f64>() / want.len() as f64;
            if off > worst {
                worst = off;
                println!("picture {t}: {off:.2} off, {:08x} for {:08x}", px[w * 5 + 200], want[w * 5 + 200]);
            }
        }
        assert!(worst < if rate == Rate::Good { 3.0 } else { 12.0 }, "{worst}");
    }
}

/// A beep has to come back where it was.
pub fn sound() {
    let mut p = Lent.press().unwrap();
    let n = p.block();
    let at = |i: usize| if (20_000..30_000).contains(&i) { ((i as f32 * 0.07).sin() * 9000.0) as i16 } else { 0 };
    let (mut parts, blocks) = (Vec::new(), RATE as usize / n + 1);
    for b in 0..blocks + p.early() {
        p.put(&(b * n..(b + 1) * n).flat_map(|i| [at(i), at(i) / 2]).collect::<Vec<_>>(), &mut parts).unwrap();
    }
    p.rest(&mut parts).unwrap();
    println!("{} blocks gave {} packets, {} of them early", blocks, parts.len(), p.early());
    let parts: Vec<_> = parts.into_iter().skip(p.early()).collect();
    assert!(parts.len() >= blocks);
    if let Some(d) = std::env::var_os("JIE_OUT") {
        let file = std::fs::File::create(std::path::Path::new(&d).join("beep.m4a")).unwrap();
        let mut film = jie_film::mp4::Writer::new(file, vec![p.track().unwrap()], false).unwrap();
        for (i, d) in parts.iter().enumerate() {
            film.push(Sample { track: 0, at: (i * n) as u64, key: true, data: d.clone() }).unwrap();
        }
        film.finish().unwrap();
    }
    let mut s = Lent.play(&p.track().unwrap()).unwrap();
    let mut out = Vec::new();
    for d in &parts {
        s.play(d, &mut out).unwrap();
    }
    s.rest(&mut out).unwrap();
    println!("{} packets gave {} moments", parts.len(), out.len() / 2);
    let left: Vec<i32> = out.chunks(2).map(|c| c[0] as i32).collect();
    let (from, to) = (left.iter().position(|v| v.abs() > 4000).unwrap(), left.iter().rposition(|v| v.abs() > 4000).unwrap());
    println!("the beep lies from {from} to {to}, and was from 20000 to 30000");
    assert!(from.abs_diff(20_000) < 200 && to.abs_diff(30_000) < 200);
    let loud = |k: usize| out.chunks(2).map(|c| (c[k] as i32).abs()).max().unwrap();
    assert!((loud(0) - 9000).abs() < 900 && (loud(1) - 4500).abs() < 500);
}

#[test]
fn room_on_the_disk() {
    let free = super::room(&std::env::temp_dir()).unwrap();
    assert!(free > 1_000_000, "{free}");
    assert!(super::room(std::path::Path::new("/no/such/folder")).is_none());
}
