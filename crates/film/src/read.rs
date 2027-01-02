//! Reading the files that `mp4` writes, finished or cut off in the middle.

use crate::Result;
use crate::mp4::{Codec, Track};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};

/// Where a sample lies in the file, and when it is shown.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Place {
    pub at: u64,
    pub long: u64,
    pub size: u32,
    pub key: bool,
    from: u64,
}

pub struct Film {
    file: File,
    pub tracks: Vec<Track>,
    /// For each track. Plain sound comes in larger bits, not moment by moment.
    pub samples: Vec<Vec<Place>>,
}

fn n32(d: &[u8], at: usize) -> u32 {
    d.get(at..at + 4).map_or(0, |b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
}

fn n64(d: &[u8], at: usize) -> u64 {
    (n32(d, at) as u64) << 32 | n32(d, at + 4) as u64
}

/// Boxes that lie side by side: their names and insides.
fn boxes(mut d: &[u8]) -> Vec<([u8; 4], &[u8])> {
    let mut out = Vec::new();
    while d.len() >= 8 {
        let n = n32(d, 0) as usize;
        if n < 8 || n > d.len() {
            break;
        }
        out.push(([d[4], d[5], d[6], d[7]], &d[8..n]));
        d = &d[n..];
    }
    out
}

fn find<'a>(d: &'a [u8], path: &[&[u8; 4]]) -> Option<&'a [u8]> {
    path.iter().try_fold(d, |d, name| boxes(d).into_iter().find(|b| b.0 == **name).map(|b| b.1))
}

impl Film {
    pub fn open(mut file: File) -> Result<Film> {
        let whole = file.seek(SeekFrom::End(0))?;
        let (mut at, mut head, mut pieces) = (0, None, Vec::new());
        while at + 8 <= whole {
            file.seek(SeekFrom::Start(at))?;
            let mut h = [0; 8];
            file.read_exact(&mut h)?;
            let n = n32(&h, 0) as u64;
            if n < 8 {
                break;
            }
            let name = &h[4..8];
            if (name == b"moov" || name == b"moof") && at + n <= whole && n < 1 << 30 {
                let mut d = vec![0; n as usize - 8];
                file.read_exact(&mut d)?;
                if name == b"moov" { head = Some(d) } else { pieces.push((at, d)) }
            }
            at += n;
        }
        let head = head.ok_or("not a film")?;
        let mut film = Film { file, tracks: Vec::new(), samples: Vec::new() };
        for (_, t) in boxes(&head).iter().filter(|b| b.0 == *b"trak") {
            film.track(t).ok_or("a film of an unknown kind")?;
        }
        for (at, d) in &pieces {
            film.piece(*at, d, whole);
        }
        if film.tracks.is_empty() {
            return Err("an empty film".into());
        }
        Ok(film)
    }

