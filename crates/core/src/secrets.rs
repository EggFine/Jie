//! Finds what should not be passed on: addresses, phone numbers, card and
//! identity numbers, keys and passwords. Works on recognised text, so it
//! tolerates the blanks and look-alikes that come with it.

use std::ops::Range;

/// Places in `s` that hold something private, in order, never overlapping.
pub fn find(s: &str) -> Vec<Range<usize>> {
    let mut v = Vec::new();
    mails(s, &mut v);
    keys(s, &mut v);
    labelled(s, &mut v);
    numbers(s, &mut v);
    misread(s, &mut v);
    crate::order(&mut v, |r| crate::both(r.start as i32, -(r.end as i32)));
    let mut out: Vec<Range<usize>> = Vec::new();
    for r in v {
        match out.last_mut() {
            Some(l) if r.start < l.end => l.end = l.end.max(r.end),
            _ => out.push(r),
        }
    }
    out
}

fn mails(s: &str, out: &mut Vec<Range<usize>>) {
    let name = |c: char| c.is_ascii_alphanumeric() || "._%+-".contains(c);
    let host = |c: char| c.is_ascii_alphanumeric() || ".-".contains(c);
    for (at, _) in s.match_indices('@') {
        // A blank right before or after the sign is the recogniser's.
        let (l, r) = (s[..at].strip_suffix(' ').unwrap_or(&s[..at]), at + 1 + s[at + 1..].starts_with(' ') as usize);
        let back = |l: &str| l.len() - l.chars().rev().take_while(|c| name(*c)).count();
        let mut a = back(l);
        // Another one may stand behind a dot within the name.
        if a < l.len() && l[..a].ends_with(". ") {
            a = back(&l[..a - 1]);
        }
        let b = r + s[r..].chars().take_while(|c| host(*c)).count();
        // So is one after the last dot.
        let b = if s[r..b].ends_with('.') && s[b..].starts_with(" c") { b + 1 + s[b + 1..].chars().take_while(|c| host(*c)).count() } else { b };
        let domain = s[r..b].trim_end_matches(['.', '-']);
        // Names with a sign before them are not addresses, and nothing else has one inside.
        if l.len() - a >= 2 && domain.len() >= 3 || a < l.len() && domain.contains('.') {
            out.push(a..r + domain.len());
        }
    }
    // The sign is a hard one to read: a capital among small letters may have been one.
    for w in s.split_whitespace() {
        let t = w.trim_end_matches([',', ';', ')', '>', '.']);
        let c: Vec<char> = t.chars().collect();
        let odd = c.windows(3).filter(|c| c[0].is_ascii_lowercase() && "GQ©®".contains(c[1]) && c[2].is_ascii_lowercase()).count() == 1;
        if odd && [".com", ".cn", ".net", ".org", ".io", ".edu", ".me"].iter().any(|e| t.ends_with(e)) {
            let at = w.as_ptr() as usize - s.as_ptr() as usize;
            out.push(at..at + t.len());
        }
    }
}

const HEADS: [&str; 24] = [
    "sk-",
    "pk_live_",
    "sk_live_",
    "rk_live_",
    "ghp_",
    "gho_",
    "ghs_",
    "ghu_",
    "ghr_",
    "github_pat_",
    "glpat-",
    "xoxb-",
    "xoxp-",
    "xoxa-",
    "xoxs-",
    "AKIA",
    "ASIA",
    "AIza",
    "ya29.",
    "eyJ",
    "hf_",
    "npm_",
    "pypi-",
    "LTAI",
];

fn keys(s: &str, out: &mut Vec<Range<usize>>) {
    // A recogniser may take a letter for one of another alphabet, or a dash for a long one.
    let in_key = |c: char| c.is_ascii_alphanumeric() || "_-./+=—–".contains(c) || (c.is_alphabetic() && (c as u32) < 0x0500);
    // Where a key that began further left ends so far: the recogniser likes to see blanks.
    let mut open = None;
    for w in s.split(|c: char| !in_key(c)) {
        let from = w.as_ptr() as usize - s.as_ptr() as usize;
        let t = w.trim_end_matches('.');
        let has = |f: fn(&u8) -> bool| t.as_bytes().iter().any(f);
        let more = open == Some(from) && t.len() >= 4 && has(u8::is_ascii_digit) && has(u8::is_ascii_alphabetic);
        let head = HEADS.iter().find(|h| t.starts_with(**h)).is_some_and(|h| t.len() >= h.len() + 4);
        if more || head || is_random(t) {
            out.push(from..from + t.len());
            open = Some(from + t.len() + 1);
        }
    }
    if let Some(i) = s.find("PRIVATE KEY") {
        out.push(s[..i].find('-').unwrap_or(i)..s.len());
    }
}

