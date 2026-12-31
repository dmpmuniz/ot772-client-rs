//! Lexer/reader (`TReadScriptFile`, parity `0x4dfb60`) and writer (`TWriteScriptFile`)
//! matching `Tibia.exe` 7.72 `Script.cpp` (`07_control_preferences_script.md` §2.3.2 & §3.3).

use std::fmt;

/// Token categories emitted by `TReadScriptFile` (`+0x000`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScriptTokenKind {
    Eof = 0,
    Identifier = 1,
    Number = 2,
    String = 3,
    Bytes = 4,
    Coordinate = 5,
    Special = 6,
}

/// Errors produced by [`ScriptReader`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScriptError {
    IdentifierTooLong { line: usize },
    StringTooLong { line: usize },
    UnexpectedChar { line: usize, ch: char },
    Expected { line: usize, expected: &'static str },
    UnterminatedString { line: usize },
    InvalidCoordinate { line: usize },
    InvalidNumber { line: usize },
}

impl fmt::Display for ScriptError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::IdentifierTooLong { line } => write!(f, "line {line}: identifier too long"),
            Self::StringTooLong { line } => write!(f, "line {line}: string too long"),
            Self::UnexpectedChar { line, ch } => write!(f, "line {line}: unexpected char '{ch}'"),
            Self::Expected { line, expected } => write!(f, "line {line}: {expected} expected"),
            Self::UnterminatedString { line } => write!(f, "line {line}: unterminated string"),
            Self::InvalidCoordinate { line } => write!(f, "line {line}: invalid coordinate"),
            Self::InvalidNumber { line } => write!(f, "line {line}: invalid number"),
        }
    }
}

impl std::error::Error for ScriptError {}

/// Maximum identifier length in `FUN_004dfb60` (fires error at 20).
pub const MAX_IDENTIFIER_LEN: usize = 19;
/// Maximum string/byte buffer length in `FUN_004dfb60` (fires error at 999).
pub const MAX_STRING_LEN: usize = 998;

/// OT 7.72 port of `TReadScriptFile` (`sizeof == 0x80c`).
#[derive(Debug, Clone)]
pub struct ScriptReader<'a> {
    input: &'a [u8],
    pos: usize,
    pub token_type: ScriptTokenKind,
    pub line: usize,
    pub string: String,
    pub number: i32,
    pub coord: (i32, i32, i32),
    pub special: char,
}

impl<'a> ScriptReader<'a> {
    #[must_use]
    pub fn new(input: &'a str) -> Self {
        Self {
            input: input.as_bytes(),
            pos: 0,
            token_type: ScriptTokenKind::Eof,
            line: 1,
            string: String::new(),
            number: 0,
            coord: (0, 0, 0),
            special: '#',
        }
    }

    fn peek(&self) -> Option<u8> {
        self.input.get(self.pos).copied()
    }

    fn bump(&mut self) -> Option<u8> {
        let b = self.input.get(self.pos).copied()?;
        self.pos += 1;
        if b == b'\n' {
            self.line += 1;
        }
        Some(b)
    }

    fn skip_whitespace_and_comments(&mut self) {
        loop {
            while let Some(b) = self.peek() {
                if matches!(b, b' ' | b'\t' | b'\r' | b'\n' | b'\x0c' | b'\x0b') {
                    self.bump();
                } else {
                    break;
                }
            }
            if self.peek() == Some(b'#') {
                while let Some(b) = self.bump() {
                    if b == b'\n' {
                        break;
                    }
                }
                continue;
            }
            break;
        }
    }

