//! A small H.264 encoder for systems that have none. Made for screens: what stands still
//! costs nothing, what scrolls is found again, letters stay sharp. Every player knows the
//! simple profile it writes.

mod decode;

pub use decode::Decoder;

use crate::bits::Bits;
use crate::nal::{with_guards, without_guards};
use crate::yuv::Planes;

/// Number of bits and the bits themselves for "so many numbers, so many ones at the end",
/// four columns to a row; for blocks whose neighbours are empty, and fuller and fuller.
const TOKEN_LEN: [[u8; 68]; 3] = [
    [
        1, 0, 0, 0, 6, 2, 0, 0, 8, 6, 3, 0, 9, 8, 7, 5, 10, 9, 8, 6, 11, 10, 9, 7, 13, 11, 10, 8, 13, 13, 11, 9, 13, 13, 13, 10, 14, 14, 13, 11, 14,
        14, 14, 13, 15, 15, 14, 14, 15, 15, 15, 14, 16, 15, 15, 15, 16, 16, 16, 15, 16, 16, 16, 16, 16, 16, 16, 16,
    ],
    [
        2, 0, 0, 0, 6, 2, 0, 0, 6, 5, 3, 0, 7, 6, 6, 4, 8, 6, 6, 4, 8, 7, 7, 5, 9, 8, 8, 6, 11, 9, 9, 6, 11, 11, 11, 7, 12, 11, 11, 9, 12, 12, 12,
        11, 12, 12, 12, 11, 13, 13, 13, 12, 13, 13, 13, 13, 13, 14, 13, 13, 14, 14, 14, 13, 14, 14, 14, 14,
    ],
    [
        4, 0, 0, 0, 6, 4, 0, 0, 6, 5, 4, 0, 6, 5, 5, 4, 7, 5, 5, 4, 7, 5, 5, 4, 7, 6, 6, 4, 7, 6, 6, 4, 8, 7, 7, 5, 8, 8, 7, 6, 9, 8, 8, 7, 9, 9, 8,
        8, 9, 9, 9, 8, 10, 9, 9, 9, 10, 10, 10, 10, 10, 10, 10, 10, 10, 10, 10, 10,
    ],
];
const TOKEN: [[u8; 68]; 3] = [
    [
        1, 0, 0, 0, 5, 1, 0, 0, 7, 4, 1, 0, 7, 6, 5, 3, 7, 6, 5, 3, 7, 6, 5, 4, 15, 6, 5, 4, 11, 14, 5, 4, 8, 10, 13, 4, 15, 14, 9, 4, 11, 10, 13,
        12, 15, 14, 9, 12, 11, 10, 13, 8, 15, 1, 9, 12, 11, 14, 13, 8, 7, 10, 9, 12, 4, 6, 5, 8,
    ],
    [
        3, 0, 0, 0, 11, 2, 0, 0, 7, 7, 3, 0, 7, 10, 9, 5, 7, 6, 5, 4, 4, 6, 5, 6, 7, 6, 5, 8, 15, 6, 5, 4, 11, 14, 13, 4, 15, 10, 9, 4, 11, 14, 13,
        12, 8, 10, 9, 8, 15, 14, 13, 12, 11, 10, 9, 12, 7, 11, 6, 8, 9, 8, 10, 1, 7, 6, 5, 4,
    ],
    [
        15, 0, 0, 0, 15, 14, 0, 0, 11, 15, 13, 0, 8, 12, 14, 12, 15, 10, 11, 11, 11, 8, 9, 10, 9, 14, 13, 9, 8, 10, 9, 8, 15, 14, 13, 13, 11, 14, 10,
        12, 15, 10, 13, 12, 11, 14, 9, 12, 8, 10, 13, 8, 13, 7, 9, 12, 9, 12, 11, 10, 5, 8, 7, 6, 1, 4, 3, 2,
    ],
];
/// Which of them goes with how full the neighbours are.
const TABLE: [usize; 8] = [0, 0, 1, 1, 2, 2, 2, 2];
const DC_TOKEN_LEN: [u8; 20] = [2, 0, 0, 0, 6, 1, 0, 0, 6, 6, 3, 0, 6, 7, 7, 6, 6, 8, 8, 7];
const DC_TOKEN: [u8; 20] = [1, 0, 0, 0, 7, 1, 0, 0, 4, 6, 1, 0, 3, 3, 2, 5, 2, 3, 2, 0];

/// How many zeros lie between the numbers, by how many numbers there are.
const ZEROS_LEN: [&[u8]; 15] = [
    &[1, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 9],
    &[3, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 6, 6, 6, 6],
    &[4, 3, 3, 3, 4, 4, 3, 3, 4, 5, 5, 6, 5, 6],
    &[5, 3, 4, 4, 3, 3, 3, 4, 3, 4, 5, 5, 5],
    &[4, 4, 4, 3, 3, 3, 3, 3, 4, 5, 4, 5],
    &[6, 5, 3, 3, 3, 3, 3, 3, 4, 3, 6],
    &[6, 5, 3, 3, 3, 2, 3, 4, 3, 6],
    &[6, 4, 5, 3, 2, 2, 3, 3, 6],
    &[6, 6, 4, 2, 2, 3, 2, 5],
    &[5, 5, 3, 2, 2, 2, 4],
    &[4, 4, 3, 3, 1, 3],
    &[4, 4, 2, 1, 3],
    &[3, 3, 1, 2],
    &[2, 2, 1],
    &[1, 1],
];
const ZEROS: [&[u8]; 15] = [
    &[1, 3, 2, 3, 2, 3, 2, 3, 2, 3, 2, 3, 2, 3, 2, 1],
    &[7, 6, 5, 4, 3, 5, 4, 3, 2, 3, 2, 3, 2, 1, 0],
    &[5, 7, 6, 5, 4, 3, 4, 3, 2, 3, 2, 1, 1, 0],
    &[3, 7, 5, 4, 6, 5, 4, 3, 3, 2, 2, 1, 0],
    &[5, 4, 3, 7, 6, 5, 4, 3, 2, 1, 1, 0],
    &[1, 1, 7, 6, 5, 4, 3, 2, 1, 1, 0],
    &[1, 1, 5, 4, 3, 3, 2, 1, 1, 0],
    &[1, 1, 1, 3, 3, 2, 2, 1, 0],
    &[1, 0, 1, 3, 2, 1, 1, 1],
    &[1, 0, 1, 3, 2, 1, 1],
    &[0, 1, 1, 2, 1, 3],
    &[0, 1, 1, 1, 1],
    &[0, 1, 1, 1],
    &[0, 1, 1],
    &[0, 1],
];
const DC_ZEROS_LEN: [&[u8]; 3] = [&[1, 2, 3, 3], &[1, 2, 2], &[1, 1]];
const DC_ZEROS: [&[u8]; 3] = [&[1, 1, 1, 0], &[1, 1, 0], &[1, 0]];
const RUN_LEN: [&[u8]; 7] = [
    &[1, 1],
    &[1, 2, 2],
    &[2, 2, 2, 2],
    &[2, 2, 2, 3, 3],
    &[2, 2, 3, 3, 3, 3],
    &[2, 3, 3, 3, 3, 3, 3],
    &[3, 3, 3, 3, 3, 3, 3, 4, 5, 6, 7, 8, 9, 10, 11],
];
const RUN: [&[u8]; 7] = [
    &[1, 0],
    &[1, 1, 0],
    &[3, 2, 1, 0],
    &[3, 2, 1, 1, 0],
    &[3, 2, 3, 2, 1, 0],
    &[3, 0, 1, 3, 2, 5, 4],
    &[7, 6, 5, 4, 3, 2, 1, 1, 1, 1, 1, 1, 1, 1, 1],
];