    fn track(&mut self, t: &[u8]) -> Option<()> {
        let rate = n32(find(t, &[b"mdia", b"mdhd"])?, 20);
        let table = find(t, &[b"mdia", b"minf", b"stbl"])?;
        let entry = find(table, &[b"stsd"])?;
        let (name, e) = boxes(&entry[8..]).into_iter().next()?;
        let codec = match &name {
            b"avc1" => Codec::H264,
            b"hvc1" => Codec::Hevc,
            b"mp4a" => Codec::Aac,
            b"sowt" => Codec::Pcm,
            b"fLaC" => Codec::Flac,
            k if k.starts_with(b"ap4") || k.starts_with(b"apc") => Codec::ProRes(*k),
            _ => return None,
        };
        let sound = matches!(codec, Codec::Aac | Codec::Pcm | Codec::Flac);
        let two = |at: usize| (n32(e, at) >> 16, n32(e, at) & 0xFFFF);
        let more = e.get(if sound { 28 } else { 78 }..)?;
        let setup = match codec {
            Codec::H264 => find(more, &[b"avcC"])?.to_vec(),
            Codec::Hevc => find(more, &[b"hvcC"])?.to_vec(),
            Codec::Flac => find(more, &[b"dfLa"])?.get(8..)?.to_vec(),
            // Two descriptions inside each other, both of a fixed length.
            Codec::Aac => {
                let d = find(more, &[b"esds"])?;
                d.get(26..26 + *d.get(25)? as usize)?.to_vec()
            }
            _ => Vec::new(),
        };
        let called = find(t, &[b"mdia", b"hdlr"]).and_then(|d| d.get(24..)).unwrap_or_default();
        let name = ["mix", "system", "mic"].into_iter().find(|n| called.windows(n.len()).any(|w| w == n.as_bytes())).unwrap_or("");
        self.tracks.push(Track { codec, setup, rate, size: if sound { (two(16).0, 0) } else { two(24) }, name });
        let mut all = Vec::new();
        // Times, one after the other.
        let d = find(table, &[b"stts"])?;
        let late = find(t, &[b"edts", b"elst"]).filter(|d| n32(d, 4) == 2).map_or(0, |d| n32(d, 8) as u64 * rate as u64 / 1000);
        let sizes = find(table, &[b"stsz"]).unwrap_or_default();
        let plain = codec == Codec::Pcm;
        let mut at = late;
        if !plain {
            for r in 0..n32(d, 4) as usize {
                let long = n32(d, 12 + r * 8) as u64;
                for _ in 0..n32(d, 8 + r * 8) {
                    all.push(Place { at, long, size: n32(sizes, 12 + all.len() * 4), key: true, from: 0 });
                    at += long;
                }
            }
            if let Some(d) = find(table, &[b"stss"]) {
                all.iter_mut().for_each(|p| p.key = false);
                (0..n32(d, 4) as usize).for_each(|k| all[n32(d, 8 + k * 4) as usize - 1].key = true);
            }
        }
        // Places: a run of samples for each chunk.
        let (runs, chunks) = (find(table, &[b"stsc"])?, find(table, &[b"co64"]).unwrap_or_default());
        let (mut k, mut run) = (0, 0);
        for c in 0..n32(chunks, 4) as usize {
            while run + 1 < n32(runs, 4) as usize && n32(runs, 8 + (run + 1) * 12) as usize <= c + 1 {
                run += 1;
            }
            let n = n32(runs, 12 + run * 12);
            let mut from = n64(chunks, 8 + c * 8);
            if plain {
                all.push(Place { at, long: n as u64, size: n * n32(sizes, 4), key: true, from });
                at += n as u64;
                continue;
            }
            for p in all.iter_mut().skip(k).take(n as usize) {
                p.from = from;
                from += p.size as u64;
            }
            k += n as usize;
        }
        self.samples.push(all);
        Some(())
    }

    fn piece(&mut self, at: u64, d: &[u8], whole: u64) {
        for (_, t) in boxes(d).iter().filter(|b| b.0 == *b"traf") {
            let part = |name: &[u8; 4]| find(t, &[name]).unwrap_or_default();
            let (head, run) = (part(b"tfhd"), part(b"trun"));
            let i = (n32(head, 4) as usize).wrapping_sub(1);
            let Some(track) = self.tracks.get(i) else { continue };
            let (mut when, n) = (n64(part(b"tfdt"), 4), n32(run, 4));
            let mut from = at + n32(run, 8) as u64;
            if track.codec == Codec::Pcm {
                let p = Place { at: when, long: n as u64, size: n * track.size.0 * 2, key: true, from };
                self.samples[i].extend((from + p.size as u64 <= whole).then_some(p));
                continue;
            }
            for k in 0..n as usize {
                let (long, size, flags) = (n32(run, 12 + k * 12) as u64, n32(run, 16 + k * 12), n32(run, 20 + k * 12));
                // The last piece may have been cut off.
                if from + size as u64 > whole {
                    break;
                }
                self.samples[i].push(Place { at: when, long, size, key: flags & 0x1_0000 == 0, from });
                when += long;
                from += size as u64;
            }
        }
    }

    pub fn data(&mut self, track: usize, k: usize) -> Result<Vec<u8>> {
        let p = self.samples[track][k];
        let mut d = vec![0; p.size as usize];
        self.file.seek(SeekFrom::Start(p.from))?;
        self.file.read_exact(&mut d)?;
        Ok(d)
    }

    /// The picture that shows at a time.
    pub fn at(&self, track: usize, when: u64) -> usize {
        self.samples[track].partition_point(|p| p.at <= when).saturating_sub(1)
    }

    /// How long a track lasts, in its own ticks.
    pub fn long(&self, track: usize) -> u64 {
        self.samples[track].last().map_or(0, |p| p.at + p.long)
    }
}
