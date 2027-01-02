//! Languages: what they are called, which one a text is in, and what in it is nobody's
//! language and stays.

use super::hans;
use std::ops::Range;

/// Code, its own name, its English name. The models get the English one.
pub const TONGUES: [(&str, &str, &str); 21] = [
    ("zh-Hans", "简体中文", "Simplified Chinese"),
    ("zh-Hant", "繁體中文", "Traditional Chinese as written in Taiwan"),
    ("en", "English", "English"),
    ("ja", "日本語", "Japanese"),
    ("ko", "한국어", "Korean"),
    ("fr", "Français", "French"),
    ("de", "Deutsch", "German"),
    ("es", "Español", "Spanish"),
    ("pt", "Português", "Portuguese"),
    ("it", "Italiano", "Italian"),
    ("ru", "Русский", "Russian"),
    ("uk", "Українська", "Ukrainian"),
    ("pl", "Polski", "Polish"),
    ("nl", "Nederlands", "Dutch"),
    ("tr", "Türkçe", "Turkish"),
    ("vi", "Tiếng Việt", "Vietnamese"),
    ("id", "Bahasa Indonesia", "Indonesian"),
    ("th", "ไทย", "Thai"),
    ("ar", "العربية", "Arabic"),
    ("hi", "हिन्दी", "Hindi"),
    ("sv", "Svenska", "Swedish"),
];

pub fn name(code: &str) -> &'static str {
    TONGUES.iter().find(|t| t.0 == code).map_or("English", |t| t.1)
}

pub fn english(code: &str) -> &'static str {
    TONGUES.iter().find(|t| t.0 == code).map_or("English", |t| t.2)
}

/// Words that give a language of Latin letters away.
const SMALL: [(&str, &str); 11] = [
    ("en", "the and of to is in for you your with are this that on not it be or from can will have as by at an all new more"),
    ("fr", "le la les des et est une vous pour dans que qui pas sur avec votre du au ce ne sont plus en aux nous"),
    ("de", "der die das und ist nicht mit sie ein eine für auf den zu von werden im ihre oder dem sind wird als auch"),
    ("es", "el la los las y es una para por con que su del se no en al como más está son sus"),
    ("pt", "o os as e é uma para por com que seu do da não em ao como mais está são você dos das"),
    ("it", "il lo gli e è una per con che del della non in al come più sono di da tuo nel alla"),
    ("nl", "de het een en van is niet met voor op je dat te zijn uw aan of bij worden naar deze"),
    ("pl", "i w nie na się z do to jest że jak od po za przez dla są oraz lub tego"),
    ("tr", "ve bir bu için ile değil da de olarak çok daha var ne en gibi kadar sonra"),
    ("id", "dan yang di ke dari untuk dengan ini itu tidak anda pada adalah akan atau dalam"),
    ("sv", "och att det är som en på för med av inte den till har du om ett i kan"),
];

/// The language a text is in, where its letters or its words tell.
pub fn of(t: &str) -> Option<&'static str> {
    let mut n = [0usize; 9];
    for c in t.chars() {
        let i = match c as u32 {
            0x3040..=0x30FF => 1,
            0x3400..=0x9FFF | 0xF900..=0xFAFF => 0,
            0xAC00..=0xD7AF | 0x1100..=0x11FF => 2,
            0x400..=0x52F => 3,
            0xE00..=0xE7F => 4,
            0x600..=0x6FF => 5,
            0x900..=0x97F => 6,
            _ if c.is_alphabetic() => 7,
            _ => 8,
        };
        n[i] += 1;
    }
    // A letter of the east says as much as a few of the west.
    let east = (n[0] + n[1] + n[2]) * 9;
    if east > n[7] {
        return Some(match () {
            _ if n[1] * 8 > n[0] + n[1] => "ja",
            _ if n[2] * 2 > n[0] => "ko",
            _ => {
                let (s, f) = hans::leaning(t);
                if f > s { "zh-Hant" } else { "zh-Hans" }
            }
        });
    }
    let most = (3..8).max_by_key(|i| n[*i]).filter(|i| n[*i] > 0)?;
    match most {
        3 => Some(if t.contains(['і', 'ї', 'є', 'ґ', 'І', 'Ї', 'Є']) { "uk" } else { "ru" }),
        4 => Some("th"),
        5 => Some("ar"),
        6 => Some("hi"),
        _ => latin(t),
    }
}

fn latin(t: &str) -> Option<&'static str> {
    if t.contains(['ạ', 'ả', 'ấ', 'ầ', 'ậ', 'ắ', 'ế', 'ề', 'ệ', 'ọ', 'ố', 'ồ', 'ộ', 'ớ', 'ờ', 'ợ', 'ứ', 'ừ', 'ự', 'đ', 'ư', 'ơ'])
    {
        return Some("vi");
    }
    let low = t.to_lowercase();
    let words: Vec<&str> = low.split(|c: char| !c.is_alphabetic()).filter(|w| !w.is_empty()).collect();
    let score = |list: &str| words.iter().filter(|w| list.split(' ').any(|l| l == **w)).count();
    let all: Vec<(usize, &'static str)> = SMALL.iter().map(|s| (score(s.1), s.0)).collect();
    let best = *all.iter().max_by_key(|a| a.0)?;
    // Two that come close, or nothing known: nobody can tell.
    let close = all.iter().filter(|a| a.1 != best.1).any(|a| a.0 == best.0);
    (best.0 > 0 && !close && best.0 * 12 >= words.len()).then_some(best.1)
}

