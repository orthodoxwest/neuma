//! A recognizer for the JSON grammar shared by the core and wasm writer tests.
//! Consume a whole value, including the punctuation between values, without building a tree.

pub fn check(json: &str) {
    assert!(valid(json), "invalid JSON: {json}");
}

pub fn valid(json: &str) -> bool {
    let mut input = Json(json.as_bytes());
    input.value() && input.0.is_empty()
}

struct Json<'a>(&'a [u8]);

impl Json<'_> {
    fn take(&mut self, token: &[u8]) -> bool {
        if let Some(rest) = self.0.strip_prefix(token) {
            self.0 = rest;
            return true;
        }
        false
    }

    fn space(&mut self) {
        while matches!(self.0.first(), Some(b' ' | b'\n' | b'\r' | b'\t')) {
            self.0 = &self.0[1..];
        }
    }

    fn value(&mut self) -> bool {
        self.space();
        let ok = match self.0.first() {
            Some(b'"') => self.string(),
            Some(b'{') => self.container(true),
            Some(b'[') => self.container(false),
            Some(b'-' | b'0'..=b'9') => self.number(),
            _ => self.take(b"null") || self.take(b"true") || self.take(b"false"),
        };
        self.space();
        ok
    }

    fn container(&mut self, object: bool) -> bool {
        self.0 = &self.0[1..];
        let end = if object { b"}" } else { b"]" };
        self.space();
        if self.take(end) {
            return true;
        }
        loop {
            if object {
                if !self.string() {
                    return false;
                }
                self.space();
                if !self.take(b":") {
                    return false;
                }
            }
            if !self.value() {
                return false;
            }
            if self.take(end) {
                return true;
            }
            if !self.take(b",") {
                return false;
            }
            self.space();
        }
    }

    fn string(&mut self) -> bool {
        if !self.take(b"\"") {
            return false;
        }
        while let Some((&byte, rest)) = self.0.split_first() {
            self.0 = rest;
            match byte {
                b'"' => return true,
                0..=31 => return false,
                b'\\' => match self.0 {
                    [b'"' | b'\\' | b'/' | b'b' | b'f' | b'n' | b'r' | b't', rest @ ..] => self.0 = rest,
                    [b'u', hex @ ..] if hex.len() >= 4 && hex[..4].iter().all(u8::is_ascii_hexdigit) => self.0 = &hex[4..],
                    _ => return false,
                },
                _ => {}
            }
        }
        false
    }

    fn digits(&mut self) -> bool {
        let start = self.0.len();
        while self.0.first().is_some_and(u8::is_ascii_digit) {
            self.0 = &self.0[1..];
        }
        self.0.len() < start
    }

    fn number(&mut self) -> bool {
        self.take(b"-");
        if !self.take(b"0") && !self.digits() {
            return false;
        }
        if self.take(b".") && !self.digits() {
            return false;
        }
        if self.take(b"e") || self.take(b"E") {
            if !self.take(b"+") {
                self.take(b"-");
            }
            return self.digits();
        }
        true
    }
}