/// Which parts of a block have numbers at all, by the code for it.
const INTRA_PARTS: [u8; 48] = [
    47, 31, 15, 0, 23, 27, 29, 30, 7, 11, 13, 14, 39, 43, 45, 46, 16, 3, 5, 10, 12, 19, 21, 26, 28, 35, 37, 42, 44, 1, 2, 4, 8, 17, 18, 20, 24, 6, 9,
    22, 25, 32, 33, 34, 36, 40, 38, 41,
];
const INTER_PARTS: [u8; 48] = [
    0, 16, 1, 2, 4, 8, 32, 3, 5, 10, 12, 15, 47, 7, 11, 13, 14, 6, 9, 31, 35, 37, 42, 44, 33, 34, 36, 40, 39, 43, 45, 46, 17, 18, 20, 24, 19, 21, 26,
    28, 23, 27, 29, 30, 22, 25, 38, 41,
];

const ZIGZAG: [u8; 16] = [0, 1, 4, 8, 5, 2, 3, 6, 9, 12, 13, 10, 7, 11, 14, 15];
/// Steps for the corners, the middles and the rest of a small block.
const QUANT: [[i32; 3]; 6] =
    [[13107, 5243, 8066], [11916, 4660, 7490], [10082, 4194, 6554], [9362, 3647, 5825], [8192, 3355, 5243], [7282, 2893, 4559]];
const SCALE: [[i32; 3]; 6] = [[10, 16, 13], [11, 18, 14], [13, 20, 16], [14, 23, 18], [16, 25, 20], [18, 29, 23]];
/// Colour is stepped more finely where brightness is stepped coarsely.
const CHROMA_QP: [u8; 52] = [
    0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21, 22, 23, 24, 25, 26, 27, 28, 29, 29, 30, 31, 32, 32, 33, 34, 34, 35,
    35, 36, 36, 37, 37, 37, 38, 38, 38, 39, 39, 39, 39,
];
/// Column and row of the sixteen small blocks in the order they are written.
const ORDER: [(usize, usize); 16] =
    [(0, 0), (1, 0), (0, 1), (1, 1), (2, 0), (3, 0), (2, 1), (3, 1), (0, 2), (1, 2), (0, 3), (1, 3), (2, 2), (3, 2), (2, 3), (3, 3)];

fn kind(i: usize) -> usize {
    match (i % 4 % 2, i / 4 % 2) {
        (0, 0) => 0,
        (1, 1) => 1,
        _ => 2,
    }
}

type Block = [i32; 16];

fn forward(b: &mut Block) {
    for pass in 0..2 {
        let (step, next) = if pass == 0 { (1, 4) } else { (4, 1) };
        for i in 0..4 {
            let at = |k: usize| i * next + k * step;
            let (a, d, e, f) = (b[at(0)] + b[at(3)], b[at(1)] + b[at(2)], b[at(1)] - b[at(2)], b[at(0)] - b[at(3)]);
            (b[at(0)], b[at(1)], b[at(2)], b[at(3)]) = (a + d, 2 * f + e, a - d, f - 2 * e);
        }
    }
}

fn backward(b: &mut Block) {
    for pass in 0..2 {
        let (step, next) = if pass == 0 { (1, 4) } else { (4, 1) };
        for i in 0..4 {
            let at = |k: usize| i * next + k * step;
            let (a, c) = (b[at(0)] + b[at(2)], b[at(0)] - b[at(2)]);
            let (d, e) = ((b[at(1)] >> 1) - b[at(3)], b[at(1)] + (b[at(3)] >> 1));
            (b[at(0)], b[at(1)], b[at(2)], b[at(3)]) = (a + e, c + d, c - d, a - e);
        }
    }
    b.iter_mut().for_each(|v| *v = (*v + 32) >> 6);
}

/// Keeps the sums of a flat block apart when they are coded by themselves.
fn hadamard(b: &mut Block) {
    for pass in 0..2 {
        let (step, next) = if pass == 0 { (1, 4) } else { (4, 1) };
        for i in 0..4 {
            let at = |k: usize| i * next + k * step;
            let (a, c, d, e) = (b[at(0)] + b[at(3)], b[at(1)] + b[at(2)], b[at(1)] - b[at(2)], b[at(0)] - b[at(3)]);
            (b[at(0)], b[at(1)], b[at(2)], b[at(3)]) = (a + c, e + d, a - c, e - d);
        }
    }
}

