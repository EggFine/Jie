//! MP4 and MOV files. While recording, every second or so goes in as a piece that can be
//! played by itself, so a crash loses no more than the last of them. At the end one table of
//! everything is added and the pieces' own tables are crossed out, which takes no copying
//! and leaves an ordinary file.

use crate::Result;
use std::io::{Seek, SeekFrom, Write};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Codec {
    H264,
    Hevc,
    /// ProRes, by the four letters of its kind.
    ProRes([u8; 4]),
    Aac,
    /// Plain samples, 16 bits, low byte first.
    Pcm,
    Opus,
    /// Sound kept whole, at about half the size.
    Flac,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Track {
    pub codec: Codec,
    /// What a player has to know before the first sample: the parameter sets in the form of
    /// the codec's own box, or the two bytes that describe AAC.
    pub setup: Vec<u8>,
    /// Ticks in a second; for sound, samples in a second.
    pub rate: u32,
    /// Width and height, or the number of channels.
    pub size: (u32, u32),
    /// Name shown by players that let one choose.
    pub name: &'static str,
}

impl Track {
    fn is_sound(&self) -> bool {
        matches!(self.codec, Codec::Aac | Codec::Pcm | Codec::Opus | Codec::Flac)
    }
}

/// One encoded picture, or a bit of sound.
#[derive(Clone, Debug)]
pub struct Sample {
    pub track: usize,
    /// When it is shown, in the ticks of its track.
    pub at: u64,
    /// Everything can start here.
    pub key: bool,
    pub data: Vec<u8>,
}

#[derive(Clone, Copy)]
struct Seen {
    at: u64,
    size: u32,
    key: bool,
    place: u64,
}

pub struct Writer<W: Write + Seek> {
    to: W,
    mov: bool,
    tracks: Vec<Track>,
    seen: Vec<Vec<Seen>>,
    /// Waiting to go out together.
    piece: Vec<Sample>,
    number: u32,
    at: u64,
    /// Where tables stand that the last one replaces.
    crossed: Vec<u64>,
}

/// A box: its size, its name, and what is inside.
fn bx(out: &mut Vec<u8>, name: &[u8; 4], inside: &mut dyn FnMut(&mut Vec<u8>)) {
    let at = out.len();
    out.extend([0; 4]);
    out.extend(name);
    inside(out);
    let n = (out.len() - at) as u32;
    out[at..at + 4].copy_from_slice(&n.to_be_bytes());
}

/// A box that begins with a version and flags.
fn full(out: &mut Vec<u8>, name: &[u8; 4], flags: u32, inside: &mut dyn FnMut(&mut Vec<u8>)) {
    bx(out, name, &mut |o| {
        o.extend(flags.to_be_bytes());
        inside(o);
    });
}

fn u16s(o: &mut Vec<u8>, v: &[u16]) {
    v.iter().for_each(|n| o.extend(n.to_be_bytes()));
}

fn u32s(o: &mut Vec<u8>, v: &[u32]) {
    v.iter().for_each(|n| o.extend(n.to_be_bytes()));
}

const MATRIX: [u32; 9] = [0x10000, 0, 0, 0, 0x10000, 0, 0, 0, 0x4000_0000];
/// Ticks of the whole film in a second.
const CLOCK: u32 = 1000;

impl<W: Write + Seek> Writer<W> {
    pub fn new(mut to: W, tracks: Vec<Track>, mov: bool) -> Result<Writer<W>> {
        let mut o = Vec::new();
        bx(&mut o, b"ftyp", &mut |o| {
            o.extend(if mov { b"qt  " } else { b"isom" });
            u32s(o, &[0x200]);
            let also: &[&[u8; 4]] = if mov { &[b"qt  "] } else { &[b"isom", b"iso6", b"mp42"] };
            also.iter().for_each(|k| o.extend(*k));
        });
        let crossed = vec![o.len() as u64];
        let seen = vec![Vec::new(); tracks.len()];
        let w = Writer { to, mov, tracks, seen, piece: Vec::new(), number: 0, at: 0, crossed };
        w.moov(&mut o, true);
        to = w.to;
        to.write_all(&o)?;
        to.flush()?;
        Ok(Writer { to, at: o.len() as u64, ..w })
    }

    /// Samples of a track come in the order they are decoded, which here is also the order
    /// they are shown.
    pub fn push(&mut self, s: Sample) -> Result<()> {
        // A piece begins with a picture that needs no other.
        let long = self.piece.iter().find(|p| p.track == s.track).is_some_and(|p| s.at > p.at + self.tracks[s.track].rate as u64);
        let first = s.key && !self.tracks[s.track].is_sound() || self.tracks.iter().all(Track::is_sound);
        if long && (first || self.piece.len() > 600) {
            self.flush()?;
        }
        self.piece.push(s);
        Ok(())
    }

    /// Put out what is waiting, as a piece that plays by itself.
    pub fn flush(&mut self) -> Result<()> {
        let all = std::mem::take(&mut self.piece);
        if all.is_empty() {
            return Ok(());
        }
        self.number += 1;
        let mut head = Vec::new();
        // Where in the piece each track's data begins is known once the head is as long as
        // it gets; the place for it has a fixed size.
        let mut holes = Vec::new();
        let (number, tracks) = (self.number, &self.tracks);
        bx(&mut head, b"moof", &mut |o| {
            full(o, b"mfhd", 0, &mut |o| u32s(o, &[number]));
            for (i, t) in tracks.iter().enumerate() {
                let mine: Vec<&Sample> = all.iter().filter(|s| s.track == i).collect();
                let Some(first) = mine.first() else { continue };
                bx(o, b"traf", &mut |o| {
                    // Counted from the start of the piece. Every moment of plain sound is a
                    // sample, and all of them are alike.
                    let plain = t.codec == Codec::Pcm;
                    full(o, b"tfhd", if plain { 0x20018 } else { 0x20000 }, &mut |o| {
                        u32s(o, &[i as u32 + 1]);
                        if plain {
                            u32s(o, &[1, t.size.0 * 2]);
                        }
                    });
                    full(o, b"tfdt", 0x0100_0000, &mut |o| o.extend(first.at.to_be_bytes()));
                    if plain {
                        let n = mine.iter().map(|s| s.data.len() as u32).sum::<u32>() / (t.size.0 * 2);
                        full(o, b"trun", 1, &mut |o| {
                            u32s(o, &[n]);
                            holes.push((o.len(), i));
                            u32s(o, &[0]);
                        });
                        return;
                    }
                    full(o, b"trun", 0x701, &mut |o| {
                        u32s(o, &[mine.len() as u32]);
                        holes.push((o.len(), i));
                        u32s(o, &[0]);
                        for (k, s) in mine.iter().enumerate() {
                            let long = mine.get(k + 1).map_or_else(|| last_step(&mine, t), |n| n.at - s.at);
                            let flags = if s.key { 0x0200_0000 } else { 0x0101_0000 };
                            u32s(o, &[long as u32, s.data.len() as u32, flags]);
                        }
                    });
                });
            }
        });
        let mut body = Vec::new();
        for (hole, i) in holes {
            let at = (head.len() + 8 + body.len()) as u32;
            head[hole..hole + 4].copy_from_slice(&at.to_be_bytes());
            for s in all.iter().filter(|s| s.track == i) {
                let place = self.at + (head.len() + 8 + body.len()) as u64;
                self.seen[i].push(Seen { at: s.at, size: s.data.len() as u32, key: s.key, place });
                body.extend_from_slice(&s.data);
            }
        }
        self.crossed.push(self.at);
        u32s(&mut head, &[body.len() as u32 + 8]);
        head.extend(b"mdat");
        self.to.write_all(&head)?;
        self.to.write_all(&body)?;
        self.to.flush()?;
        self.at += (head.len() + body.len()) as u64;
        Ok(())
    }

    /// The table of everything. Without it the file would play too, but few programs could
    /// jump around in it.
    pub fn finish(mut self) -> Result<W> {
        self.flush()?;
        let mut o = Vec::new();
        self.moov(&mut o, false);
        self.to.write_all(&o)?;
        self.to.flush()?;
        // Only now that it is there do the others go.
        for at in std::mem::take(&mut self.crossed) {
            self.to.seek(SeekFrom::Start(at + 4))?;
            self.to.write_all(b"free")?;
        }
        self.to.flush()?;
        Ok(self.to)
    }

    fn moov(&self, o: &mut Vec<u8>, pieces: bool) {
        let long = |i: usize| -> u64 {
            let (s, t) = (&self.seen[i], &self.tracks[i]);
            s.last().map_or(0, |l| l.at + step(s, t))
        };
        let clock = |i: usize| (long(i) * CLOCK as u64).div_ceil(self.tracks[i].rate as u64) as u32;
        let whole = if pieces { 0 } else { (0..self.tracks.len()).map(clock).max().unwrap_or(0) };
        bx(o, b"moov", &mut |o| {
            full(o, b"mvhd", 0, &mut |o| {
                u32s(o, &[0, 0, CLOCK, whole, 0x10000, 0x0100_0000, 0, 0]);
                u32s(o, &MATRIX);
                u32s(o, &[0, 0, 0, 0, 0, 0, self.tracks.len() as u32 + 1]);
            });
            for (i, t) in self.tracks.iter().enumerate() {
                let sound = t.is_sound();
                bx(o, b"trak", &mut |o| {
                    // Of several sound tracks the first one plays.
                    let on = !sound || self.tracks[..i].iter().all(|t| !t.is_sound());
                    full(o, b"tkhd", if on { 7 } else { 6 }, &mut |o| {
                        u32s(o, &[0, 0, i as u32 + 1, 0, if pieces { 0 } else { clock(i) }, 0, 0]);
                        u16s(o, &[0, sound as u16, if sound { 0x100 } else { 0 }, 0]);
                        u32s(o, &MATRIX);
                        u32s(o, &if sound { [0, 0] } else { [t.size.0 << 16, t.size.1 << 16] });
                    });
                    self.start_late(o, i, pieces);
                    bx(o, b"mdia", &mut |o| {
                        full(o, b"mdhd", 0x0100_0000, &mut |o| {
                            o.extend([0; 16]);
                            u32s(o, &[t.rate]);
                            o.extend(if pieces { 0 } else { long(i) }.to_be_bytes());
                            // No language.
                            u16s(o, &[0x55C4, 0]);
                        });
                        full(o, b"hdlr", 0, &mut |o| {
                            o.extend(if self.mov { b"mhlr" } else { &[0; 4] });
                            o.extend(if sound { b"soun" } else { b"vide" });
                            o.extend([0; 12]);
                            if self.mov {
                                o.push(t.name.len() as u8);
                                o.extend(t.name.as_bytes());
                            } else {
                                o.extend(t.name.as_bytes());
                                o.push(0);
                            }
                        });
                        bx(o, b"minf", &mut |o| {
                            if sound {
                                full(o, b"smhd", 0, &mut |o| u32s(o, &[0]));
                            } else {
                                full(o, b"vmhd", 1, &mut |o| u32s(o, &[0, 0]));
                            }
                            if self.mov {
                                full(o, b"hdlr", 0, &mut |o| {
                                    o.extend(b"dhlrurl ");
                                    o.extend([0; 13]);
                                });
                            }
                            bx(o, b"dinf", &mut |o| {
                                full(o, b"dref", 0, &mut |o| {
                                    u32s(o, &[1]);
                                    full(o, b"url ", 1, &mut |_| {});
                                })
                            });
                            bx(o, b"stbl", &mut |o| self.table(o, i, pieces));
                        });
                    });
                });
            }
            if pieces {
                bx(o, b"mvex", &mut |o| {
                    for i in 0..self.tracks.len() {
                        full(o, b"trex", 0, &mut |o| u32s(o, &[i as u32 + 1, 1, 0, 0, 0]));
                    }
                });
            }
        });
    }

    /// Sound may begin a little after the picture, or the other way round.
    fn start_late(&self, o: &mut Vec<u8>, i: usize, pieces: bool) {
        let Some(first) = self.seen[i].first().filter(|s| s.at > 0 && !pieces) else { return };
        let late = (first.at * CLOCK as u64 / self.tracks[i].rate as u64) as u32;
        let s = &self.seen[i];
        let long = (s.last().map_or(0, |l| l.at + step(s, &self.tracks[i]) - first.at) * CLOCK as u64 / self.tracks[i].rate as u64) as u32;
        bx(o, b"edts", &mut |o| full(o, b"elst", 0, &mut |o| u32s(o, &[2, late, u32::MAX, 0x10000, long, 0, 0x10000])));
    }

    fn table(&self, o: &mut Vec<u8>, i: usize, pieces: bool) {
        let (t, seen) = (&self.tracks[i], if pieces { &[][..] } else { &self.seen[i][..] });
        full(o, b"stsd", 0, &mut |o| {
            u32s(o, &[1]);
            self.entry(o, t);
        });
        if t.codec == Codec::Pcm {
            return self.plain_table(o, t, seen);
        }
        // How long each one lasts, equal neighbours counted together.
        let mut runs: Vec<(u32, u32)> = Vec::new();
        for (k, s) in seen.iter().enumerate() {
            let long = seen.get(k + 1).map_or_else(|| step(seen, t), |n| n.at - s.at) as u32;
            match runs.last_mut() {
                Some(r) if r.1 == long => r.0 += 1,
                _ => runs.push((1, long)),
            }
        }
        full(o, b"stts", 0, &mut |o| {
            u32s(o, &[runs.len() as u32]);
            runs.iter().for_each(|r| u32s(o, &[r.0, r.1]));
        });
        if seen.iter().any(|s| !s.key) {
            full(o, b"stss", 0, &mut |o| {
                let keys: Vec<u32> = (1..).zip(seen).filter(|s| s.1.key).map(|s| s.0).collect();
                u32s(o, &[keys.len() as u32]);
                u32s(o, &keys);
            });
        }
        // Samples that lie side by side make a chunk.
        let mut chunks: Vec<(u64, u32)> = Vec::new();
        let mut end = 0;
        for s in seen {
            match chunks.last_mut() {
                Some(c) if s.place == end => c.1 += 1,
                _ => chunks.push((s.place, 1)),
            }
            end = s.place + s.size as u64;
        }
        full(o, b"stsc", 0, &mut |o| {
            let mut runs: Vec<[u32; 3]> = Vec::new();
            for (k, c) in chunks.iter().enumerate() {
                if runs.last().is_none_or(|r| r[1] != c.1) {
                    runs.push([k as u32 + 1, c.1, 1]);
                }
            }
            u32s(o, &[runs.len() as u32]);
            runs.iter().for_each(|r| u32s(o, r));
        });
        full(o, b"stsz", 0, &mut |o| {
            u32s(o, &[0, seen.len() as u32]);
            seen.iter().for_each(|s| u32s(o, &[s.size]));
        });
        full(o, b"co64", 0, &mut |o| {
            u32s(o, &[chunks.len() as u32]);
            chunks.iter().for_each(|c| o.extend(c.0.to_be_bytes()));
        });
    }

    /// For plain sound, where every moment is a sample.
    fn plain_table(&self, o: &mut Vec<u8>, t: &Track, seen: &[Seen]) {
        let one = t.size.0 * 2;
        let n = seen.iter().map(|s| s.size).sum::<u32>() / one;
        full(o, b"stts", 0, &mut |o| u32s(o, &[(n > 0) as u32, n, 1][..if n == 0 { 1 } else { 3 }]));
        full(o, b"stsc", 0, &mut |o| {
            u32s(o, &[seen.len() as u32]);
            (1..).zip(seen).for_each(|(k, s)| u32s(o, &[k, s.size / one, 1]));
        });
        full(o, b"stsz", 0, &mut |o| u32s(o, &[one, n]));
        full(o, b"co64", 0, &mut |o| {
            u32s(o, &[seen.len() as u32]);
            seen.iter().for_each(|s| o.extend(s.place.to_be_bytes()));
        });
    }

    fn entry(&self, o: &mut Vec<u8>, t: &Track) {
        let name = match t.codec {
            Codec::H264 => b"avc1",
            Codec::Hevc => b"hvc1",
            Codec::ProRes(k) => &{ k },
            Codec::Aac => b"mp4a",
            Codec::Pcm => b"sowt",
            Codec::Opus => b"Opus",
            Codec::Flac => b"fLaC",
        };
        bx(o, name, &mut |o| {
            o.extend([0, 0, 0, 0, 0, 0, 0, 1]);
            if t.is_sound() {
                u32s(o, &[0, 0]);
                u16s(o, &[t.size.0 as u16, 16, 0, 0]);
                u32s(o, &[t.rate << 16]);
                match t.codec {
                    Codec::Aac => full(o, b"esds", 0, &mut |o| {
                        let n = t.setup.len() as u8;
                        o.extend([3, 23 + n, 0, 0, 0, 4, 15 + n, 0x40, 0x15, 0, 0, 0]);
                        u32s(o, &[0, 0]);
                        o.extend([5, n]);
                        o.extend(&t.setup);
                        o.extend([6, 1, 2]);
                    }),
                    Codec::Opus => bx(o, b"dOps", &mut |o| o.extend(&t.setup)),
                    Codec::Flac => full(o, b"dfLa", 0, &mut |o| {
                        o.extend([0x80, 0, 0, t.setup.len() as u8]);
                        o.extend(&t.setup);
                    }),
                    _ => {}
                }
                return;
            }
            o.extend([0; 16]);
            u16s(o, &[t.size.0 as u16, t.size.1 as u16]);
            u32s(o, &[0x0048_0000, 0x0048_0000, 0]);
            u16s(o, &[1]);
            o.extend([0; 32]);
            // 32 bits stands for a picture with see-through parts.
            u16s(o, &[if t.codec == Codec::ProRes(*b"ap4h") { 32 } else { 24 }, 0xFFFF]);
            match t.codec {
                Codec::H264 => bx(o, b"avcC", &mut |o| o.extend(&t.setup)),
                Codec::Hevc => bx(o, b"hvcC", &mut |o| o.extend(&t.setup)),
                _ => {}
            }
            // The colours of HD television, which is what the encoders are fed.
            bx(o, b"colr", &mut |o| {
                o.extend(if self.mov { b"nclc" } else { b"nclx" });
                u16s(o, &[1, 1, 1]);
                if !self.mov {
                    o.push(0);
                }
            });
        });
    }
}

/// How long the last sample lasts: as long as the one before it.
fn step(s: &[Seen], t: &Track) -> u64 {
    match s {
        [.., l] if t.codec == Codec::Pcm => (l.size / (t.size.0 * 2)) as u64,
        [.., a, b] => b.at - a.at,
        _ => usual(t),
    }
}

fn last_step(s: &[&Sample], t: &Track) -> u64 {
    match s {
        [.., a, b] => b.at - a.at,
        _ => usual(t),
    }
}

fn usual(t: &Track) -> u64 {
    match t.codec {
        Codec::Aac => 1024,
        Codec::Opus => 960,
        Codec::Flac => crate::flac::BLOCK as u64,
        Codec::Pcm => 1,
        _ => t.rate as u64 / 30,
    }
}
