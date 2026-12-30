//! Turns the environment variables of a run into the single value that its record holds (006/R3).

use crate::limits;
use crate::platform::database::Value;
use std::ffi::CStr;

/// All variables that a command receives, as they are stored.
#[derive(Debug, Eq, PartialEq)]
pub enum Environment {
    /// A JSON object with the names and values in their order.
    Object(String),
    /// The entries as they are, each followed by a zero byte. Used if they are not text, or if the
    /// object would be too large.
    Entries(Vec<u8>),
}

/// There are more variables than a record can hold.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct TooLarge;

impl Environment {
    /// Forms the value during startup, in memory of exactly its size.
    ///
    /// # Errors
    ///
    /// Fails if there are too many entries, or if they are too large in both forms.
    pub fn new<'a>(entries: impl Iterator<Item = &'a CStr> + Clone) -> Result<Self, TooLarge> {
        let mut size_bytes = 0;
        for (position, entry) in entries.clone().enumerate() {
            if limits::size(position) == limits::ENVIRONMENT_ENTRIES_MAX {
                return Err(TooLarge);
            }
            size_bytes += limits::size(entry.to_bytes_with_nul().len());
        }
        if let Some(object) = object(entries.clone()) {
            assert!(limits::size(object.len()) >= size_bytes, "each entry becomes longer");
            return Ok(Self::Object(object));
        }
        if size_bytes > limits::ENVIRONMENT_SIZE_BYTES_MAX {
            return Err(TooLarge);
        }
        let mut bytes = Vec::with_capacity(limits::index(size_bytes));
        entries.for_each(|entry| bytes.extend_from_slice(entry.to_bytes_with_nul()));
        assert_eq!(limits::size(bytes.len()), size_bytes, "both passes agree");
        assert!(bytes.ends_with(b"\0"), "without any entry, there is an empty object");
        Ok(Self::Entries(bytes))
    }

    #[must_use]
    pub fn size_bytes(&self) -> u64 {
        let length = match self {
            Self::Object(object) => object.len(),
            Self::Entries(bytes) => bytes.len(),
        };
        assert!(length > 0, "even an empty object has two bytes");
        assert!(limits::size(length) <= limits::ENVIRONMENT_SIZE_BYTES_MAX);
        limits::size(length)
    }

    #[must_use]
    pub fn value(&self) -> Value<'_> {
        match self {
            Self::Object(object) => Value::Text(object),
            Self::Entries(bytes) => Value::Blob(bytes),
        }
    }
}

/// Returns `None` if an entry is not text or the object would be too large.
fn object<'a>(entries: impl Iterator<Item = &'a CStr> + Clone) -> Option<String> {
    let mut size_bytes = 0;
    write_object(entries.clone(), &mut |part| size_bytes += limits::size(part.len()))?;
    if size_bytes > limits::ENVIRONMENT_SIZE_BYTES_MAX {
        return None;
    }
    let mut object = String::with_capacity(limits::index(size_bytes));
    write_object(entries, &mut |part| object.push_str(part))?;
    assert_eq!(limits::size(object.len()), size_bytes, "both passes agree");
    assert!(object.starts_with('{'));
    assert!(object.ends_with('}'));
    Some(object)
}

/// Passes the parts of the object on, one after the other. Stops at an entry that is not text.
fn write_object<'a>(
    entries: impl Iterator<Item = &'a CStr>,
    write: &mut impl FnMut(&str),
) -> Option<()> {
    let mut start = "{\"";
    for entry in entries {
        let entry = entry.to_str().ok()?;
        write(start);
        start = ",\"";
        if let Some((name, value)) = entry.split_once('=') {
            write_escaped(name, write);
            write("\":\"");
            write_escaped(value, write);
            write("\"");
        } else {
            write_escaped(entry, write);
            write("\":null");
        }
    }
    let is_empty = start.starts_with('{');
    write(if is_empty { "{}" } else { "}" });
    Some(())
}