/// Quantise from position `from` on; tells whether anything is left.
fn quantise(b: &mut Block, qp: usize, from: usize, intra: bool) -> bool {
    let shift = 15 + qp / 6;
    // Rounds down more readily where a wrong guess is cheap.
    let round = (1 << shift) / if intra { 3 } else { 6 };
    let mut any = false;
    for (i, v) in b.iter_mut().enumerate().skip(from) {
        let q = (v.abs() * QUANT[qp % 6][kind(i)] + round) >> shift;
        *v = if *v < 0 { -q } else { q };
        any |= q != 0;
    }
    any
}

/// The sum of a small block, where the sums of all sixteen were coded by themselves.
fn whole_sum(v: i32, qp: usize) -> i32 {
    let s = v * SCALE[qp % 6][0];
    if qp >= 12 { s << (qp / 6 - 2) } else { (s + (1 << (1 - qp / 6))) >> (2 - qp / 6) }
}

fn restore(b: &mut Block, qp: usize, from: usize) {
    for (i, v) in b.iter_mut().enumerate().skip(from) {
        *v = (*v * SCALE[qp % 6][kind(i)]) << (qp / 6);
    }
}

/// How a big block is made.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum How {
    /// As it was, moved by this much, in whole pixels.
    Moved(i16, i16),
    /// From its neighbours, in one piece or in sixteen.
    Whole(u8),
    Small,
}

/// What later blocks need to know of an earlier one.
#[derive(Clone, Copy)]
struct Done {
    how: How,
    /// How many numbers each small block has: sixteen of brightness, four and four of colour.
    counts: [u8; 24],
    modes: [u8; 16],
}

impl Default for Done {
    fn default() -> Done {
        Done { how: How::Moved(0, 0), counts: [0; 24], modes: [2; 16] }
    }
}

pub struct Encoder {
    w: usize,
    h: usize,
    /// In big blocks.
    mw: usize,
    mh: usize,
    qp: usize,
    /// The picture before, as it came and as players see it.
    source: Planes,
    seen: Planes,
    number: u32,
    idr: u32,
    since: u32,
    /// A picture that needs no other comes at least this often.
    pub every: u32,
}

/// A band of rows that one thread writes; other bands are out of its sight.
struct Band<'a> {
    e: &'a Encoder,
    new: &'a Planes,
    /// The part of the new picture as players will see it.
    g: Grid<'a>,
    top: usize,
    bits: Bits,
    skipped: u32,
    shift: (i16, i16),
    key: bool,
}

impl Encoder {
    /// `quality` is the size of the steps: 16 hardly shows, 30 does.
    pub fn new(w: usize, h: usize, quality: usize) -> Encoder {
        let (mw, mh) = (w.div_ceil(16), h.div_ceil(16));
        let blank = || Planes::new(mw * 16, mh * 16);
        Encoder { w, h, mw, mh, qp: quality.clamp(4, 44), source: blank(), seen: blank(), number: 0, idr: 0, since: u32::MAX, every: 300 }
    }

    pub fn quality(&mut self, qp: usize) {
        self.qp = qp.clamp(4, 44);
    }

    /// The last picture as players show it.
    pub fn seen(&self) -> &Planes {
        &self.seen
    }

    /// The parameter sets.
    pub fn head(&self) -> Vec<u8> {
        let mut b = Bits::default();
        let size = self.mw * self.mh;
        // Players look at the level to see whether they are fast enough.
        let level = [(1620, 30), (3600, 31), (8192, 40), (8704, 42), (22080, 50), (36864, 51)].iter().find(|l| size <= l.0).map_or(62, |l| l.1);
        b.put(0x67, 8);
        b.put(66, 8);
        b.put(0xC0, 8);
        b.put(level, 8);
        b.ue(0);
        b.ue(0); // frame numbers of 4 bits
        b.ue(2); // shown in the order they come
        b.ue(1);
        b.put(0, 1);
        b.ue(self.mw as u32 - 1);
        b.ue(self.mh as u32 - 1);
        b.put(0b11, 2);
        let (right, bottom) = ((self.mw * 16 - self.w) / 2, (self.mh * 16 - self.h) / 2);
        b.put((right + bottom > 0) as u32, 1);
        if right + bottom > 0 {
            b.ue(0);
            b.ue(right as u32);
            b.ue(0);
            b.ue(bottom as u32);
        }
        // The colours of HD television, and that nothing is reordered.
        b.put(0b1001, 4);
        b.put(5, 3);
        b.put(0, 1);
        b.put(1, 1);
        b.put(0x010101, 24);
        b.put(0, 4);
        b.put(0, 1);
        b.put(1, 1);
        b.put(1, 1);
        b.ue(2);
        b.ue(1);
        b.ue(11);
        b.ue(11);
        b.ue(0);
        b.ue(1);
        let sps = b.close();
        let mut b = Bits::default();
        b.put(0x68, 8);
        b.ue(0);
        b.ue(0);
        b.put(0, 2);
        b.ue(0);
        b.ue(0);
        b.ue(0);
        b.put(0, 3);
        b.se(0);
        b.se(0);
        b.se(0);
        // The smoothing between blocks can be turned off: it blurs letters.
        b.put(0b100, 3);
        let mut out = vec![0, 0, 0, 1];
        out.extend(with_guards(&sps));
        out.extend([0, 0, 0, 1]);
        out.extend(with_guards(&b.close()));
        out
    }