/// Long, and mixed the way no word or path is.
fn is_random(t: &str) -> bool {
    if t.len() < 24 || t.contains("//") || t.matches(['/', '.']).count() > 2 {
        return false;
    }
    let body: Vec<char> = t.chars().filter(|c| c.is_ascii_alphanumeric()).collect();
    let n = |f: fn(&char) -> bool| body.iter().filter(|c| f(c)).count();
    let (up, low, num) = (n(char::is_ascii_uppercase), n(char::is_ascii_lowercase), n(char::is_ascii_digit));
    let hex = body.iter().all(char::is_ascii_hexdigit);
    if hex {
        return num >= 4 && num < body.len() && body.len() >= 32;
    }
    // How often the kind of character changes from one to the next.
    let kind = |c: &char| c.is_ascii_uppercase() as u8 + 2 * c.is_ascii_digit() as u8;
    let turns = body.windows(2).filter(|w| kind(&w[0]) != kind(&w[1])).count();
    num >= 3 && up >= 3 && low >= 3 && turns * 4 >= body.len()
}

const LABELS: [&str; 24] = [
    "password",
    "passwd",
    "pwd",
    "passcode",
    "secret",
    "api key",
    "apikey",
    "api_key",
    "access key",
    "access_token",
    "token",
    "密码",
    "口令",
    "密钥",
    "私钥",
    "验证码",
    "密碼",
    "驗證碼",
    "パスワード",
    "pin",
    "mail",
    "邮箱",
    "邮件",
    "郵箱",
];

/// What follows "password:" and the like.
fn labelled(s: &str, out: &mut Vec<Range<usize>>) {
    let low = s.to_ascii_lowercase();
    for l in LABELS {
        for (at, _) in low.match_indices(l) {
            if low[..at].ends_with(|c: char| c.is_ascii_alphanumeric()) {
                continue;
            }
            let rest = &s[at + l.len()..];
            let t = rest.trim_start_matches(['"', '\'', ' ']);
            let Some(t) = t.strip_prefix([':', '：', '=']).or(t.strip_prefix("是 ")) else { continue };
            let v = t.trim_start_matches([' ', '"', '\'']);
            let mail = l == "mail" || l.contains('邮') || l.contains('郵');
            let n = v.find(|c: char| c.is_whitespace() && !mail || "\"',;，；。".contains(c)).unwrap_or(v.len());
            let from = s.len() - v.len();
            // Dots stand for a password that is hidden already.
            if n >= 3 && !v[..n].chars().all(|c| !c.is_alphanumeric()) {
                out.push(from..from + n);
            }
        }
    }
}

/// Phone, card and identity numbers.
fn numbers(s: &str, out: &mut Vec<Range<usize>>) {
    let b = s.as_bytes();
    let mut i = 0;
    while i < b.len() {
        let start = i;
        let head = b[i].is_ascii_digit() || b[i] == b'+' || b[i] == b'(';
        let word = start > 0 && (b[start - 1].is_ascii_alphanumeric() || matches!(b[start - 1], b'.' | b'_' | b'-' | b'/' | b'#' | b'$'));
        if !head || word {
            // Leave the rest of a word alone.
            let inside = word && b[i].is_ascii_alphanumeric();
            i += 1;
            while inside && i < b.len() && b[i].is_ascii_alphanumeric() {
                i += 1;
            }
            continue;
        }
        // Groups of digits with at most one sign and one blank between them.
        let (mut groups, mut seps): (Vec<Range<usize>>, Vec<u8>) = (Vec::new(), Vec::new());
        while i < b.len() {
            if b[i].is_ascii_digit() {
                let g = i;
                while i < b.len() && b[i].is_ascii_digit() {
                    i += 1;
                }
                groups.push(g..i);
            }
            let sep = i;
            while i < b.len() && matches!(b[i], b' ' | b'-' | b'(' | b')' | b'+') && i - sep < 2 {
                i += 1;
            }
            if i >= b.len() || !b[i].is_ascii_digit() {
                i = groups.last().map_or(i.max(start + 1), |g| g.end);
                break;
            }
            seps.push(if sep == i { 0 } else { b[sep] });
        }
        let Some(last) = groups.last() else { continue };
        let end = last.end;
        let digits: Vec<u8> = b[start..end].iter().filter(|c| c.is_ascii_digit()).map(|c| c - b'0').collect();
        let tail = b.get(end).copied().unwrap_or(b' ');
        if tail.is_ascii_alphabetic() && !(digits.len() == 17 && (tail | 32) == b'x')
            || (tail == b'.' || tail == b'/') && b.get(end + 1).is_some_and(u8::is_ascii_digit)
        {
            continue;
        }
        let lens: Vec<usize> = groups.iter().map(|g| g.len()).collect();
        if digits.len() == 17 && (tail | 32) == b'x' && is_id(&digits, 10) {
            out.push(start..end + 1);
            i = end + 1;
        } else if digits.len() == 18 && is_id(&digits, digits[17]) || is_card(&digits, &lens) || is_phone(&b[start..end], &digits, &lens) {
            out.push(start..end);
        }
    }
}

