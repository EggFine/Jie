//! As much JSON as it takes to ask a model and to understand what it says.

use std::fmt::Write;

#[derive(Clone, Debug, PartialEq)]
pub enum Json {
    Null,
    Bool(bool),
    /// As it was written: nothing here counts with them.
    Num(String),
    Str(String),
    List(Vec<Json>),
    Obj(Vec<(String, Json)>),
}

pub fn s(t: impl Into<String>) -> Json {
    Json::Str(t.into())
}

pub fn n(v: impl ToString) -> Json {
    Json::Num(v.to_string())
}

pub fn obj<const N: usize>(all: [(&str, Json); N]) -> Json {
    Json::Obj(all.into_iter().map(|(k, v)| (k.to_string(), v)).collect())
}

impl Json {
    /// A whole text, or nothing.
    pub fn parse(t: &str) -> Option<Json> {
        let mut r = Reader { t, at: 0 };
        let v = r.value(0)?;
        r.space();
        (r.at == t.len()).then_some(v)
    }

    /// The value that begins here, and where it ends. Text may follow.
    pub fn first(t: &str) -> Option<(Json, usize)> {
        let mut r = Reader { t, at: 0 };
        let v = r.value(0)?;
        Some((v, r.at))
    }

    pub fn get(&self, key: &str) -> Option<&Json> {
        match self {
            Json::Obj(o) => o.iter().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }

    /// Several steps at once, "choices.0.delta": numbers go into lists.
    pub fn at(&self, path: &str) -> Option<&Json> {
        path.split('.').try_fold(self, |v, k| match v {
            Json::List(l) => l.get(k.parse::<usize>().ok()?),
            _ => v.get(k),
        })
    }

    pub fn str(&self) -> Option<&str> {
        if let Json::Str(s) = self { Some(s) } else { None }
    }

    pub fn text(&self, path: &str) -> Option<&str> {
        self.at(path)?.str()
    }

    pub fn int(&self) -> Option<i64> {
        match self {
            Json::Num(n) => n.parse().ok().or_else(|| n.parse::<f64>().ok().map(|v| v as i64)),
            // Models put numbers into quotes now and then.
            Json::Str(s) => s.trim().parse().ok(),
            _ => None,
        }
    }

    pub fn list(&self) -> &[Json] {
        if let Json::List(l) = self { l } else { &[] }
    }

    /// Put a value in, in place of one of the same name. `Null` takes it out.
    pub fn set(&mut self, key: &str, v: Json) {
        let Json::Obj(o) = self else { return };
        let at = o.iter().position(|(k, _)| k == key);
        match (at, v) {
            (Some(i), Json::Null) => _ = o.remove(i),
            (None, Json::Null) => {}
            (Some(i), v) => o[i].1 = v,
            (None, v) => o.push((key.to_string(), v)),
        }
    }

    /// Everything of the other one on top of this one.
    pub fn merge(&mut self, o: Json) {
        let Json::Obj(o) = o else { return };
        for (k, v) in o {
            match (self.get(&k).is_some_and(|m| matches!(m, Json::Obj(_))), v) {
                (true, v @ Json::Obj(_)) => {
                    if let Json::Obj(all) = self
                        && let Some(m) = all.iter_mut().find(|m| m.0 == k)
                    {
                        m.1.merge(v);
                    }
                }
                (_, v) => self.set(&k, v),
            }
        }
    }

    pub fn write(&self) -> String {
        let mut out = String::new();
        self.put(&mut out);
        out
    }

    fn put(&self, out: &mut String) {
        match self {
            Json::Null => out.push_str("null"),
            Json::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
            Json::Num(n) => out.push_str(n),
            Json::Str(s) => quote(s, out),
            Json::List(l) => {
                out.push('[');
                for (i, v) in l.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    v.put(out);
                }
                out.push(']');
            }
            Json::Obj(o) => {
                out.push('{');
                for (i, (k, v)) in o.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    quote(k, out);
                    out.push(':');
                    v.put(out);
                }
                out.push('}');
            }
        }
    }
}

fn quote(s: &str, out: &mut String) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 32 => _ = write!(out, "\\u{:04x}", c as u32),
            c => out.push(c),
        }
    }
    out.push('"');
}

struct Reader<'a> {
    t: &'a str,
    at: usize,
}

