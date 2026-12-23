//! A reader of JSON that keeps every scalar as written (no decoding, no float conversion) and
//! every object's keys in their order: the settings of an agent are written back as they were
//! (FR-AG-3), and what an agent tells is read without guesses (FR-AG-12, FR-AG-13).

/// A JSON value with its scalars as written.
#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Object(Vec<(String, Value)>),
    Array(Vec<Value>),
    /// A string with its quotes, a number, `true`, `false` or `null`, as in the source.
    Raw(String),
}

/// A JSON number as the grammar has it: `-?(0|[1-9][0-9]*)(.[0-9]+)?([eE][+-]?[0-9]+)?`.
fn number(w: &str) -> bool {
    let b = w.as_bytes();
    let mut i = usize::from(b.first() == Some(&b'-'));
    let digits = |i: &mut usize| {
        let start = *i;
        while b.get(*i).is_some_and(u8::is_ascii_digit) {
            *i += 1;
        }
        *i - start
    };
    match b.get(i) {
        Some(b'0') => i += 1,
        Some(b'1'..=b'9') => {
            digits(&mut i);
        }
        _ => return false,
    }
    if b.get(i) == Some(&b'.') {
        i += 1;
        if digits(&mut i) == 0 {
            return false;
        }
    }
    if matches!(b.get(i), Some(b'e' | b'E')) {
        i += 1;
        if matches!(b.get(i), Some(b'+' | b'-')) {
            i += 1;
        }
        if digits(&mut i) == 0 {
            return false;
        }
    }
    i == b.len()
}

/// The text of a string as written with its quotes (escapes undone; a lone surrogate is
/// U+FFFD).
pub fn decode(raw: &str) -> String {
    let inner = raw.strip_prefix('"').and_then(|r| r.strip_suffix('"')).unwrap_or(raw);
    let mut out = String::new();
    let mut units: Vec<u16> = Vec::new();
    let mut chars = inner.chars().peekable();
    let flush = |units: &mut Vec<u16>, out: &mut String| {
        out.push_str(&String::from_utf16_lossy(units));
        units.clear();
    };
    while let Some(c) = chars.next() {
        if c != '\\' {
            flush(&mut units, &mut out);
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('u') => {
                let hex: String = chars.by_ref().take(4).collect();
                if let Ok(u) = u16::from_str_radix(&hex, 16) {
                    units.push(u);
                }
                continue;
            }
            Some(e) => {
                flush(&mut units, &mut out);
                out.push(match e {
                    'b' => '\u{8}',
                    'f' => '\u{c}',
                    'n' => '\n',
                    'r' => '\r',
                    't' => '\t',
                    other => other,
                });
            }
            None => {}
        }
    }
    flush(&mut units, &mut out);
    out
}

/// `s` as a JSON string with its quotes, escaped.
pub fn quote(s: &str) -> String {
    let mut o = String::with_capacity(s.len() + 2);
    o.push('"');
    for ch in s.chars() {
        match ch {
            '"' => o.push_str("\\\""),
            '\\' => o.push_str("\\\\"),
            '\n' => o.push_str("\\n"),
            '\r' => o.push_str("\\r"),
            '\t' => o.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                o.push('\\');
                o.push_str(&format!("u{:04x}", c as u32));
            }
            c => o.push(c),
        }
    }
    o.push('"');
    o
}

struct Parser<'a> {
    s: &'a [u8],
    at: usize,
}

