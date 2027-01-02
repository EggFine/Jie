//! Shows every text of the interface in one of its languages: words zh-Hant|ja
use jie_core::ui::{Lang, set_lang, tr};

fn main() {
    set_lang(std::env::args().nth(1).and_then(|l| Lang::read(&l)).unwrap_or(Lang::Hant));
    for l in include_str!("../lang/ja.tsv").lines() {
        let mut w = l.split('\t');
        println!("{}", tr(w.next().unwrap_or(""), w.next().unwrap_or("")));
    }
}