/// Card and identity numbers in which the recogniser got a digit wrong, so that the check
/// sum does not help. Rather one too many than one left open.
fn misread(s: &str, out: &mut Vec<Range<usize>>) {
    let words: Vec<(usize, &str)> = s.split_whitespace().map(|w| (w.as_ptr() as usize - s.as_ptr() as usize, w)).collect();
    let digits = |w: &str| w.bytes().filter(u8::is_ascii_digit).count();
    for (at, w) in &words {
        let (n, d) = (w.chars().count(), digits(w));
        // A few letters that look like digits are among the digits.
        let alike = w.chars().all(|c| c.is_ascii_digit() || "OoDlI|ZzSsBXx#".contains(c));
        if (15..=19).contains(&n) && alike && d < n && d + 3 >= n && matches!(w.as_bytes()[0], b'1'..=b'6') {
            out.push(*at..at + w.len());
        }
    }
    // Four groups of about four, the last of a longer number too.
    let group = |w: &str| (3..=6).contains(&w.chars().count()) && digits(w) >= 3 && w.chars().count() - digits(w) <= 1;
    for run in words.windows(4) {
        let first = run[0].1.as_bytes();
        let years = run.iter().all(|w| w.1.starts_with("20") || w.1.starts_with("19"));
        if run.iter().all(|w| group(w.1)) && matches!(first[0], b'3'..=b'6') && first.len() == 4 && !years {
            out.push(run[0].0..run[3].0 + run[3].1.len());
        }
    }
    // A long number that says itself that it is a card, however it was read.
    for (i, (_, w)) in words.iter().enumerate() {
        let low = w.to_lowercase();
        if low.starts_with("card") || ["卡号", "银行卡", "信用卡", "储蓄卡", "卡號"].iter().any(|l| w.contains(l)) {
            let after = words[i..].iter().skip(1).take_while(|w| digits(w.1) >= 3 && digits(w.1) + 2 >= w.1.chars().count());
            let (mut n, mut end, mut from) = (0, 0, None);
            for (at, w) in after {
                from = from.or(Some(*at));
                (n, end) = (n + digits(w), at + w.len());
            }
            if let Some(from) = from.filter(|_| (12..=21).contains(&n)) {
                out.push(from..end);
            }
        }
    }
}

/// Chinese identity number: a date in the middle and a check digit at the end.
fn is_id(d: &[u8], check: u8) -> bool {
    let n = |r: Range<usize>| d[r].iter().fold(0u32, |a, x| a * 10 + *x as u32);
    let (y, m, day) = (n(6..10), n(10..12), n(12..14));
    const K: [u32; 17] = [7, 9, 10, 5, 8, 4, 2, 1, 6, 3, 7, 9, 10, 5, 8, 4, 2];
    let sum: u32 = K.iter().zip(d).map(|(k, x)| k * *x as u32).sum();
    (1900..=2100).contains(&y) && (1..=12).contains(&m) && (1..=31).contains(&day) && (12 - sum % 11) % 11 == check as u32
}

fn is_card(d: &[u8], groups: &[usize]) -> bool {
    let n = d.len();
    let shape = groups.len() == 1 || groups.iter().all(|g| (3..=7).contains(g)) && groups.len() <= 5;
    // Each network's first digits; other long numbers pass the check sum one time in ten.
    let known = matches!(d[0], 3..=6) || d[0] == 2 && n == 16 || d[0] == 9 && n == 16;
    let luhn = |d: &[u8]| {
        let s: u32 = d.iter().rev().enumerate().map(|(i, x)| if i % 2 == 1 { (x * 2 / 10 + x * 2 % 10) as u32 } else { *x as u32 }).sum();
        s.is_multiple_of(10)
    };
    (13..=19).contains(&n) && shape && known && luhn(d) && d.iter().any(|x| *x != d[0])
}