    /// Reads the next token matching `FUN_004dfb60` compound operators (`<=` -> `L`,
    /// `<>` -> `N`, `>=` -> `G`, `->` -> `I`), coordinates `[x,y,z]`, strings, numbers,
    /// and identifiers (lowercased ASCII for case-insensitive matching).
    pub fn next_token(&mut self) -> Result<ScriptTokenKind, ScriptError> {
        self.skip_whitespace_and_comments();
        self.string.clear();
        self.number = 0;

        let Some(first) = self.bump() else {
            self.token_type = ScriptTokenKind::Eof;
            return Ok(self.token_type);
        };

        // Identifier: ASCII alpha (or '_' for tolerance) followed by alnum/'_'.
        if first.is_ascii_alphabetic() {
            self.string.push(first.to_ascii_lowercase() as char);
            while let Some(b) = self.peek() {
                if b.is_ascii_alphanumeric() || b == b'_' {
                    self.bump();
                    if self.string.len() >= MAX_IDENTIFIER_LEN {
                        return Err(ScriptError::IdentifierTooLong { line: self.line });
                    }
                    self.string.push(b.to_ascii_lowercase() as char);
                } else {
                    break;
                }
            }
            self.token_type = ScriptTokenKind::Identifier;
            return Ok(self.token_type);
        }

        // Number (positive or negative integer via '-' followed by digit).
        if first.is_ascii_digit()
            || (first == b'-' && self.peek().is_some_and(|b| b.is_ascii_digit()))
        {
            let neg = first == b'-';
            let mut raw = String::new();
            raw.push(first as char);
            while let Some(b) = self.peek() {
                if b.is_ascii_digit() {
                    self.bump();
                    raw.push(b as char);
                } else {
                    break;
                }
            }
            let _ = neg;
            self.number = raw
                .parse::<i32>()
                .map_err(|_| ScriptError::InvalidNumber { line: self.line })?;
            self.token_type = ScriptTokenKind::Number;
            return Ok(self.token_type);
        }

        // Quoted string with \n, \r, \t, \\, \" escapes.
        if first == b'"' {
            let start_line = self.line;
            loop {
                let Some(b) = self.bump() else {
                    return Err(ScriptError::UnterminatedString { line: start_line });
                };
                if b == b'"' {
                    break;
                }
                let ch = if b == b'\\' {
                    let Some(esc) = self.bump() else {
                        return Err(ScriptError::UnterminatedString { line: start_line });
                    };
                    match esc {
                        b'n' => '\n',
                        b'r' => '\r',
                        b't' => '\t',
                        b'\\' => '\\',
                        b'"' => '"',
                        other => other as char,
                    }
                } else {
                    b as char
                };
                if self.string.len() >= MAX_STRING_LEN {
                    return Err(ScriptError::StringTooLong { line: self.line });
                }
                self.string.push(ch);
            }
            self.token_type = ScriptTokenKind::String;
            return Ok(self.token_type);
        }

        // Coordinate `[x,y,z]`.
        if first == b'[' {
            let x = self.read_coord_component()?;
            self.expect_byte(b',')?;
            let y = self.read_coord_component()?;
            self.expect_byte(b',')?;
            let z = self.read_coord_component()?;
            self.expect_byte(b']')?;
            self.coord = (x, y, z);
            self.token_type = ScriptTokenKind::Coordinate;
            return Ok(self.token_type);
        }

        // Compound operators from `07_control_preferences_script.md` §3.3.
        let special = match first {
            b'<' => match self.peek() {
                Some(b'=') => {
                    self.bump();
                    'L'
                }
                Some(b'>') => {
                    self.bump();
                    'N'
                }
                _ => '<',
            },
            b'>' => match self.peek() {
                Some(b'=') => {
                    self.bump();
                    'G'
                }
                _ => '>',
            },
            b'-' => match self.peek() {
                Some(b'>') => {
                    self.bump();
                    'I'
                }
                _ => '-',
            },
            other => other as char,
        };
        self.special = special;
        self.token_type = ScriptTokenKind::Special;
        Ok(self.token_type)
    }

    fn read_coord_component(&mut self) -> Result<i32, ScriptError> {
        self.skip_whitespace_and_comments();
        let mut raw = String::new();
        if self.peek() == Some(b'-') {
            self.bump();
            raw.push('-');
        }
        while let Some(b) = self.peek() {
            if b.is_ascii_digit() {
                self.bump();
                raw.push(b as char);
            } else {
                break;
            }
        }
        raw.parse::<i32>()
            .map_err(|_| ScriptError::InvalidCoordinate { line: self.line })
    }

    fn expect_byte(&mut self, expected: u8) -> Result<(), ScriptError> {
        self.skip_whitespace_and_comments();
        if self.bump() == Some(expected) {
            Ok(())
        } else {
            Err(ScriptError::InvalidCoordinate { line: self.line })
        }
    }