/// Passes text on in which JSON allows every character.
fn write_escaped(text: &str, write: &mut impl FnMut(&str)) {
    const DIGITS: &str = "0123456789abcdef";
    let mut start = 0;
    for (position, byte) in text.bytes().enumerate() {
        let short = match byte {
            b'"' => "\\\"",
            b'\\' => "\\\\",
            b'\n' => "\\n",
            b'\r' => "\\r",
            b'\t' => "\\t",
            0..0x20 => "\\u00",
            _ => continue,
        };
        assert!(start <= position);
        write(&text[start..position]);
        write(short);
        if short.len() > 2 {
            for digit in [usize::from(byte / 16), usize::from(byte % 16)] {
                write(&DIGITS[digit..=digit]);
            }
        }
        start = position + 1;
    }
    assert!(start <= text.len());
    write(&text[start..]);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::CString;

    fn environment(entries: &[CString]) -> Result<Environment, TooLarge> {
        Environment::new(entries.iter().map(CString::as_c_str))
    }

    fn entries(entries: &[&[u8]]) -> Vec<CString> {
        entries.iter().map(|entry| CString::new(*entry).unwrap()).collect()
    }

    /// Goal: 006/FR-002, FR-005: every kind of entry has its place in the object. Method: compare
    /// the text with that of the contract, for each kind alone and for all together.
    #[test]
    fn text_becomes_an_object() {
        let cases: [(&[u8], &str); 13] = [
            (b"SHELL=/bin/bash", r#""SHELL":"/bin/bash""#),
            (b"EMPTY=", r#""EMPTY":"""#),
            (b"PROMPT=two\nlines", r#""PROMPT":"two\nlines""#),
            (b"a=b=c", r#""a":"b=c""#),
            (b"twice=1", r#""twice":"1""#),
            (b"twice=2", r#""twice":"2""#),
            (b"word", r#""word":null"#),
            (b"", r#""":null"#),
            (b"=value", r#""":"value""#),
            (b"=", r#""":"""#),
            (b"\"\\=\\\"/", r#""\"\\":"\\\"/""#),
            (
                b"\t\r=\x01\x08\x0c\x0f\x10\x1b\x1f\x7f",
                "\"\\t\\r\":\"\\u0001\\u0008\\u000c\\u000f\\u0010\\u001b\\u001f\x7f\"",
            ),
            ("grün=\u{1f642}".as_bytes(), "\"grün\":\"\u{1f642}\""),
        ];
        for (entry, expected) in cases {
            let object = Environment::Object(format!("{{{expected}}}"));
            assert_eq!(environment(&entries(&[entry])), Ok(object));
        }
        let all: Vec<&[u8]> = cases.iter().map(|case| case.0).collect();
        let expected: Vec<&str> = cases.iter().map(|case| case.1).collect();
        let object = Environment::Object(format!("{{{}}}", expected.join(",")));
        assert_eq!(environment(&entries(&all)), Ok(object));
        assert_eq!(environment(&[]), Ok(Environment::Object("{}".to_owned())));
        assert_eq!(environment(&[]).unwrap().value(), Value::Text("{}"));
    }

    /// Goal: 006/FR-002: bytes that are not text are kept. Method: put invalid ones, half a
    /// character and half of a pair into different places, each beside entries that are text.
    #[test]
    fn other_bytes_stay_as_they_are() {
        for invalid in [&b"A=\xff"[..], b"\xfe=x", b"A=\xc3", b"\xed\xa0\x80", b"A=\xc0\x80"] {
            for list in [[&b"first=1"[..], invalid, b"last"], [invalid, b"", b"\"=\n"]] {
                let expected: Vec<u8> = list.map(|entry| [entry, b"\0"].concat()).concat();
                let environment = environment(&entries(&list)).unwrap();
                assert_eq!(environment.size_bytes(), limits::size(expected.len()));
                assert_eq!(environment.value(), Value::Blob(&expected));
            }
        }
    }

    /// Goal: 006/FR-004: the limit for the size applies to both forms. Method: one byte below, at
    /// and above it, first for the object, then for the entries.
    #[test]
    fn the_size_has_a_limit() {
        let limit = limits::index(limits::ENVIRONMENT_SIZE_BYTES_MAX);
        let entry = |value: &[u8], length: usize| [&b"A="[..], value, &vec![b'x'; length]].concat();
        // The object has eight more bytes than the value: `{"A":"` and `"}` around it.
        for (length, is_object) in [(limit - 9, true), (limit - 8, true), (limit - 7, false)] {
            let environment = environment(&entries(&[&entry(b"", length)])).unwrap();
            assert_eq!(matches!(environment, Environment::Object(_)), is_object, "{length}");
            assert!(environment.size_bytes() <= limits::ENVIRONMENT_SIZE_BYTES_MAX);
        }
        // Here, it is the name, the invalid byte and the zero.
        for (length, is_stored) in [(limit - 5, true), (limit - 4, true), (limit - 3, false)] {
            let environment = environment(&entries(&[&entry(b"\xff", length)]));
            assert_eq!(environment.is_ok(), is_stored, "{length}");
        }
        let text_only = environment(&entries(&[&entry(b"", limit)]));
        assert_eq!(text_only, Err(TooLarge), "too large in both forms");
    }

    /// Goal: 006/FR-004: the number of variables has a limit. Method: as many, and one more.
    #[test]
    fn the_number_has_a_limit() {
        let limit = limits::index(limits::ENVIRONMENT_ENTRIES_MAX);
        let entries = |count| std::iter::repeat_n(c"", count);
        let environment = Environment::new(entries(limit)).unwrap();
        assert_eq!(environment.size_bytes(), limits::size(limit * r#""":null,"#.len() + 1));
        assert_eq!(Environment::new(entries(limit + 1)), Err(TooLarge));
    }
}
