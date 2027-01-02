//! Writing that is more than letters in a row: scripts whose letters join or stack, and
//! scripts that run from right to left.

/// The script of a letter that only looks right next to its neighbours, as a number.
pub fn joined(c: char) -> Option<u32> {
    Some(match c as u32 {
        // Digits of Arabic run from left to right and stand alone.
        0x0660..=0x0669 | 0x06F0..=0x06F9 => return None,
        0x0590..=0x05FF | 0xFB1D..=0xFB4F => 1,
        0x0600..=0x08FF | 0xFB50..=0xFDFF | 0xFE70..=0xFEFE => 2,
        n @ 0x0900..=0x0DFF => n >> 7,
        0x0E00..=0x0E7F => 3,
        0x0E80..=0x0EFF => 4,
        0x0F00..=0x0FFF => 5,
        0x1000..=0x109F => 6,
        0x1780..=0x17FF => 7,
        _ => return None,
    })
}

/// Sits on the letter before it.
fn rides(c: char) -> bool {
    matches!(c as u32, 0x0E31 | 0x0E33..=0x0E3A | 0x0E47..=0x0E4E | 0x0EB1 | 0x0EB3..=0x0EBC | 0x0EC8..=0x0ECE)
}

/// A Thai or Lao vowel written before its syllable: a place where a row may end.
pub fn begins(c: char) -> bool {
    matches!(c as u32, 0x0E40..=0x0E44 | 0x0EC0..=0x0EC4)
}

/// How many bytes of `t` have to be drawn as one; 0 where the first letter stands alone.
pub fn unit(t: &str) -> usize {
    let mut it = t.char_indices();
    let Some(script) = it.next().and_then(|(_, c)| joined(c)) else { return 0 };
    // Thai and Lao write without spaces. Their letters stack, but don't join.
    let single = matches!(script, 3 | 4);
    for (at, c) in it {
        let on = match joined(c) {
            Some(s) => s == script && (!single || rides(c)),
            None => matches!(c, '\u{200C}' | '\u{200D}'),
        };
        if !on {
            return at;
        }
    }
    t.len()
}

fn right(c: char) -> bool {
    matches!(joined(c), Some(1 | 2))
}

pub fn has_right(t: &str) -> bool {
    t.chars().any(right)
}

/// The text as a whole runs from right to left: its first word does.
pub fn runs_right(t: &str) -> bool {
    t.chars().find(|c| c.is_alphabetic()).is_some_and(right)
}

pub fn mirrored(c: char) -> Option<char> {
    const PAIRS: &str = "()[]{}<>«»‹›";
    let at = PAIRS.chars().position(|p| p == c)?;
    PAIRS.chars().nth(at ^ 1)
}

/// How deep each letter is nested: odd ones run from right to left. The common part of the
/// Unicode rules, without the marks that switch direction by hand.
pub fn levels(cs: &[char], back: bool) -> Vec<u8> {
    #[derive(Clone, Copy, PartialEq)]
    enum Kind {
        Left,
        Right,
        Digit,
        Other,
    }
    use Kind::*;
    let digit = |c: char| c.is_ascii_digit() || matches!(c as u32, 0x0660..=0x0669 | 0x06F0..=0x06F9);
    let mut kinds: Vec<Kind> = Vec::with_capacity(cs.len());
    let mut strong = if back { Right } else { Left };
    for (i, &c) in cs.iter().enumerate() {
        let inside = |c: char| matches!(c, '.' | ',' | ':' | '/' | '-') && i > 0 && digit(cs[i - 1]) && cs.get(i + 1).is_some_and(|&n| digit(n));
        let k = if right(c) {
            Right
        } else if digit(c) || inside(c) || c == '%' && i > 0 && digit(cs[i - 1]) {
            // A number after a word of Latin letters belongs to it.
            if strong == Left { Left } else { Digit }
        } else if c.is_alphabetic() {
            Left
        } else {
            Other
        };
        if matches!(k, Left | Right) {
            strong = k;
        }
        kinds.push(k);
    }
    let edge = if back { Right } else { Left };
    let level = |k: Kind| match (k, back) {
        (Left, false) => 0,
        (Right, _) => 1,
        (Left, true) | (Digit, _) => 2,
        (Other, _) => back as u8,
    };
    let mut out = vec![0; cs.len()];
    let mut i = 0;
    while i < cs.len() {
        if kinds[i] != Other {
            out[i] = level(kinds[i]);
            i += 1;
            continue;
        }
        let end = (i..cs.len()).find(|&n| kinds[n] != Other).unwrap_or(cs.len());
        let side = |k: Kind| if k == Digit { Right } else { k };
        let (a, b) = (if i == 0 { edge } else { side(kinds[i - 1]) }, kinds.get(end).map_or(edge, |&k| side(k)));
        out[i..end].fill(level(if a == b { a } else { Other }));
        i = end;
    }
    out
}

/// The order in which letters stand from left to right.
pub fn visual(levels: &[u8]) -> Vec<usize> {
    let mut out: Vec<usize> = (0..levels.len()).collect();
    for deep in (1..=levels.iter().copied().max().unwrap_or(0)).rev() {
        let mut i = 0;
        while i < out.len() {
            if levels[out[i]] < deep {
                i += 1;
                continue;
            }
            let end = (i..out.len()).find(|&n| levels[out[n]] < deep).unwrap_or(out.len());
            out[i..end].reverse();
            i = end;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seen(t: &str) -> String {
        let cs: Vec<char> = t.chars().collect();
        visual(&levels(&cs, runs_right(t))).into_iter().map(|i| cs[i]).collect()
    }

    #[test]
    fn words_from_right_to_left_keep_numbers_and_latin_words_readable() {
        // Hebrew stands in for both scripts that run to the left.
        assert_eq!(seen("אבג דה"), "הד גבא");
        assert_eq!(seen("אבג 12.5 דה"), "הד 12.5 גבא");
        assert_eq!(seen("אבג Jie 3.0 דה"), "הד Jie 3.0 גבא");
        assert_eq!(seen("open אבג דה now"), "open הד גבא now");
        assert_eq!(seen("אבג."), ".גבא");
        assert_eq!(seen("plain 12 text"), "plain 12 text");
    }

    #[test]
    fn letters_that_join_are_drawn_together() {
        assert_eq!(unit("سلام عليكم"), "سلام".len());
        assert_eq!(unit("हिन्दी।"), "हिन्दी।".len());
        // Thai goes syllable by syllable: a letter with what sits on it.
        assert_eq!(unit("ที่นี่"), "ที่".len());
        assert_eq!(unit("abc"), 0);
        assert_eq!(unit("٣"), 0);
    }
}