fn is_path(w: &str) -> bool {
    let drive = w.len() > 3 && w.as_bytes()[1] == b':' && w.as_bytes()[0].is_ascii_alphabetic() && matches!(w.as_bytes()[2], b'\\' | b'/');
    let parts = w.trim_matches('/').split('/').count();
    drive || w.starts_with("~/") || w.starts_with("./") || w.starts_with("\\\\") || w.starts_with('/') && parts >= 2 && !w.ends_with('.')
}

fn is_address(w: &str) -> bool {
    let low = w.to_ascii_lowercase();
    if low.contains("://") || low.starts_with("www.") {
        return true;
    }
    if let Some((a, b)) = w.split_once('@') {
        return !a.is_empty() && b.contains('.') && b.is_ascii();
    }
    // example.com/things, but not a sentence without its space.
    const ENDS: [&str; 16] = ["com", "org", "net", "io", "dev", "app", "cn", "ai", "co", "gov", "edu", "me", "tv", "xyz", "info", "jp"];
    let host = low.split(['/', ':', '?']).next().unwrap_or("");
    let mut parts = host.split('.');
    let end = parts.next_back().unwrap_or("");
    host.is_ascii()
        && ENDS.contains(&end)
        && parts.next_back().is_some_and(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_alphanumeric() || c == '-'))
}

/// Names out of programs: with underscores, dots, or capitals in the middle.
fn is_name(w: &str) -> bool {
    let ascii = w.is_ascii() && w.len() > 2;
    let ends = w.trim_end_matches("()");
    let plain = |c: char| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | '$' | ':');
    ascii
        && ends.chars().all(plain)
        && ends.contains(|c: char| c.is_ascii_alphabetic())
        && (w.ends_with("()")
            || ends.trim_matches('_').contains('_')
            || ends.starts_with("--") && ends.len() > 3
            || ends.contains("::")
            || ends.rsplit_once('.').is_some_and(|(a, b)| {
                !a.is_empty()
                    && (1..=5).contains(&b.len())
                    && b.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
                    && b.contains(|c: char| c.is_ascii_lowercase())
                    && !a.ends_with('.')
            }))
}

/// Ctrl+Shift+P, ⌘K, F5.
fn is_key(w: &str) -> bool {
    const KEYS: [&str; 14] = ["ctrl", "shift", "alt", "cmd", "win", "option", "control", "command", "super", "esc", "tab", "enter", "del", "fn"];
    let parts: Vec<&str> = w.split('+').collect();
    w.starts_with(['⌘', '⌥', '⇧', '⌃', '↩', '⎋'])
        || parts.len() > 1 && KEYS.contains(&parts[0].to_ascii_lowercase().as_str())
        || w.len() <= 3 && w.starts_with('F') && w[1..].parse::<u8>().is_ok()
}

/// A text cut at its marks, with the marks.
pub fn between(t: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut rest = t;
    while let Some(a) = rest.find('⟦') {
        let b = rest[a..].find('⟧').map_or(rest.len(), |b| a + b + '⟧'.len_utf8());
        out.extend([&rest[..a], &rest[a..b]]);
        rest = &rest[b..];
    }
    out.push(rest);
    out.retain(|p| !p.is_empty());
    out
}

/// What in a text stays as it is: addresses, paths, names of code, keys, and the words that
/// the user wants left alone.
pub fn fixed(t: &str, keep: &[&str]) -> Vec<Range<usize>> {
    let mut out: Vec<Range<usize>> = Vec::new();
    let mut add = |r: Range<usize>| {
        if !r.is_empty() && !out.iter().any(|o| o.start < r.end && r.start < o.end) {
            out.push(r);
        }
    };
    for k in keep.iter().filter(|k| !k.is_empty()) {
        for (i, _) in t.match_indices(k) {
            let word = |c: Option<char>| c.is_some_and(|c| c.is_ascii_alphanumeric());
            let inside = k.starts_with(|c: char| c.is_ascii_alphanumeric()) && word(t[..i].chars().next_back())
                || k.ends_with(|c: char| c.is_ascii_alphanumeric()) && word(t[i + k.len()..].chars().next());
            if !inside {
                add(i..i + k.len());
            }
        }
    }
    // Words of one script; Chinese has no spaces around an address.
    let mut from = None;
    let plain = |c: char| !c.is_whitespace() && (c as u32) < 0x2E80 || matches!(c, '⌘' | '⌥' | '⇧' | '⌃');
    for (i, c) in t.char_indices().chain([(t.len(), ' ')]) {
        match (plain(c), from) {
            (true, None) => from = Some(i),
            (false, Some(a)) => {
                from = None;
                let w = &t[a..i];
                let left = w.len() - w.trim_start_matches(['(', '[', '{', '"', '\'', '“', '‘', '<', '`']).len();
                let w = w[left..].trim_end_matches([')', ']', '}', '"', '\'', '”', '’', '>', ',', '.', ';', ':', '!', '?', '`']);
                let whole = if t[a + left + w.len()..].starts_with(')') && w.ends_with('(') { w.len() + 1 } else { w.len() };
                let w = &t[a + left..a + left + whole];
                if is_address(w) || is_path(w) || is_name(w) || is_key(w) {
                    add(a + left..a + left + w.len());
                }
            }
            _ => {}
        }
    }
    crate::order(&mut out, |r| r.start as i64);
    out
}