impl Parser<'_> {
    fn err(&self, what: &str) -> String {
        let line = self.s[..self.at.min(self.s.len())].iter().filter(|&&b| b == b'\n').count() + 1;
        format!("not JSON at line {line}: {what}")
    }

    fn space(&mut self) {
        while self.at < self.s.len() && matches!(self.s[self.at], b' ' | b'\t' | b'\n' | b'\r') {
            self.at += 1;
        }
    }

    fn value(&mut self, depth: usize) -> Result<Value, String> {
        if depth > 512 {
            return Err(self.err("nested too deep"));
        }
        self.space();
        match self.s.get(self.at) {
            Some(b'{') => {
                self.at += 1;
                let mut out = Vec::new();
                let mut keys = std::collections::HashSet::new();
                self.space();
                if self.s.get(self.at) == Some(&b'}') {
                    self.at += 1;
                    return Ok(Value::Object(out));
                }
                loop {
                    self.space();
                    if self.s.get(self.at) != Some(&b'"') {
                        return Err(self.err("a key in quotes expected"));
                    }
                    let key = self.string()?;
                    // Two values of one key: which one the agent reads is its own choice,
                    // and a change to the other would be lost. Looked up, not compared with
                    // every key before: a hook may bring an object of thousands.
                    if !keys.insert(decode(&key)) {
                        return Err(self.err(&format!("the key {key} twice in one object")));
                    }
                    self.space();
                    if self.s.get(self.at) != Some(&b':') {
                        return Err(self.err("':' expected"));
                    }
                    self.at += 1;
                    let v = self.value(depth + 1)?;
                    out.push((key, v));
                    self.space();
                    match self.s.get(self.at) {
                        Some(b',') => self.at += 1,
                        Some(b'}') => {
                            self.at += 1;
                            return Ok(Value::Object(out));
                        }
                        _ => return Err(self.err("',' or '}' expected")),
                    }
                }
            }
            Some(b'[') => {
                self.at += 1;
                let mut out = Vec::new();
                self.space();
                if self.s.get(self.at) == Some(&b']') {
                    self.at += 1;
                    return Ok(Value::Array(out));
                }
                loop {
                    out.push(self.value(depth + 1)?);
                    self.space();
                    match self.s.get(self.at) {
                        Some(b',') => self.at += 1,
                        Some(b']') => {
                            self.at += 1;
                            return Ok(Value::Array(out));
                        }
                        _ => return Err(self.err("',' or ']' expected")),
                    }
                }
            }
            Some(b'"') => self.string().map(Value::Raw),
            Some(_) => {
                let start = self.at;
                while self.at < self.s.len()
                    && !matches!(self.s[self.at], b',' | b'}' | b']' | b' ' | b'\t' | b'\n' | b'\r')
                {
                    self.at += 1;
                }
                let word = std::str::from_utf8(&self.s[start..self.at]).map_err(|_| self.err("not UTF-8"))?;
                if matches!(word, "true" | "false" | "null") || number(word) {
                    Ok(Value::Raw(word.to_string()))
                } else {
                    Err(self.err("a value expected"))
                }
            }
            None => Err(self.err("the file ends")),
        }
    }

    /// A string with its quotes, as written; escapes are checked, not decoded.
    fn string(&mut self) -> Result<String, String> {
        let start = self.at;
        self.at += 1;
        loop {
            match self.s.get(self.at) {
                None => return Err(self.err("a string does not end")),
                Some(b'"') => {
                    self.at += 1;
                    break;
                }
                Some(b'\\') => match self.s.get(self.at + 1) {
                    Some(b'"' | b'\\' | b'/' | b'b' | b'f' | b'n' | b'r' | b't') => self.at += 2,
                    Some(b'u')
                        if self
                            .s
                            .get(self.at + 2..self.at + 6)
                            .is_some_and(|h| h.iter().all(u8::is_ascii_hexdigit)) =>
                    {
                        self.at += 6
                    }
                    _ => return Err(self.err("a bad escape in a string")),
                },
                Some(&b) if b < 0x20 => return Err(self.err("a control character in a string")),
                Some(_) => self.at += 1,
            }
        }
        std::str::from_utf8(&self.s[start..self.at]).map(str::to_string).map_err(|_| self.err("not UTF-8"))
    }
}

pub fn parse(text: &str) -> Result<Value, String> {
    if text.starts_with('\u{feff}') {
        return Err("not JSON: it starts with a byte order mark".into());
    }
    let mut p = Parser { s: text.as_bytes(), at: 0 };
    let v = p.value(0)?;
    p.space();
    if p.at != p.s.len() {
        return Err(p.err("more after the value"));
    }
    Ok(v)
}

/// The value of `key` in an object's fields.
pub fn field<'a>(obj: &'a [(String, Value)], key: &str) -> Option<&'a Value> {
    obj.iter().find(|(name, _)| decode(name) == key).map(|(_, v)| v)
}