impl Reader<'_> {
    fn peek(&self) -> Option<u8> {
        self.t.as_bytes().get(self.at).copied()
    }

    fn space(&mut self) {
        while matches!(self.peek(), Some(b' ' | b'\n' | b'\r' | b'\t')) {
            self.at += 1;
        }
    }

    fn eat(&mut self, c: u8) -> Option<()> {
        self.space();
        (self.peek()? == c).then(|| self.at += 1)
    }

    fn word(&mut self, w: &str, v: Json) -> Option<Json> {
        self.t[self.at..].starts_with(w).then(|| {
            self.at += w.len();
            v
        })
    }

    fn value(&mut self, deep: usize) -> Option<Json> {
        self.space();
        // An answer nested without end must not take the stack with it.
        if deep > 60 {
            return None;
        }
        match self.peek()? {
            b'{' => {
                self.at += 1;
                let mut o = Vec::new();
                if self.eat(b'}').is_some() {
                    return Some(Json::Obj(o));
                }
                loop {
                    self.space();
                    let k = self.string()?;
                    self.eat(b':')?;
                    o.push((k, self.value(deep + 1)?));
                    if self.eat(b',').is_none() {
                        self.eat(b'}')?;
                        return Some(Json::Obj(o));
                    }
                }
            }
            b'[' => {
                self.at += 1;
                let mut l = Vec::new();
                if self.eat(b']').is_some() {
                    return Some(Json::List(l));
                }
                loop {
                    l.push(self.value(deep + 1)?);
                    if self.eat(b',').is_none() {
                        self.eat(b']')?;
                        return Some(Json::List(l));
                    }
                }
            }
            b'"' => self.string().map(Json::Str),
            b't' => self.word("true", Json::Bool(true)),
            b'f' => self.word("false", Json::Bool(false)),
            b'n' => self.word("null", Json::Null),
            b'-' | b'0'..=b'9' => {
                let from = self.at;
                while matches!(self.peek(), Some(b'-' | b'+' | b'.' | b'e' | b'E' | b'0'..=b'9')) {
                    self.at += 1;
                }
                Some(Json::Num(self.t[from..self.at].into()))
            }
            _ => None,
        }
    }

    fn string(&mut self) -> Option<String> {
        if self.peek()? != b'"' {
            return None;
        }
        self.at += 1;
        let mut out = String::new();
        loop {
            let rest = &self.t[self.at..];
            let end = rest.find(['"', '\\'])?;
            out.push_str(&rest[..end]);
            self.at += end + 1;
            if rest.as_bytes()[end] == b'"' {
                return Some(out);
            }
            let c = self.peek()?;
            self.at += 1;
            out.push(match c {
                b'n' => '\n',
                b'r' => '\r',
                b't' => '\t',
                b'b' => '\u{8}',
                b'f' => '\u{c}',
                b'u' => self.code()?,
                b'"' | b'\\' | b'/' => c as char,
                _ => return None,
            });
        }
    }

    fn hex(&mut self) -> Option<u32> {
        let v = u32::from_str_radix(self.t.get(self.at..self.at + 4)?, 16).ok()?;
        self.at += 4;
        Some(v)
    }

    fn code(&mut self) -> Option<char> {
        let a = self.hex()?;
        if (0xD800..0xDC00).contains(&a) && self.t[self.at..].starts_with("\\u") {
            let back = self.at;
            self.at += 2;
            let b = self.hex()?;
            if (0xDC00..0xE000).contains(&b) {
                return char::from_u32(0x10000 + ((a - 0xD800) << 10) + (b - 0xDC00));
            }
            self.at = back;
        }
        Some(char::from_u32(a).unwrap_or('\u{FFFD}'))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn there_and_back() {
        let t = r#"{"a":[1,-2.5e3,true,null,"x\"\\\n\u4f60\ud83d\ude00"],"b":{"c":""}}"#;
        let v = Json::parse(t).unwrap();
        assert_eq!(v.text("a.4"), Some("x\"\\\n你😀"));
        assert_eq!(v.at("a.1").unwrap().int(), Some(-2500));
        assert_eq!(Json::parse(&v.write()).unwrap(), v);
        assert_eq!(v.text("b.c"), Some(""));
        for bad in ["", "{", "[1,]", "{\"a\"}", "\"\\x\"", "1 2", "tru", "\"\\ud83d\"x", "{\"a\":1}}"] {
            assert!(Json::parse(bad).is_none(), "{bad}");
        }
        assert!(Json::parse(&"[".repeat(5000)).is_none());
        assert_eq!(Json::first("{\"a\":1} and more").unwrap().1, 7);
    }

    #[test]
    fn one_on_top_of_another() {
        let mut v = obj([("model", s("m")), ("think", obj([("on", Json::Bool(true))])), ("t", n(1))]);
        v.merge(Json::parse(r#"{"think":{"depth":2},"t":null,"new":[1]}"#).unwrap());
        assert_eq!(v.write(), r#"{"model":"m","think":{"on":true,"depth":2},"new":[1]}"#);
    }
}