    /// The next picture, in units that begin with 00 00 01; tells whether it needs no other.
    pub fn encode(&mut self, new: Planes, key: bool) -> (Vec<u8>, bool) {
        let key = key || self.since >= self.every;
        let shift = if key { (0, 0) } else { crate::yuv::shift(&self.source, &new) };
        if key {
            (self.number, self.since) = (0, 0);
            self.idr = (self.idr + 1) % 16;
        }
        let threads = std::thread::available_parallelism().map_or(1, |n| n.get()).min(8).min(self.mh);
        let per = self.mh.div_ceil(threads);
        let mut next = Planes::new(self.mw * 16, self.mh * 16);
        let (wide, this) = (self.mw, &*self);
        let parts: Vec<Vec<u8>> = std::thread::scope(|s| {
            let [y, u, v] = &mut next.p;
            let rows = y.chunks_mut(wide * 256 * per).zip(u.chunks_mut(wide * 64 * per)).zip(v.chunks_mut(wide * 64 * per));
            let all: Vec<_> = rows
                .enumerate()
                .map(|(i, ((y, u), v))| {
                    let new = &new;
                    let n = y.len() / (wide * 256);
                    s.spawn(move || {
                        let done = vec![Done::default(); wide * n];
                        Band { e: this, new, g: Grid { mw: wide, done, out: [y, u, v] }, top: i * per, bits: Bits::default(), skipped: 0, shift, key }
                            .write(n)
                    })
                })
                .collect();
            all.into_iter().map(|t| t.join().unwrap_or_default()).collect()
        });
        let mut out = if key { self.head() } else { Vec::new() };
        for p in parts {
            out.extend([0, 0, 1]);
            out.extend(with_guards(&p));
        }
        (self.source, self.seen) = (new, next);
        self.number = (self.number + 1) % 16;
        self.since += 1;
        (out, key)
    }
}

/// What is made so far of a band of rows, and how.
struct Grid<'a> {
    /// Big blocks in a row.
    mw: usize,
    done: Vec<Done>,
    out: [&'a mut [u8]; 3],
}

impl Grid<'_> {
    fn near(&self, x: usize, y: usize, dx: usize, dy: usize) -> Option<&Done> {
        (x >= dx && y >= dy).then(|| &self.done[(y - dy) * self.mw + x - dx])
    }

    /// Pixels above and to the left, if this thread has made them.
    fn edges(&self, p: usize, x: usize, y: usize, n: usize) -> (Option<&[u8]>, Option<[u8; 16]>) {
        let size = if p == 0 { 16 } else { 8 };
        let wide = self.mw * size;
        let above = (y > 0).then(|| &self.out[p][(y - 1) * wide + x..][..n]);
        let left = (x > 0).then(|| {
            let mut l = [0; 16];
            (0..n).for_each(|r| l[r] = self.out[p][(y + r) * wide + x - 1]);
            l
        });
        (above, left)
    }

    /// What the reader expects as the guess of small block `i`.
    fn likely(&self, x: usize, y: usize, i: usize) -> u8 {
        let (bx, by) = ORDER[i];
        let of = |d: Option<&Done>, bx: usize, by: usize| match d {
            None => None,
            Some(d) if d.how == How::Small => Some(d.modes[index(bx, by)]),
            Some(_) => Some(2),
        };
        let here = &self.done[y * self.mw + x];
        let left = if bx > 0 { of(Some(here), bx - 1, by) } else { of(self.near(x, y, 1, 0), 3, by) };
        let above = if by > 0 { of(Some(here), bx, by - 1) } else { of(self.near(x, y, 0, 1), bx, 3) };
        match (left, above) {
            (Some(a), Some(b)) => a.min(b),
            _ => 2,
        }
    }

    fn add(&mut self, p: usize, px: usize, py: usize, b: &Block) {
        let wide = self.mw * if p == 0 { 16 } else { 8 };
        for (k, v) in b.iter().enumerate() {
            let at = (py + k / 4) * wide + px + k % 4;
            self.out[p][at] = (self.out[p][at] as i32 + v).clamp(0, 255) as u8;
        }
    }

    /// Where the blocks around say this one moves to.
    fn middle(&self, x: usize, y: usize) -> (i16, i16) {
        let of = |d: Option<&Done>| match d {
            Some(Done { how: How::Moved(a, b), .. }) => Some((*a, *b)),
            _ => None,
        };
        let (a, b) = (self.near(x, y, 1, 0), self.near(x, y, 0, 1));
        // Above and to the right, or to the left where there is nothing on the right.
        let c = if y > 0 && x + 1 < self.mw { Some(&self.done[(y - 1) * self.mw + x + 1]) } else { self.near(x, y, 1, 1) };
        if b.is_none() && c.is_none() {
            return of(a).unwrap_or((0, 0));
        }
        let (a, b, c) = (of(a), of(b), of(c));
        match (a, b, c) {
            (Some(v), None, None) | (None, Some(v), None) | (None, None, Some(v)) => v,
            _ => {
                let all = [a, b, c].map(Option::unwrap_or_default);
                let mid = |v: [i16; 3]| v[0].max(v[1]).min(v[0].min(v[1]).max(v[2]));
                (mid(all.map(|v| v.0)), mid(all.map(|v| v.1)))
            }
        }
    }

    /// Where a block goes that is not written down at all.
    fn skip_to(&self, x: usize, y: usize) -> (i16, i16) {
        let rests = |d: Option<&Done>| d.is_none_or(|d| d.how == How::Moved(0, 0));
        if rests(self.near(x, y, 1, 0)) || rests(self.near(x, y, 0, 1)) { (0, 0) } else { self.middle(x, y) }
    }

    /// How full the blocks to the left and above are.
    fn full(&self, x: usize, y: usize, i: usize) -> u8 {
        let here = &self.done[y * self.mw + x];
        let (left, above) = if i < 16 {
            let (bx, by) = ORDER[i];
            (
                if bx > 0 { Some(here.counts[index(bx - 1, by)]) } else { self.near(x, y, 1, 0).map(|d| d.counts[index(3, by)]) },
                if by > 0 { Some(here.counts[index(bx, by - 1)]) } else { self.near(x, y, 0, 1).map(|d| d.counts[index(bx, 3)]) },
            )
        } else {
            let (c, k) = ((i - 16) / 4 * 4 + 16, (i - 16) % 4);
            (
                if k % 2 > 0 { Some(here.counts[c + k - 1]) } else { self.near(x, y, 1, 0).map(|d| d.counts[c + k + 1]) },
                if k > 1 { Some(here.counts[c + k - 2]) } else { self.near(x, y, 0, 1).map(|d| d.counts[c + k + 2]) },
            )
        };
        match (left, above) {
            (Some(a), Some(b)) => (a + b).div_ceil(2),
            (a, b) => a.or(b).unwrap_or(0),
        }
    }

    /// What was there before, from a little way off.
    fn lay(&mut self, x: usize, y: usize, top: usize, v: (i16, i16), old: &Planes) {
        for p in 0..3 {
            let n = if p == 0 { 16 } else { 8 };
            let wide = self.mw * n;
            let (dx, dy) = if p == 0 { (v.0 as i64, v.1 as i64) } else { (v.0 as i64 / 2, v.1 as i64 / 2) };
            let (from, to) = ((((top + y) * n * wide + x * n) as i64 + dy * wide as i64 + dx) as usize, y * n * wide + x * n);
            for r in 0..n {
                self.out[p][to + r * wide..][..n].copy_from_slice(&old.p[p][from + r * wide..][..n]);
            }
        }
    }

    /// Both colours, from what was written down of them.
    fn add_colour(&mut self, x: usize, y: usize, qc: usize, dc: &[[i32; 4]; 2], ac: &mut [[[i32; 16]; 4]; 2]) {
        for c in 0..2 {
            let [a, b, d, e] = dc[c];
            let back = [a + b + d + e, a - b + d - e, a + b - d - e, a - b - d + e];
            for (i, b) in ac[c].iter_mut().enumerate() {
                restore(b, qc, 1);
                b[0] = ((back[i] * SCALE[qc % 6][0]) << (qc / 6)) >> 1;
                backward(b);
                self.add(c + 1, x * 8 + i % 2 * 4, y * 8 + i / 2 * 4, b);
            }
        }
    }
}