/// Whether anything is left to translate once the fixed parts are gone.
pub fn has_words(t: &str, keep: &[&str]) -> bool {
    let fixed = fixed(t, keep);
    let loose = t.char_indices().filter(|(i, _)| !fixed.iter().any(|f| f.contains(i)));
    let (mut west, mut east) = (0, 0);
    for (_, c) in loose.filter(|c| c.1.is_alphabetic()) {
        if c as u32 >= 0x2E80 { east += 1 } else { west += 1 }
    }
    // A stray letter is an icon that was read as one, or a unit.
    east > 0 || west > 1
}

/// Parts of a text as marks that a translator leaves alone.
pub fn shield(t: &str, parts: &[Range<usize>]) -> (String, Vec<String>) {
    let (mut out, mut kept, mut at) = (String::new(), Vec::new(), 0);
    for r in parts {
        out.push_str(&t[at..r.start]);
        kept.push(t[r.clone()].to_string());
        out.push_str(&format!("⟦{}⟧", kept.len()));
        at = r.end;
    }
    out.push_str(&t[at..]);
    (out, kept)
}

/// The parts back in their places. Nothing where one of them got lost.
pub fn unshield(t: &str, kept: &[String]) -> Option<String> {
    let mut out = t.to_string();
    for (i, k) in kept.iter().enumerate() {
        let mark = format!("⟦{}⟧", i + 1);
        if !out.contains(&mark) {
            return None;
        }
        out = out.replace(&mark, k);
    }
    (!out.contains('⟦')).then_some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_text_is_cut_at_its_marks() {
        assert_eq!(between("Ask ⟦1⟧ or ⟦2⟧"), ["Ask ", "⟦1⟧", " or ", "⟦2⟧"]);
        assert_eq!(between("plain"), ["plain"]);
    }

    #[test]
    fn a_text_tells_its_language() {
        for (t, want) in [
            ("打开文件夹里的图片", Some("zh-Hans")),
            ("開啟資料夾裡的圖片", Some("zh-Hant")),
            ("フォルダを開く", Some("ja")),
            ("設定を変更する", Some("ja")),
            ("폴더 열기", Some("ko")),
            ("Open the folder with your pictures", Some("en")),
            ("Ouvrir le dossier avec les images", Some("fr")),
            ("Öffnen Sie den Ordner und wählen Sie ein Bild", Some("de")),
            ("Откройте папку", Some("ru")),
            ("Відкрийте теку з її вмістом", Some("uk")),
            ("Mở thư mục", Some("vi")),
            ("Aurora", None),
            ("42", None),
            ("安装 Visual Studio Code", Some("zh-Hans")),
        ] {
            assert_eq!(of(t), want, "{t}");
        }
    }

    #[test]
    fn what_stays() {
        let parts = |t: &str| fixed(t, &["Aurora"]).into_iter().map(|r| t[r].to_string()).collect::<Vec<_>>();
        assert_eq!(parts("Open https://a.b/c?d=1, or mail me@site.org."), ["https://a.b/c?d=1", "me@site.org"]);
        assert_eq!(parts("把 C:\\a\\b.txt 放进 ~/docs 再按Ctrl+S保存"), ["C:\\a\\b.txt", "~/docs", "Ctrl+S"]);
        assert_eq!(parts("Call read_text() in main.rs with --fast"), ["read_text()", "main.rs", "--fast"]);
        assert_eq!(parts("Aurora is not Auroras. It ends here.Next"), ["Aurora"]);
        assert_eq!(parts("see docs.rs/jie or github.com"), ["github.com"]);
        assert_eq!(parts("Either and/or both. 3.5 mm, v1.2"), Vec::<String>::new());
        assert!(!has_words("https://a.b", &[]) && !has_words("12:30", &[]) && !has_words("F5", &[]) && !has_words("Q", &[]));
        assert!(has_words("Save", &[]) && has_words("存", &[]) && has_words("Open main.rs", &[]));
    }

    #[test]
    fn marks_come_back() {
        let (t, k) = shield("Put main.rs into ~/src now", &[4..11, 17..22]);
        assert_eq!(t, "Put ⟦1⟧ into ⟦2⟧ now");
        assert_eq!(unshield("现在把 ⟦1⟧ 放进 ⟦2⟧", &k).as_deref(), Some("现在把 main.rs 放进 ~/src"));
        assert_eq!(unshield("现在把 ⟦1⟧ 放好", &k), None);
    }
}
