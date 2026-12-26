//! Just enough JSON for the partition table: parsing and string escaping.

use std::collections::BTreeMap;
use std::iter::Peekable;
use std::str::Chars;

#[derive(Clone, Debug, PartialEq)]
pub enum Json {
    Null,
    Bool(bool),
    Number(f64),
    String(String),
    Array(Vec<Json>),
    Object(BTreeMap<String, Json>),
}

impl Json {
    pub fn get(&self, key: &str) -> Option<&Json> {
        match self {
            Json::Object(map) => map.get(key),
            _ => None,
        }
    }

    pub fn as_str(&self) -> Option<&str> {
        match self {
            Json::String(s) => Some(s),
            _ => None,
        }
    }

    pub fn as_u64(&self) -> Option<u64> {
        match self {
            Json::Number(n) if *n >= 0.0 => Some(*n as u64),
            _ => None,
        }
    }

    pub fn as_array(&self) -> Option<&[Json]> {
        match self {
            Json::Array(a) => Some(a),
            _ => None,
        }
    }
}

pub fn quote(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            c if c < ' ' => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

pub fn parse(text: &str) -> Option<Json> {
    let mut chars = text.chars().peekable();
    let value = value(&mut chars, 0)?;
    skip(&mut chars);
    chars.next().is_none().then_some(value)
}

type Input<'a> = Peekable<Chars<'a>>;

fn skip(c: &mut Input) {
    while c.next_if(|c| c.is_whitespace()).is_some() {}
}

fn eat(c: &mut Input, want: char) -> Option<()> {
    skip(c);
    c.next_if_eq(&want).map(|_| ())
}

fn value(c: &mut Input, depth: u32) -> Option<Json> {
    if depth > 32 {
        return None;
    }
    skip(c);
    match *c.peek()? {
        '"' => string(c).map(Json::String),
        '[' => {
            c.next();
            let mut items = Vec::new();
            if eat(c, ']').is_some() {
                return Some(Json::Array(items));
            }
            loop {
                items.push(value(c, depth + 1)?);
                if eat(c, ',').is_none() {
                    eat(c, ']')?;
                    return Some(Json::Array(items));
                }
            }
        }
        '{' => {
            c.next();
            let mut map = BTreeMap::new();
            if eat(c, '}').is_some() {
                return Some(Json::Object(map));
            }
            loop {
                skip(c);
                let key = string(c)?;
                eat(c, ':')?;
                map.insert(key, value(c, depth + 1)?);
                if eat(c, ',').is_none() {
                    eat(c, '}')?;
                    return Some(Json::Object(map));
                }
            }
        }
        _ => {
            let mut word = String::new();
            while let Some(ch) = c.next_if(|c| c.is_ascii_alphanumeric() || "+-.".contains(*c)) {
                word.push(ch);
            }
            match word.as_str() {
                "null" => Some(Json::Null),
                "true" => Some(Json::Bool(true)),
                "false" => Some(Json::Bool(false)),
                w => w.parse().ok().filter(|n: &f64| n.is_finite()).map(Json::Number),
            }
        }
    }
}

fn string(c: &mut Input) -> Option<String> {
    c.next_if_eq(&'"')?;
    let mut out = String::new();
    loop {
        match c.next()? {
            '"' => return Some(out),
            '\\' => out.push(match c.next()? {
                'n' => '\n',
                't' => '\t',
                'r' => '\r',
                'b' => '\u{8}',
                'f' => '\u{c}',
                'u' => {
                    let hex: String = c.by_ref().take(4).collect();
                    char::from_u32(u32::from_str_radix(&hex, 16).ok()?)?
                }
                other => other,
            }),
            ch => out.push(ch),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_and_garbage() {
        let nasty = "a\"b\\c\n\u{e9}";
        let doc = format!("{{ \"k\": [1, {}, true, null], \"e\": {{}} }}", quote(nasty));
        let v = parse(&doc).unwrap();
        let items = v.get("k").unwrap().as_array().unwrap();
        assert_eq!(items[0].as_u64(), Some(1));
        assert_eq!(items[1].as_str(), Some(nasty));
        for bad in ["", "{", "[1,", "{\"a\" 1}", "[1] x", "nope", "\"\\u12"] {
            assert_eq!(parse(bad), None, "{bad}");
        }
        assert_eq!(parse(&"[".repeat(10_000)), None);
    }
}