impl Band<'_> {
    fn write(mut self, rows: usize) -> Vec<u8> {
        let (e, b) = (self.e, &mut self.bits);
        b.put(if self.key { 0x65 } else { 0x61 }, 8);
        b.ue((self.top * e.mw) as u32);
        b.ue(if self.key { 7 } else { 5 });
        b.ue(0);
        b.put(e.number, 4);
        if self.key {
            b.ue(e.idr);
            b.put(0, 2);
        } else {
            // One picture to look back at, in the usual order, none kept longer.
            b.put(0, 1);
            b.put(0, 1);
            b.put(0, 1);
        }
        b.se(e.qp as i32 - 26);
        b.ue(1);
        for y in 0..rows {
            for x in 0..e.mw {
                self.block(x, y);
            }
        }
        if self.skipped > 0 {
            self.bits.ue(self.skipped);
        }
        self.bits.close()
    }

    /// Top left of a big block in one of the planes of the whole picture.
    fn place(&self, plane: usize, x: usize, y: usize) -> usize {
        let n = if plane == 0 { 16 } else { 8 };
        (self.top + y) * n * self.e.mw * n + x * n
    }

    fn block(&mut self, x: usize, y: usize) {
        let e = self.e;
        let still = !self.key
            && (0..3).all(|p| {
                let n = if p == 0 { 16 } else { 8 };
                let (at, wide) = (self.place(p, x, y), e.mw * n);
                (0..n).all(|r| self.new.p[p][at + r * wide..][..n] == e.source.p[p][at + r * wide..][..n])
            });
        if still {
            return self.moved(x, y, (0, 0), true);
        }
        let want = self.pick(x, y);
        let mut best = (u32::MAX, How::Small);
        if !self.key {
            let mut tried = Vec::with_capacity(5);
            let before = |dx: usize, dy: usize| match self.g.near(x, y, dx, dy) {
                Some(Done { how: How::Moved(a, b), .. }) => (*a, *b),
                _ => (0, 0),
            };
            for v in [(0, 0), self.shift, before(1, 0), before(0, 1)] {
                if !tried.contains(&v) && self.fits(x, y, v) {
                    tried.push(v);
                    let far = self.far(&want, x, y, v);
                    if far < best.0 {
                        best = (far, How::Moved(v.0, v.1));
                    }
                }
            }
        }
        // A good match needs no second look.
        if best.0 > 16 * 16 * 2 {
            let (far, mode) = self.flat(&want, x, y);
            // Sixteen small guesses take more bits to write down than one.
            let small = self.rough(&want);
            if far.min(small) + 400 < best.0 {
                best = if far <= small + 200 { (far, How::Whole(mode)) } else { (small, How::Small) };
            }
        }
        match best.1 {
            How::Moved(a, b) => self.moved(x, y, (a, b), false),
            how => self.intra(x, y, how, &want),
        }
    }

    /// The brightness that is wanted there.
    fn pick(&self, x: usize, y: usize) -> [u8; 256] {
        let (at, wide) = (self.place(0, x, y), self.e.mw * 16);
        let mut out = [0; 256];
        for r in 0..16 {
            out[r * 16..][..16].copy_from_slice(&self.new.p[0][at + r * wide..][..16]);
        }
        out
    }

    /// Only what lies inside the picture can be pointed at here, and colour only at whole
    /// pixels of its own.
    fn fits(&self, x: usize, y: usize, v: (i16, i16)) -> bool {
        let (l, t) = (x as i32 * 16 + v.0 as i32, (self.top + y) as i32 * 16 + v.1 as i32);
        v.0 % 2 == 0 && v.1 % 2 == 0 && l >= 0 && t >= 0 && l + 16 <= self.e.mw as i32 * 16 && t + 16 <= self.e.mh as i32 * 16
    }

    fn far(&self, want: &[u8; 256], x: usize, y: usize, v: (i16, i16)) -> u32 {
        let wide = self.e.mw * 16;
        let at = ((self.place(0, x, y) as i64) + v.1 as i64 * wide as i64 + v.0 as i64) as usize;
        let old = &self.e.seen.p[0];
        want.as_chunks::<16>().0.iter().enumerate().map(|(r, w)| sad(w, &old[at + r * wide..][..16])).sum()
    }

    /// The best guess for the whole block from its edges, and how far off it is.
    fn flat(&self, want: &[u8; 256], x: usize, y: usize) -> (u32, u8) {
        let (above, left) = self.g.edges(0, x * 16, y * 16, 16);
        (0..3).filter_map(|m| Some((sad(want, &guess(above, left.as_ref(), 16, m)?), m))).min_by_key(|b| b.0).unwrap_or((u32::MAX, 2))
    }

    /// About how far off sixteen small guesses will be: every row against the one above it,
    /// or every pixel against the one before.
    fn rough(&self, want: &[u8; 256]) -> u32 {
        let mut sum = 0;
        for by in 0..4 {
            for bx in 0..4 {
                let px = |x: usize, y: usize| want[(by * 4 + y) * 16 + bx * 4 + x] as i32;
                let (mut down, mut across) = (0, 0);
                for y in 0..4 {
                    for x in 0..4 {
                        down += (px(x, y) - px(x, 0)).unsigned_abs();
                        across += (px(x, y) - px(0, y)).unsigned_abs();
                    }
                }
                sum += down.min(across);
            }
        }
        sum
    }

    fn moved(&mut self, x: usize, y: usize, v: (i16, i16), same: bool) {
        let e = self.e;
        let qc = CHROMA_QP[e.qp] as usize;
        let mut luma = [[0i32; 16]; 16];
        let (mut parts, mut dc, mut ac) = (0u32, [[0i32; 4]; 2], [[[0i32; 16]; 4]; 2]);
        // Begin with what was there.
        self.g.lay(x, y, self.top, v, &e.seen);
        if !same {
            for (i, (bx, by)) in ORDER.iter().enumerate() {
                luma[i] = self.rest(0, x * 16 + bx * 4, y * 16 + by * 4);
                forward(&mut luma[i]);
                if quantise(&mut luma[i], e.qp, 0, false) {
                    parts |= 1 << (i / 4);
                }
            }
            parts |= self.colour(x, y, qc, false, &mut dc, &mut ac) << 4;
        }
        let guess = self.g.middle(x, y);
        let skip = self.g.skip_to(x, y);
        let mut counts = [0; 24];
        if parts == 0 && skip == v {
            self.skipped += 1;
        } else {
            self.bits.ue(std::mem::take(&mut self.skipped));
            self.bits.ue(0);
            // In quarters of a pixel.
            self.bits.se((v.0 - guess.0) as i32 * 4);
            self.bits.se((v.1 - guess.1) as i32 * 4);
            self.bits.ue(INTER_PARTS.iter().position(|p| *p as u32 == parts).unwrap_or(0) as u32);
            if parts > 0 {
                self.bits.se(0);
            }
            self.g.done[y * e.mw + x] = Done { how: How::Moved(v.0, v.1), ..Done::default() };
            for i in 0..16 {
                if parts & 1 << (i / 4) != 0 {
                    counts[i] = self.small(x, y, i, &luma[i], 0);
                    self.g.done[y * e.mw + x].counts[i] = counts[i];
                    restore(&mut luma[i], e.qp, 0);
                    backward(&mut luma[i]);
                    let (bx, by) = ORDER[i];
                    self.g.add(0, x * 16 + bx * 4, y * 16 + by * 4, &luma[i]);
                }
            }
            self.put_colour(x, y, qc, parts >> 4, &mut dc, &mut ac);
            counts = self.g.done[y * e.mw + x].counts;
        }
        self.g.done[y * e.mw + x] = Done { how: How::Moved(v.0, v.1), counts, modes: [2; 16] };
    }

    fn intra(&mut self, x: usize, y: usize, how: How, want: &[u8; 256]) {
        let e = self.e;
        let (qp, qc) = (e.qp, CHROMA_QP[e.qp] as usize);
        if !self.key {
            self.bits.ue(std::mem::take(&mut self.skipped));
        }
        let more = if self.key { 0 } else { 5 };
        // Colour first, because its guess does not depend on the rest, while what comes of
        // it is written down before.
        let (mut dc, mut ac) = ([[0i32; 4]; 2], [[[0i32; 16]; 4]; 2]);
        let mode = self.guess_colour(x, y);
        let colour = self.colour(x, y, qc, true, &mut dc, &mut ac);
        let me = y * e.mw + x;
        self.g.done[me] = Done { how, ..Done::default() };
        let wide = e.mw * 16;
        if let How::Whole(m) = how {
            let (above, left) = self.g.edges(0, x * 16, y * 16, 16);
            let g = guess(above, left.as_ref(), 16, m).unwrap_or([128; 256]);
            let mut sums = [0i32; 16];
            let mut blocks = [[0i32; 16]; 16];
            let mut any = false;
            for (i, (bx, by)) in ORDER.iter().enumerate() {
                let b = &mut blocks[i];
                for (k, v) in b.iter_mut().enumerate() {
                    let at = (by * 4 + k / 4) * 16 + bx * 4 + k % 4;
                    *v = want[at] as i32 - g[at] as i32;
                }
                forward(b);
                sums[by * 4 + bx] = b[0];
                any |= quantise(b, qp, 1, true);
            }
            hadamard(&mut sums);
            let shift = 16 + qp / 6;
            for v in &mut sums {
                let q = ((*v / 2).abs() * QUANT[qp % 6][0] + (1 << shift) / 2) >> shift;
                *v = if *v < 0 { -q } else { q };
            }
            self.bits.ue(more + 1 + m as u32 + 4 * colour + if any { 12 } else { 0 });
            self.bits.ue(mode);
            self.bits.se(0);
            self.small(x, y, 0, &sums, 0);
            for i in 0..16 {
                if any {
                    self.g.done[me].counts[i] = self.small(x, y, i, &blocks[i], 1);
                }
            }
            hadamard(&mut sums);
            for (i, (bx, by)) in ORDER.iter().enumerate() {
                let b = &mut blocks[i];
                restore(b, qp, 1);
                b[0] = whole_sum(sums[by * 4 + bx], qp);
                backward(b);
                for (k, v) in b.iter().enumerate() {
                    let (px, py) = (bx * 4 + k % 4, by * 4 + k / 4);
                    self.g.out[0][(y * 16 + py) * wide + x * 16 + px] = (g[py * 16 + px] as i32 + v).clamp(0, 255) as u8;
                }
            }
        } else {
            let mut blocks = [[0i32; 16]; 16];
            let (mut modes, mut parts) = ([2u8; 16], 0u32);
            for (i, (bx, by)) in ORDER.iter().enumerate() {
                let (px, py) = (x * 16 + bx * 4, y * 16 + by * 4);
                let (above, left) = self.g.edges(0, px, py, 4);
                let mut small = [0; 16];
                (0..16).for_each(|k| small[k] = want[(by * 4 + k / 4) * 16 + bx * 4 + k % 4]);
                let tries = (0..3).filter_map(|m| {
                    let g = guess(above, left.as_ref(), 4, m)?;
                    let g: [u8; 16] = std::array::from_fn(|k| g[k]);
                    Some((sad(&small, &g), m, g))
                });
                let (_, m, g) = tries.min_by_key(|t| t.0).unwrap_or((0, 2, [128; 16]));
                modes[i] = m;
                let b = &mut blocks[i];
                (0..16).for_each(|k| b[k] = small[k] as i32 - g[k] as i32);
                forward(b);
                let any = quantise(b, qp, 0, true);
                if any {
                    parts |= 1 << (i / 4);
                }
                let mut r = *b;
                restore(&mut r, qp, 0);
                backward(&mut r);
                for k in 0..16 {
                    self.g.out[0][(py + k / 4) * wide + px + k % 4] = (g[k] as i32 + r[k]).clamp(0, 255) as u8;
                }
            }
            parts |= colour << 4;
            self.bits.ue(more);
            // Each guess is told by what its neighbours used.
            for (i, m) in modes.iter().enumerate() {
                self.g.done[me].modes[i] = *m;
                let likely = self.g.likely(x, y, i);
                self.bits.put((likely == *m) as u32, 1);
                if likely != *m {
                    self.bits.put((m - (*m > likely) as u8) as u32, 3);
                }
            }
            self.bits.ue(mode);
            self.bits.ue(INTRA_PARTS.iter().position(|p| *p as u32 == parts).unwrap_or(0) as u32);
            if parts > 0 {
                self.bits.se(0);
            }
            for i in 0..16 {
                if parts & 1 << (i / 4) != 0 {
                    self.g.done[me].counts[i] = self.small(x, y, i, &blocks[i], 0);
                }
            }
        }
        self.put_colour(x, y, qc, colour, &mut dc, &mut ac);
    }

    /// Difference between what is wanted and what is there, for a small block.
    fn rest(&self, p: usize, px: usize, py: usize) -> Block {
        let n = if p == 0 { 16 } else { 8 };
        let wide = self.e.mw * n;
        let top = self.top * n * wide;
        std::array::from_fn(|k| {
            let at = (py + k / 4) * wide + px + k % 4;
            self.new.p[p][top + at] as i32 - self.g.out[p][at] as i32
        })
    }

    /// Lays the best guess for both colours; tells which it was.
    fn guess_colour(&mut self, x: usize, y: usize) -> u32 {
        let wide = self.e.mw * 8;
        let mut best = (u32::MAX, 0, [[0; 256]; 2]);
        // Named in another order than for brightness.
        for (name, m) in [(0, 2), (1, 1), (2, 0)] {
            let mut sum = 0;
            let mut both = [[0; 256]; 2];
            for p in 1..3 {
                let (above, left) = self.g.edges(p, x * 8, y * 8, 8);
                let Some(g) = (if m == 2 { Some(quarters(above, left.as_ref())) } else { guess(above, left.as_ref(), 8, m) }) else {
                    sum = u32::MAX;
                    break;
                };
                let from = self.place(p, x, y);
                sum += (0..8).map(|r| sad(&self.new.p[p][from + r * wide..][..8], &g[r * 8..][..8])).sum::<u32>();
                both[p - 1] = g;
            }
            if sum < best.0 {
                best = (sum, name, both);
            }
        }
        for p in 1..3 {
            for r in 0..8 {
                self.g.out[p][(y * 8 + r) * wide + x * 8..][..8].copy_from_slice(&best.2[p - 1][r * 8..][..8]);
            }
        }
        best.1
    }

    /// Transforms both colours; 0 when nothing is left, 1 for sums alone, 2 for all.
    fn colour(&mut self, x: usize, y: usize, qc: usize, intra: bool, dc: &mut [[i32; 4]; 2], ac: &mut [[[i32; 16]; 4]; 2]) -> u32 {
        let mut much = 0;
        for c in 0..2 {
            for i in 0..4 {
                let b = &mut ac[c][i];
                *b = self.rest(c + 1, x * 8 + i % 2 * 4, y * 8 + i / 2 * 4);
                forward(b);
                dc[c][i] = b[0];
                if quantise(b, qc, 1, intra) {
                    much = 2;
                }
            }
            let [a, b, d, e] = dc[c];
            dc[c] = [a + b + d + e, a - b + d - e, a + b - d - e, a - b - d + e];
            let shift = 16 + qc / 6;
            for v in &mut dc[c] {
                // To the nearest, as white that is off by one is seen on large areas.
                let q = (v.abs() * QUANT[qc % 6][0] + (1 << shift) / if intra { 2 } else { 3 }) >> shift;
                *v = if *v < 0 { -q } else { q };
                if q != 0 {
                    much = much.max(1);
                }
            }
        }
        much
    }

    fn put_colour(&mut self, x: usize, y: usize, qc: usize, much: u32, dc: &mut [[i32; 4]; 2], ac: &mut [[[i32; 16]; 4]; 2]) {
        if much == 0 {
            return;
        }
        dc.iter().for_each(|d| sums(&mut self.bits, d));
        for c in 0..2 {
            for i in 0..4 {
                if much == 2 {
                    let n = self.small(x, y, 16 + c * 4 + i, &ac[c][i], 1);
                    self.g.done[y * self.e.mw + x].counts[16 + c * 4 + i] = n;
                } else {
                    ac[c][i] = [0; 16];
                }
            }
        }
        self.g.add_colour(x, y, qc, dc, ac);
    }

    /// Write the numbers of small block `i`, from position `from` on.
    fn small(&mut self, x: usize, y: usize, i: usize, b: &Block, from: usize) -> u8 {
        let full = self.g.full(x, y, i);
        let mut line = [0i32; 16];
        let n = 16 - from;
        (0..n).for_each(|k| line[k] = b[ZIGZAG[k + from] as usize]);
        numbers(&mut self.bits, &line[..n], Some(full))
    }
}