fn is_phone(raw: &[u8], d: &[u8], groups: &[usize]) -> bool {
    let n = d.len();
    if raw[0] == b'+' || d.starts_with(&[0, 0]) && n >= 10 && raw.len() > n {
        return (8..=15).contains(&n);
    }
    // Chinese mobile, in one piece or in groups.
    let own = if n == 13 && d.starts_with(&[8, 6]) { &d[2..] } else { d };
    if own.len() == 11 && own[0] == 1 && own[1] >= 3 {
        return groups.len() == 1 || matches!(groups, [3, 4, 4] | [3, 8] | [3, 3, 5] | [2, 11] | [2, 3, 4, 4]);
    }
    // Chinese landline and hot lines.
    if let [a, b] = groups
        && d[0] == 0
        && (3..=4).contains(a)
        && (7..=8).contains(b)
    {
        return true;
    }
    if matches!(groups, [3, 3, 4] | [3, 4, 3]) && matches!(d[..3], [4, 0, 0] | [8, 0, 0]) {
        return true;
    }
    // American, in its usual dress only.
    let usual = match groups {
        [3, 3, 4] => true,
        [1, 3, 3, 4] => d[0] == 1,
        _ => false,
    };
    // Others that start with a zero and have several groups, as in Europe and Japan.
    usual && d[n - 10] >= 2 || d[0] == 0 && groups.len() >= 3 && (9..=11).contains(&n) && groups.iter().all(|g| *g >= 2)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hits(s: &str) -> Vec<&str> {
        find(s).into_iter().map(|r| &s[r]).collect()
    }

    #[test]
    fn finds_what_is_private() {
        assert_eq!(hits("写信给 zhang.san+a@example.com.cn。"), ["zhang.san+a@example.com.cn"]);
        assert_eq!(hits("mail: bob @example.org, thanks"), ["bob @example.org"]);
        assert_eq!(hits("电话 138 0013 8000 或 010-62345678"), ["138 0013 8000", "010-62345678"]);
        assert_eq!(hits("手机13800138000，转"), ["13800138000"]);
        assert_eq!(hits("Call +1 (415) 555-0132 now"), ["+1 (415) 555-0132"]);
        assert_eq!(hits("(415) 555-0132"), ["(415) 555-0132"]);
        assert_eq!(hits("03-3123-4567"), ["03-3123-4567"]);
        assert_eq!(hits("400-810-8888"), ["400-810-8888"]);
        assert_eq!(hits("4111 1111 1111 1111"), ["4111 1111 1111 1111"]);
        assert_eq!(hits("编号 6222021234567890127"), [] as [&str; 0]);
        assert_eq!(hits("卡号 6222021234567890127"), ["6222021234567890127"]);
        assert_eq!(hits("11010519491231002X"), ["11010519491231002X"]);
        assert_eq!(hits("key sk-proj-abcdEFGH1234ijklMNOP"), ["sk-proj-abcdEFGH1234ijklMNOP"]);
        assert_eq!(hits("AKIAIOSFODNN7EXAMPLE"), ["AKIAIOSFODNN7EXAMPLE"]);
        assert_eq!(hits("密码：hunter2024"), ["hunter2024"]);
        assert_eq!(hits("API_KEY=\"q9Xk\""), ["q9Xk"]);
        assert_eq!(hits("-----BEGIN RSA PRIVATE KEY-----"), ["-----BEGIN RSA PRIVATE KEY-----"]);
    }

    #[test]
    fn finds_it_when_it_was_read_wrong() {
        assert_eq!(hits("Card 4111 #1111 #1111 41111"), ["4111 #1111 #1111 41111"]);
        assert_eq!(hits("Card 4111 1111 #12111 #1111"), ["4111 1111 #12111 #1111"]);
        assert_eq!(hits("Card 4111 1111 111 1111, due"), ["4111 1111 111 1111,"]);
        assert_eq!(hits("Mail: Lin. xiaoyuGexample. com"), ["Lin. xiaoyuGexample. com"]);
        assert_eq!(hits("ask lin@example. com today"), ["lin@example. com"]);
        assert_eq!(hits("写给 xiaoyuGexample.com 吧"), ["xiaoyuGexample.com"]);
        assert_eq!(hits("Lin. xiaoyu@example."), ["Lin. xiaoyu@example"]);
        assert_eq!(hits("身份证 11010519491231OO2X"), ["11010519491231OO2X"]);
        assert_eq!(hits("Phone 13812345678"), ["13812345678"]);
        assert_eq!(hits("key sk-proj-Ab3dEf6h Ij9kLm2nOp5qRs8tUv1w and so on"), ["sk-proj-Ab3dEf6h", "Ij9kLm2nOp5qRs8tUv1w"]);
        assert!(hits("2021 2022 2023 2024").is_empty());
    }

    #[test]
    fn leaves_the_rest_alone() {
        for s in [
            "2027-01-02 14:05:09",
            "1920 × 1080",
            "Version 10.0.22631.4460",
            "192.168.1.100",
            "订单 20270102140509123",
            "$1,234,567.00",
            "@someone said hi",
            "/usr/lib/x86_64-linux-gnu/libwayland-client.so.0",
            "com.example.application.MainActivity",
            "0.1.2 (4567) 2026",
            "password: ••••••••",
            "1234 5678",
            "https://github.com/EggFine/Jie/actions/runs/53223822778",
            "MAX_IMAGE_DIMENSION_2D_ARRAY_LAYERS",
        ] {
            assert_eq!(hits(s), [] as [&str; 0], "{s}");
        }
    }
}
