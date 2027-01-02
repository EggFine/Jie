pub mod annot;
pub mod bars;
pub mod canvas;
pub mod clear;
pub mod codec;
pub mod config;
pub mod cutter;
pub mod detect;
pub mod editor;
pub mod field;
pub mod film;
pub mod formats;
pub mod gallery;
pub mod geom;
pub mod image;
pub mod input;
pub mod look;
pub mod marks;
pub mod panels;
pub mod script;
pub mod secrets;
pub mod settings;
pub mod shelf;
pub mod stitch;
pub mod talk;
pub mod text;
pub mod ui;
pub mod webp;
pub mod words;

/// Sort by a number, equal ones staying as they were. One routine for everything: the
/// standard library's brings several KB along for every new type.
pub fn order<T>(v: &mut [T], key: impl Fn(&T) -> i64) {
    let mut from: Vec<(i64, usize)> = v.iter().enumerate().map(|(i, t)| (key(t), i)).collect();
    from.sort_unstable();
    for i in 0..v.len() {
        // What belongs here may have been moved on by an earlier swap.
        let mut j = from[i].1;
        while j < i {
            j = from[j].1;
        }
        v.swap(i, j);
    }
}

/// Two numbers as one key: first by `a`, then by `b`.
pub fn both(a: i32, b: i32) -> i64 {
    ((a as i64) << 32) + b as i64
}

#[cfg(test)]
mod tests {
    #[test]
    fn things_get_in_order() {
        let mut n = 7u64;
        for len in 0..60 {
            let mut v: Vec<(i32, usize)> = (0..len)
                .map(|i| {
                    n = n.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                    ((n >> 33) as i32 % 9 - 4, i)
                })
                .collect();
            let mut want = v.clone();
            want.sort();
            super::order(&mut v, |t| t.0 as i64);
            assert_eq!(v, want);
        }
        assert!(super::both(-1, 5) < super::both(0, -5) && super::both(2, -1) < super::both(2, 0));
    }
}
