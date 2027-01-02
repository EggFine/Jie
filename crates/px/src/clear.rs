//! Any screenshot as black on white. Recognisers were raised on paper: white words on a
//! blue button or a dark page are easy for eyes and hard for them.

use crate::image::{Image, luma};

/// Distance of two colours, the largest of the three.
fn far(a: u32, b: u32) -> u32 {
    let d = |s: u32| (a >> s & 255).abs_diff(b >> s & 255);
    d(0).max(d(8)).max(d(16))
}

/// Everything that is ground becomes white, and the rest as dark as it differs from it.
pub fn clear(img: &Image) -> Image {
    let (w, h) = (img.w as usize, img.h as usize);
    let px = &img.px;
    // Areas whose colour changes slowly or not at all.
    let mut area = vec![0u32; w * h];
    let mut ground: Vec<bool> = vec![false];
    let mut todo: Vec<u32> = Vec::new();
    for s in 0..w * h {
        if area[s] != 0 {
            continue;
        }
        let id = ground.len() as u32;
        let (mut part, mut edge) = (Vec::new(), false);
        todo.push(s as u32);
        area[s] = id;
        while let Some(i) = todo.pop() {
            part.push(i);
            let i = i as usize;
            let (x, y) = (i % w, i / w);
            edge |= x == 0 || y == 0 || x == w - 1 || y == h - 1;
            let mut go = |j: usize| {
                if area[j] == 0 && far(px[i], px[j]) <= 3 {
                    area[j] = id;
                    todo.push(j as u32);
                }
            };
            if x > 0 {
                go(i - 1);
            }
            if x + 1 < w {
                go(i + 1);
            }
            if y > 0 {
                go(i - w);
            }
            if y + 1 < h {
                go(i + w);
            }
        }
        ground.push(part.len() > 60 && is_ground(&mut part, w, edge));
    }
    // Every other pixel belongs to the ground that is nearest.
    let mut under: Vec<u32> = vec![0; w * h];
    let mut wave: Vec<u32> = Vec::new();
    for i in 0..w * h {
        if ground[area[i] as usize] {
            under[i] = px[i] | 0xFF00_0000;
            let (x, y) = (i % w, i / w);
            let beside = |j: usize| !ground[area[j] as usize];
            if x > 0 && beside(i - 1) || x + 1 < w && beside(i + 1) || y > 0 && beside(i - w) || y + 1 < h && beside(i + w) {
                wave.push(i as u32);
            }
        }
    }
    // On a photo there is none near: that is left for the recogniser to make out.
    for _ in 0..28 {
        let mut next = Vec::new();
        for i in wave {
            let i = i as usize;
            let (x, y) = (i % w, i / w);
            for (ok, j) in [(x > 0, i.wrapping_sub(1)), (x + 1 < w, i + 1), (y > 0, i.wrapping_sub(w)), (y + 1 < h, i + w)] {
                if ok && under[j] == 0 {
                    under[j] = under[i];
                    next.push(j as u32);
                }
            }
        }
        wave = next;
    }
    let out = (0..w * h).map(|i| {
        // Pale words count as much as strong ones.
        let v = if under[i] == 0 { luma(px[i]) } else { 255 - (far(px[i], under[i]) * 2).min(255) };
        0xFF00_0000 | v << 16 | v << 8 | v
    });
    Image { w: img.w, h: img.h, px: out.collect() }
}

/// Ground is wide and free: a stroke of a letter is as long as it is thick a few times over.
fn is_ground(part: &mut [u32], w: usize, edge: bool) -> bool {
    part.sort_unstable();
    // The longest run in each row.
    let (mut runs, mut run, mut best, mut row) = (Vec::new(), 0u32, 0u32, usize::MAX);
    for (k, i) in part.iter().enumerate() {
        let y = *i as usize / w;
        if y != row {
            if best > 0 {
                runs.push(best);
            }
            (row, run, best) = (y, 0, 0);
        }
        run = if k > 0 && part[k - 1] + 1 == *i && run > 0 { run + 1 } else { 1 };
        best = best.max(run);
    }
    runs.push(best);
    let at = |i: &u32| *i as usize % w;
    let (left, right) = (part.iter().map(at).min().unwrap_or(0), part.iter().map(at).max().unwrap_or(0));
    // A button is full, save for its words; a letter is mostly air.
    let full = part.len() * 100 >= (right - left + 1) * runs.len() * 62;
    let long = runs.iter().copied().max().unwrap_or(0);
    let many = runs.iter().filter(|r| **r * 5 >= long * 4).count() as u32;
    long >= 24 && many >= 3 && (long >= many * 6 && long >= 40 || long.min(many) >= 40 || edge && long >= 60 || full && runs.len() >= 14)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::canvas::Canvas;
    use crate::geom::{pt, rect};

    #[test]
    fn white_on_blue_reads_like_black_on_white() {
        let mut img = Image::filled(200, 100, 0xFFF0F0F0);
        let mut c = Canvas::on(&mut img, pt(0, 0));
        c.fill_rect(rect(20, 20, 120, 40), 0xFF2563EB);
        // An "I" on the button and another beside it.
        c.fill_rect(rect(70, 32, 4, 16), 0xFFFFFFFF);
        c.fill_rect(rect(170, 32, 4, 16), 0xFF333333);
        let out = clear(&img);
        let at = |x, y| out.get(x, y) & 255;
        assert_eq!((at(5, 5), at(30, 30), at(60, 40)), (255, 255, 255));
        assert!(at(71, 40) < 60 && at(171, 40) < 60);
    }
}
