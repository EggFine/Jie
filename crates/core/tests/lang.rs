//! Every text of the interface is there in every language.
use jie_core::config::Config;
use jie_core::settings::{PAGES, Settings};
use jie_core::talk::model::SERVICES;
use jie_core::text::Fonts;
use jie_core::ui::{Lang, set_lang, tr};
use std::path::Path;

/// The text that begins here with a quotation mark, and what follows it.
fn quoted(t: &str) -> Option<(String, &str)> {
    let t = t.trim_start().strip_prefix('"')?;
    let (mut out, mut it) = (String::new(), t.char_indices());
    while let Some((i, c)) = it.next() {
        match c {
            '"' => return Some((out, &t[i + 1..])),
            '\\' => match it.next()?.1 {
                'n' => out.push('\n'),
                c => out.push(c),
            },
            c => out.push(c),
        }
    }
    None
}

fn pair(t: &str) -> Option<(String, String)> {
    let (a, rest) = quoted(t)?;
    Some((a, quoted(rest.trim_start().strip_prefix(',')?)?.0))
}

fn sources(at: &Path, all: &mut String) {
    for f in std::fs::read_dir(at).unwrap() {
        let f = f.unwrap().path();
        if f.is_dir() {
            sources(&f, all);
        } else if f.extension().is_some_and(|e| e == "rs") {
            *all += &std::fs::read_to_string(f).unwrap();
        }
    }
}

fn marks(t: &str) -> Vec<String> {
    let mut m: Vec<String> = t.split('{').skip(1).filter_map(|p| Some(p.split_once('}')?.0.to_string())).collect();
    m.sort();
    m
}

#[test]
fn nothing_is_left_untranslated() {
    let here = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut code = String::new();
    sources(&here.join("src"), &mut code);
    sources(&here.join("../app/src"), &mut code);
    let file = std::fs::read_to_string(here.join("lang/ja.tsv")).unwrap();
    let there: Vec<(&str, &str, &str)> = file
        .lines()
        .map(|l| {
            let w: Vec<&str> = l.split('\t').collect();
            (w[0], w[1], w[2])
        })
        .collect();
    let used: Vec<(String, String)> =
        ["tr(", ", ("].iter().flat_map(|w| code.match_indices(w)).filter_map(|(i, w)| pair(&code[i + w.len()..])).collect();
    assert!(used.len() > 500);
    // No English beside it: only readers of Chinese are ever told.
    for (zh, en) in used.iter().filter(|u| !u.1.is_empty() && u.0.chars().any(|c| c as u32 > 0x2E80)) {
        assert!(there.iter().any(|t| t.0 == zh && t.1 == en), "not in lang/ja.tsv: {zh} | {en}");
    }
    for (zh, en, ja) in there {
        assert!(!ja.trim().is_empty() && (en.is_empty() || marks(zh) == marks(ja)), "{zh} | {ja}");
        assert!(code.contains(&zh.replace('\\', "\\\\")), "no longer used: {zh}");
    }
}

/// The language is one for the whole program, so this is one test.
#[test]
fn each_language_says_it_its_own_way() {
    let hi = || tr("识别文字和二维码", "Read text and QR codes");
    let said = Lang::ALL.map(|l| {
        set_lang(l);
        hi()
    });
    assert_eq!(said, ["识别文字和二维码", "辨識文字和QR碼", "文字と QR コードを読み取る", "Read text and QR codes"]);
    assert_eq!(["zh_CN.UTF-8", "zh_TW", "zh-Hant-HK", "zh-Hans-HK", "ja-JP", "en", "de"].map(Lang::read), {
        use Lang::*;
        [Some(Zh), Some(Hant), Some(Hant), Some(Zh), Some(Ja), Some(En), None]
    });
    let usual = ["/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc", "/usr/share/fonts/noto-cjk/NotoSansCJK-Regular.ttc"];
    let Some(d) = usual.iter().find_map(|f| std::fs::read(f).ok()) else { return };
    let f = Fonts::new([(&*d.leak(), 0)]);
    let mut bad = Vec::new();
    for l in Lang::ALL {
        set_lang(l);
        for service in std::iter::once("").chain(SERVICES.iter().map(|s| s.code)) {
            for page in PAGES {
                let mut c = Config { thumb: 6, ..Config::default() };
                (c.talks.on, c.talks.setup.service) = (!service.is_empty(), service.into());
                let mut s = Settings::new(1.0, c, page);
                for more in [false, true] {
                    s.more = more;
                    bad.extend(s.crowded(&f).into_iter().map(|t| format!("{l:?} {t}")));
                }
            }
        }
    }
    bad.sort();
    bad.dedup();
    assert!(bad.is_empty(), "{bad:#?}");
}