/// Where small block (column, row) stands in the order they are written.
fn index(bx: usize, by: usize) -> usize {
    (by / 2 * 2 + bx / 2) * 4 + by % 2 * 2 + bx % 2
}

fn sad(a: &[u8], b: &[u8]) -> u32 {
    a.iter().zip(b).map(|(a, b)| a.abs_diff(*b) as u32).sum()
}

/// The square filled from above (0), from the left (1), or with the average of both (2).
fn guess(above: Option<&[u8]>, left: Option<&[u8; 16]>, n: usize, mode: u8) -> Option<[u8; 256]> {
    let mut g = [0; 256];
    match mode {
        0 => {
            let a = above?;
            (0..n).for_each(|r| g[r * n..][..n].copy_from_slice(&a[..n]));
        }
        1 => {
            let l = left?;
            (0..n).for_each(|r| g[r * n..][..n].fill(l[r]));
        }
        _ => {
            let sum = |v: &[u8]| v[..n].iter().map(|b| *b as u32).sum::<u32>();
            let n32 = n as u32;
            let v = match (above, left) {
                (Some(a), Some(l)) => (sum(a) + sum(l) + n32) / (2 * n32),
                (Some(a), None) => (sum(a) + n32 / 2) / n32,
                (None, Some(l)) => (sum(l) + n32 / 2) / n32,
                _ => 128,
            };
            g[..n * n].fill(v as u8);
        }
    }
    Some(g)
}

