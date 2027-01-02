//! Turns lang/ja.tsv into a table that is searched without being read first.
include!("src/key.rs");

fn main() {
    println!("cargo:rerun-if-changed=lang/ja.tsv");
    println!("cargo:rerun-if-changed=src/key.rs");
    let file = std::fs::read_to_string("lang/ja.tsv").expect("lang/ja.tsv");
    let (mut list, mut text) = (Vec::new(), String::new());
    for l in file.lines().filter(|l| !l.is_empty()) {
        let w: Vec<&str> = l.split('\t').collect();
        let [zh, en, ja] = w[..] else { panic!("three columns: {l}") };
        let from = text.find(ja).unwrap_or(text.len());
        if from == text.len() {
            text += ja;
        }
        list.push((ja_key(zh, en), from, ja.len()));
    }
    list.sort_unstable();
    assert!(list.windows(2).all(|w| w[0].0 != w[1].0), "the same text twice in lang/ja.tsv");
    let rows: String = list.iter().map(|(k, a, n)| format!("({k}, {a}, {n}),")).collect();
    let out = format!("static JA: [(u32, u16, u16); {}] = [{rows}];\nstatic JA_TEXT: &str = {text:?};\n", list.len());
    std::fs::write(std::path::Path::new(&std::env::var("OUT_DIR").unwrap()).join("ja.rs"), out).unwrap();
}