    pub fn read_identifier(&mut self) -> Result<String, ScriptError> {
        if self.next_token()? != ScriptTokenKind::Identifier {
            return Err(ScriptError::Expected {
                line: self.line,
                expected: "Identifier",
            });
        }
        Ok(self.string.clone())
    }

    pub fn read_number(&mut self) -> Result<i32, ScriptError> {
        if self.next_token()? != ScriptTokenKind::Number {
            return Err(ScriptError::Expected {
                line: self.line,
                expected: "Number",
            });
        }
        Ok(self.number)
    }

    pub fn read_string(&mut self) -> Result<String, ScriptError> {
        if self.next_token()? != ScriptTokenKind::String {
            return Err(ScriptError::Expected {
                line: self.line,
                expected: "String",
            });
        }
        Ok(self.string.clone())
    }

    pub fn read_special(&mut self, ch: char) -> Result<(), ScriptError> {
        if self.next_token()? != ScriptTokenKind::Special || self.special != ch {
            return Err(ScriptError::Expected {
                line: self.line,
                expected: "special-char",
            });
        }
        Ok(())
    }
}

/// OT 7.72 port of `TWriteScriptFile` (always emits CRLF `\r\n`, `FUN_004e0790`).
#[derive(Debug, Default, Clone)]
pub struct ScriptWriter {
    buf: String,
}

impl ScriptWriter {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    pub fn write_comment(&mut self, text: &str) {
        self.buf.push_str("# ");
        self.buf.push_str(text);
        self.buf.push_str("\r\n");
    }

    pub fn write_newline(&mut self) {
        self.buf.push_str("\r\n");
    }

    pub fn write_ident(&mut self, ident: &str) {
        self.buf.push_str(ident);
    }

    pub fn write_number(&mut self, n: i32) {
        self.buf.push_str(&n.to_string());
    }

    pub fn write_special(&mut self, ch: char) {
        self.buf.push(ch);
    }

    pub fn write_raw(&mut self, s: &str) {
        self.buf.push_str(s);
    }

    pub fn write_string(&mut self, s: &str) {
        self.buf.push('"');
        for ch in s.chars() {
            match ch {
                '\n' => self.buf.push_str("\\n"),
                '\r' => self.buf.push_str("\\r"),
                '\t' => self.buf.push_str("\\t"),
                '\\' => self.buf.push_str("\\\\"),
                '"' => self.buf.push_str("\\\""),
                other => self.buf.push(other),
            }
        }
        self.buf.push('"');
    }

    pub fn write_bool(&mut self, v: bool) {
        self.buf.push_str(if v { "yes" } else { "no" });
    }

    #[must_use]
    pub fn finish(self) -> String {
        self.buf
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lexer_handles_comments_escapes_coords_and_compound_ops() {
        let src = "# comment line\r\nKey = \"hi\\nworld\" -42 [100, 200, 7] <= <> >= ->";
        let mut r = ScriptReader::new(src);
        assert_eq!(r.read_identifier().unwrap(), "key");
        r.read_special('=').unwrap();
        assert_eq!(r.read_string().unwrap(), "hi\nworld");
        assert_eq!(r.read_number().unwrap(), -42);
        assert_eq!(r.next_token().unwrap(), ScriptTokenKind::Coordinate);
        assert_eq!(r.coord, (100, 200, 7));
        r.read_special('L').unwrap();
        r.read_special('N').unwrap();
        r.read_special('G').unwrap();
        r.read_special('I').unwrap();
        assert_eq!(r.next_token().unwrap(), ScriptTokenKind::Eof);
    }

    #[test]
    fn writer_emits_crlf_and_escapes_strings() {
        let mut w = ScriptWriter::new();
        w.write_comment("Header");
        w.write_ident("Hotkey");
        w.write_raw(" = (0,");
        w.write_string("exura\n");
        w.write_raw(")");
        w.write_newline();
        assert_eq!(
            w.finish(),
            "# Header\r\nHotkey = (0,\"exura\\n\")\r\n"
        );
    }
}