/// The average for colour, by quarters.
fn quarters(above: Option<&[u8]>, left: Option<&[u8; 16]>) -> [u8; 256] {
    let mut g = [0; 256];
    for q in 0..4 {
        let (qx, qy) = (q % 2 * 4, q / 2 * 4);
        let a = above.map(|a| a[qx..qx + 4].iter().map(|b| *b as u32).sum::<u32>());
        let l = left.map(|l| l[qy..qy + 4].iter().map(|b| *b as u32).sum::<u32>());
        // Off the diagonal one side counts more.
        let (a, l) = match q {
            1 if a.is_some() => (a, None),
            2 if l.is_some() => (None, l),
            _ => (a, l),
        };
        let v = match (a, l) {
            (Some(a), Some(l)) => (a + l + 4) / 8,
            (Some(s), None) | (None, Some(s)) => (s + 2) / 4,
            _ => 128,
        };
        (0..4).for_each(|r| g[(qy + r) * 8 + qx..][..4].fill(v as u8));
    }
    g
}

/// The four sums of a colour.
fn sums(b: &mut Bits, d: &[i32; 4]) {
    numbers(b, d, None);
}

/// The numbers of a block, last ones first. `full` says how full its neighbours are; none
/// for the sums of colour, which have a table of their own.
fn numbers(out: &mut Bits, line: &[i32], full: Option<u8>) -> u8 {
    let some: Vec<(usize, i32)> = line.iter().copied().enumerate().filter(|v| v.1 != 0).collect();
    let n = some.len();
    let ones = some.iter().rev().take(3).take_while(|v| v.1.abs() == 1).count();
    let at = n * 4 + ones;
    match full {
        None => out.put(DC_TOKEN[at] as u32, DC_TOKEN_LEN[at] as u32),
        Some(f) if f >= 8 => out.put(if n == 0 { 3 } else { ((n - 1) * 4 + ones) as u32 }, 6),
        Some(f) => {
            let t = TABLE[f as usize];
            out.put(TOKEN[t][at] as u32, TOKEN_LEN[t][at] as u32);
        }
    }
    if n == 0 {
        return 0;
    }
    some.iter().rev().take(ones).for_each(|v| out.put((v.1 < 0) as u32, 1));
    // Larger numbers make room for larger ones.
    let mut room = (n > 10 && ones < 3) as u32;
    for (k, v) in some.iter().rev().skip(ones).enumerate() {
        let mut code = if v.1 > 0 { 2 * v.1 - 2 } else { -2 * v.1 - 1 } as u32;
        // A one would have been counted with the others.
        if k == 0 && ones < 3 {
            code -= 2;
        }
        if room == 0 && code < 14 {
            out.put(1, code + 1);
        } else if room == 0 && code < 30 {
            out.put(1, 15);
            out.put(code - 14, 4);
        } else if room > 0 && code < 15 << room {
            out.put(1, (code >> room) + 1);
            out.put(code & ((1 << room) - 1), room);
        } else {
            let code = code - if room == 0 { 30 } else { 15 << room };
            // Longer and longer ones for what hardly ever comes.
            let mut more = 0;
            while code >= (1 << (13 + more)) - 4096 {
                more += 1;
            }
            out.put(1, 16 + more);
            out.put(code - if more > 0 { (1 << (12 + more)) - 4096 } else { 0 }, 12 + more);
        }
        if room == 0 {
            room = 1;
        }
        if v.1.unsigned_abs() > 3 << (room - 1) && room < 6 {
            room += 1;
        }
    }
    let mut zeros = some[n - 1].0 + 1 - n;
    if n < line.len() {
        match full {
            None => out.put(DC_ZEROS[n - 1][zeros] as u32, DC_ZEROS_LEN[n - 1][zeros] as u32),
            Some(_) => out.put(ZEROS[n - 1][zeros] as u32, ZEROS_LEN[n - 1][zeros] as u32),
        }
    }
    for k in (1..n).rev() {
        if zeros == 0 {
            break;
        }
        let run = some[k].0 - some[k - 1].0 - 1;
        let t = zeros.min(7) - 1;
        out.put(RUN[t][run] as u32, RUN_LEN[t][run] as u32);
        zeros -= run;
    }
    n as u8
}
