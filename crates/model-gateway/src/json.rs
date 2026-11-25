use std::collections::BTreeMap;

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Value {
    Null,
    Bool(bool),
    Number(f64),
    String(String),
    Array(Vec<Value>),
    Object(BTreeMap<String, Value>),
}

impl Value {
    pub(crate) fn get(&self, key: &str) -> Option<&Self> {
        match self {
            Self::Object(values) => values.get(key),
            _ => None,
        }
    }

    pub(crate) fn as_object(&self) -> Option<&BTreeMap<String, Value>> {
        match self {
            Self::Object(values) => Some(values),
            _ => None,
        }
    }

    pub(crate) fn as_bool(&self) -> Option<bool> {
        match self {
            Self::Bool(value) => Some(*value),
            _ => None,
        }
    }

    pub(crate) fn as_str(&self) -> Option<&str> {
        match self {
            Self::String(value) => Some(value),
            _ => None,
        }
    }

    pub(crate) fn as_array(&self) -> Option<&[Self]> {
        match self {
            Self::Array(value) => Some(value),
            _ => None,
        }
    }

    pub(crate) fn as_u64(&self) -> Option<u64> {
        match self {
            Self::Number(value)
                if value.is_finite()
                    && *value >= 0.0
                    && value.fract() == 0.0
                    && *value <= u64::MAX as f64 =>
            {
                Some(*value as u64)
            }
            _ => None,
        }
    }
}

/// Byte spans (`start..end`) of every top-level member value of a JSON
/// object, keyed by member name. The spans index into `source`, so a caller
/// can splice a replacement value while leaving every other byte of the
/// document untouched (SALSA-2-20: the responses pass-through swaps only the
/// top-level `model` value). Non-object documents and DUPLICATED top-level
/// keys fail closed — a duplicate key would make any splice ambiguous.
pub(crate) fn top_level_value_spans(
    source: &str,
) -> Result<BTreeMap<String, (usize, usize)>, String> {
    let mut parser = Parser {
        bytes: source.as_bytes(),
        position: 0,
    };
    parser.whitespace();
    parser
        .expect(b'{')
        .map_err(|_| "request must be a JSON object".to_owned())?;
    let mut spans = BTreeMap::new();
    parser.whitespace();
    if !parser.consume(b'}') {
        loop {
            parser.whitespace();
            let key = parser.string()?;
            parser.whitespace();
            parser.expect(b':')?;
            parser.whitespace();
            let start = parser.position;
            parser.value()?;
            let end = parser.position;
            if spans.insert(key.clone(), (start, end)).is_some() {
                return Err(format!("duplicate request field {key:?}"));
            }
            parser.whitespace();
            if parser.consume(b'}') {
                break;
            }
            parser.expect(b',')?;
        }
    }
    parser.whitespace();
    if parser.position != parser.bytes.len() {
        return Err("trailing JSON data".to_owned());
    }
    Ok(spans)
}

pub(crate) fn parse(source: &str) -> Result<Value, String> {
    let mut parser = Parser {
        bytes: source.as_bytes(),
        position: 0,
    };
    let value = parser.value()?;
    parser.whitespace();
    if parser.position != parser.bytes.len() {
        return Err("trailing JSON data".to_owned());
    }
    Ok(value)
}

struct Parser<'a> {
    bytes: &'a [u8],
    position: usize,
}

impl Parser<'_> {
    fn value(&mut self) -> Result<Value, String> {
        self.whitespace();
        match self.peek() {
            Some(b'n') => self.keyword(b"null", Value::Null),
            Some(b't') => self.keyword(b"true", Value::Bool(true)),
            Some(b'f') => self.keyword(b"false", Value::Bool(false)),
            Some(b'"') => self.string().map(Value::String),
            Some(b'[') => self.array(),
            Some(b'{') => self.object(),
            Some(b'-' | b'0'..=b'9') => self.number(),
            _ => Err("expected JSON value".to_owned()),
        }
    }

    fn keyword(&mut self, keyword: &[u8], value: Value) -> Result<Value, String> {
        if self.bytes.get(self.position..self.position + keyword.len()) == Some(keyword) {
            self.position += keyword.len();
            Ok(value)
        } else {
            Err("invalid JSON keyword".to_owned())
        }
    }

    fn string(&mut self) -> Result<String, String> {
        self.expect(b'"')?;
        let mut result = String::new();
        while let Some(byte) = self.take() {
            match byte {
                b'"' => return Ok(result),
                b'\\' => match self.take().ok_or("incomplete JSON escape")? {
                    b'"' => result.push('"'),
                    b'\\' => result.push('\\'),
                    b'/' => result.push('/'),
                    b'b' => result.push('\u{0008}'),
                    b'f' => result.push('\u{000c}'),
                    b'n' => result.push('\n'),
                    b'r' => result.push('\r'),
                    b't' => result.push('\t'),
                    b'u' => result.push(self.unicode_escape()?),
                    _ => return Err("invalid JSON escape".to_owned()),
                },
                0x00..=0x1f => return Err("control character in JSON string".to_owned()),
                0x20..=0x7f => result.push(char::from(byte)),
                _ => {
                    self.position -= 1;
                    let remainder = std::str::from_utf8(&self.bytes[self.position..])
                        .map_err(|_| "invalid UTF-8 in JSON string")?;
                    let character = remainder.chars().next().ok_or("incomplete UTF-8")?;
                    self.position += character.len_utf8();
                    result.push(character);
                }
            }
        }
        Err("unterminated JSON string".to_owned())
    }

    fn unicode_escape(&mut self) -> Result<char, String> {
        let digits = self
            .bytes
            .get(self.position..self.position + 4)
            .ok_or("incomplete Unicode escape")?;
        self.position += 4;
        let digits = std::str::from_utf8(digits).map_err(|_| "invalid Unicode escape")?;
        let code = u32::from_str_radix(digits, 16).map_err(|_| "invalid Unicode escape")?;
        char::from_u32(code).ok_or_else(|| "unsupported Unicode surrogate".to_owned())
    }

    fn array(&mut self) -> Result<Value, String> {
        self.expect(b'[')?;
        let mut values = Vec::new();
        self.whitespace();
        if self.consume(b']') {
            return Ok(Value::Array(values));
        }
        loop {
            values.push(self.value()?);
            self.whitespace();
            if self.consume(b']') {
                return Ok(Value::Array(values));
            }
            self.expect(b',')?;
        }
    }

    fn object(&mut self) -> Result<Value, String> {
        self.expect(b'{')?;
        let mut values = BTreeMap::new();
        self.whitespace();
        if self.consume(b'}') {
            return Ok(Value::Object(values));
        }
        loop {
            self.whitespace();
            let key = self.string()?;
            self.whitespace();
            self.expect(b':')?;
            values.insert(key, self.value()?);
            self.whitespace();
            if self.consume(b'}') {
                return Ok(Value::Object(values));
            }
            self.expect(b',')?;
        }
    }

    fn number(&mut self) -> Result<Value, String> {
        let start = self.position;
        while matches!(
            self.peek(),
            Some(b'-' | b'+' | b'.' | b'e' | b'E' | b'0'..=b'9')
        ) {
            self.position += 1;
        }
        let number = std::str::from_utf8(&self.bytes[start..self.position])
            .map_err(|_| "invalid JSON number")?
            .parse::<f64>()
            .map_err(|_| "invalid JSON number")?;
        if !number.is_finite() {
            return Err("non-finite JSON number".to_owned());
        }
        Ok(Value::Number(number))
    }

    fn whitespace(&mut self) {
        while matches!(self.peek(), Some(b' ' | b'\n' | b'\r' | b'\t')) {
            self.position += 1;
        }
    }

    fn expect(&mut self, expected: u8) -> Result<(), String> {
        if self.consume(expected) {
            Ok(())
        } else {
            Err(format!("expected byte {expected}"))
        }
    }

    fn consume(&mut self, expected: u8) -> bool {
        if self.peek() == Some(expected) {
            self.position += 1;
            true
        } else {
            false
        }
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.position).copied()
    }

    fn take(&mut self) -> Option<u8> {
        let byte = self.peek()?;
        self.position += 1;
        Some(byte)
    }
}
