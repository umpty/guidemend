//! Text from outside: bytes in any encoding in, UTF-8 out, and what may be shown.

use std::fmt::Write as _;
use std::io::{self, Read};

use encoding_rs::{DecoderResult, Encoding, UTF_8, UTF_16BE, UTF_16LE, WINDOWS_1252};

const CHUNK: usize = 64 * 1024;
/// How far into a file its own statement about the encoding is looked for.
const DECLARATION: usize = 1024;
const MOST_SHOWN: usize = 100;

enum Kind {
    Unknown,
    Utf8,
    Other(encoding_rs::Decoder),
}

/// Turns a stream of bytes into UTF-8.
///
/// Where a file says that it is UTF-8 and is not, the bytes that are not are read
/// as Windows-1252, which is what they are in practice.
pub struct Decoder<R> {
    source: R,
    kind: Kind,
    pending: Vec<u8>,
    is_ended: bool,
    /// A fault that comes after what was read before it.
    failed: Option<io::Error>,
    /// Bytes that were no UTF-8 and were read as Windows-1252.
    pub foreign: u64,
    /// Characters that could not be read at all.
    pub lost: u64,
}

impl<R: Read> Decoder<R> {
    pub fn new(source: R) -> Self {
        Self {
            source,
            kind: Kind::Unknown,
            pending: Vec::new(),
            is_ended: false,
            failed: None,
            foreign: 0,
            lost: 0,
        }
    }

    /// Adds the next piece of text to `out`, and returns false at the end.
    pub fn read_into(&mut self, out: &mut String) -> io::Result<bool> {
        if let Some(error) = self.failed.take() {
            return Err(error);
        }
        if self.is_ended {
            return Ok(false);
        }
        let wanted = if matches!(self.kind, Kind::Unknown) {
            DECLARATION
        } else {
            1
        };
        let mut added = 0;
        while added < wanted && !self.is_ended {
            let start = self.pending.len();
            self.pending.resize(start + CHUNK, 0);
            let read = match self.source.read(&mut self.pending[start..]) {
                Err(error) if error.kind() == io::ErrorKind::Interrupted => {
                    self.pending.truncate(start);
                    continue;
                }
                Err(error) => {
                    self.failed = Some(error);
                    0
                }
                Ok(read) => read,
            };
            self.pending.truncate(start + read);
            added += read;
            self.is_ended = read == 0;
        }
        if matches!(self.kind, Kind::Unknown) {
            self.kind = self.detect();
        }
        match &mut self.kind {
            Kind::Other(decoder) => {
                self.lost += decode(decoder, &self.pending, self.is_ended, out);
                self.pending.clear();
            }
            _ => self.read_utf8(out),
        }
        Ok(true)
    }

    fn detect(&mut self) -> Kind {
        if let Some((encoding, length)) = Encoding::for_bom(&self.pending) {
            self.pending.drain(..length);
            return kind(encoding);
        }
        match self.pending[..] {
            [b'<', 0, ..] => return kind(UTF_16LE),
            [0, b'<', ..] => return kind(UTF_16BE),
            _ => {}
        }
        let start = &self.pending[..self.pending.len().min(DECLARATION)];
        let declared = declared_encoding(start).and_then(Encoding::for_label);
        // Its first characters could be read as ASCII, so it cannot be UTF-16.
        match declared {
            Some(encoding) if encoding.is_ascii_compatible() => kind(encoding),
            _ => Kind::Utf8,
        }
    }

    fn read_utf8(&mut self, out: &mut String) {
        let mut at = 0;
        while at < self.pending.len() {
            let rest = &self.pending[at..];
            let error = match std::str::from_utf8(rest) {
                Ok(text) => {
                    out.push_str(text);
                    at = self.pending.len();
                    break;
                }
                Err(error) => error,
            };
            let valid = error.valid_up_to();
            out.push_str(&String::from_utf8_lossy(&rest[..valid]));
            at += valid;
            let wrong = match error.error_len() {
                Some(length) => length,
                None if self.is_ended => rest.len() - valid,
                None => break,
            };
            let foreign = &self.pending[at..at + wrong];
            out.push_str(&WINDOWS_1252.decode_without_bom_handling(foreign).0);
            self.foreign += wrong as u64;
            at += wrong;
        }
        self.pending.drain(..at);
    }
}

fn kind(encoding: &'static Encoding) -> Kind {
    if encoding == UTF_8 {
        Kind::Utf8
    } else {
        Kind::Other(encoding.new_decoder_without_bom_handling())
    }
}

fn decode(
    decoder: &mut encoding_rs::Decoder,
    mut bytes: &[u8],
    is_last: bool,
    out: &mut String,
) -> u64 {
    let mut lost = 0;
    loop {
        out.reserve(bytes.len() * 3 + 16);
        let (result, read) = decoder.decode_to_string_without_replacement(bytes, out, is_last);
        bytes = &bytes[read..];
        match result {
            DecoderResult::InputEmpty => return lost,
            DecoderResult::OutputFull => {}
            DecoderResult::Malformed(..) => {
                out.push(char::REPLACEMENT_CHARACTER);
                lost += 1;
            }
        }
    }
}

/// The encoding in `<?xml version="1.0" encoding="..."?>`.
fn declared_encoding(start: &[u8]) -> Option<&[u8]> {
    let end = memchr::memmem::find(start, b"?>")?;
    let declaration = start.trim_ascii_start().strip_prefix(b"<?xml")?;
    let declaration = &declaration[..declaration.len().min(end)];
    let at = memchr::memmem::find(declaration, b"encoding")?;
    let value = declaration[at + b"encoding".len()..].trim_ascii_start();
    let value = value.strip_prefix(b"=")?.trim_ascii_start();
    let quote = *value.first().filter(|quote| b"\"'".contains(quote))?;
    value[1..].split(|byte| *byte == quote).next()
}

/// Text from outside, made fit to be shown: nothing in it can move the cursor,
/// hide, or pass for a line of its own, and what can hold a password is left out.
pub fn show(text: &str) -> String {
    let mut shown = String::new();
    for (at, character) in hide_secrets(text).chars().enumerate() {
        if at == MOST_SHOWN {
            shown.push_str("...");
            break;
        }
        if is_visible(character) {
            shown.push(character);
        } else {
            _ = write!(shown, "\\u{{{:x}}}", u32::from(character));
        }
    }
    shown
}

/// The same between quotes, for a name that can hold spaces.
pub fn quote(text: &str) -> String {
    format!("\"{}\"", show(text).replace('"', "\\\""))
}

/// An identifier or file name: with quotes only where its end would be unclear.
pub fn name(text: &str) -> String {
    let is_plain = |character: char| character.is_alphanumeric() || "+-_./@&!".contains(character);
    if !text.is_empty() && text.chars().all(is_plain) {
        show(text)
    } else {
        quote(text)
    }
}

/// Whether a reader sees that it is there, and it is nothing but itself.
pub fn is_visible(character: char) -> bool {
    !(character.is_control()
        || character.is_whitespace() && character != ' '
        || matches!(character,
            '\u{ad}' | '\u{34f}' | '\u{61c}' | '\u{115f}' | '\u{1160}' | '\u{17b4}' | '\u{17b5}'
            | '\u{180b}'..='\u{180f}' | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}'
            | '\u{2060}'..='\u{206f}' | '\u{2800}' | '\u{3164}' | '\u{fe00}'..='\u{fe0f}'
            | '\u{feff}' | '\u{ffa0}' | '\u{fff0}'..='\u{fffb}' | '\u{e0000}'..='\u{e0fff}'
            | '\u{e000}'..='\u{f8ff}'))
}

const SECRET_KEYS: [&str; 9] = [
    "username", "password", "user", "pass", "pwd", "token", "key", "auth", "secret",
];

pub fn holds_secret(text: &str) -> bool {
    hide_secrets(text) != text
}

/// Leaves out what follows the host in an address, and the value of a parameter
/// that is named like a secret. Playlists and the names of saved guides hold both.
fn hide_secrets(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(at) = rest.find("://") {
        let (before, address) = rest.split_at(at + 3);
        out.push_str(before);
        let is_end = |character: char| character.is_whitespace() || "\"'<>".contains(character);
        let end = address.find(is_end).unwrap_or(address.len());
        let (address, after) = address.split_at(end);
        let host = address.split(['/', '?', '#']).next().unwrap_or_default();
        let host = host.rsplit_once('@').map_or(host, |(_, host)| host);
        out.push_str(host);
        if host.len() < address.trim_end_matches('/').len() {
            out.push_str("/***");
        }
        rest = after;
    }
    out.push_str(rest);
    hide_parameters(&out)
}

fn hide_parameters(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(at) = rest.find('=') {
        let (before, value) = rest.split_at(at + 1);
        out.push_str(before);
        rest = value;
        let key = before[..at].to_lowercase();
        let letters = |character: char| character.is_ascii_alphanumeric();
        let key = &key[key.rfind(|character| !letters(character)).map_or(0, |at| {
            at + key[at..].chars().next().map_or(1, char::len_utf8)
        })..];
        if SECRET_KEYS.iter().any(|secret| key.ends_with(secret)) {
            let end = value.find(|character: char| "&;, \"'".contains(character));
            let end = end.unwrap_or(value.len());
            if end > 0 {
                out.push_str("***");
            }
            rest = &value[end..];
        }
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Gives its bytes one at a time, so that every sequence is cut somewhere.
    struct Slow<'a>(&'a [u8]);

    impl Read for Slow<'_> {
        fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
            let count = self.0.len().min(1);
            out[..count].copy_from_slice(&self.0[..count]);
            self.0 = &self.0[count..];
            Ok(count)
        }
    }

    fn read(bytes: &[u8]) -> (String, u64, u64) {
        let mut all = Vec::new();
        for is_slow in [false, true] {
            let source: Box<dyn Read> = if is_slow {
                Box::new(Slow(bytes))
            } else {
                Box::new(bytes)
            };
            let mut decoder = Decoder::new(source);
            let mut text = String::new();
            while decoder.read_into(&mut text).unwrap() {}
            all.push((text, decoder.foreign, decoder.lost));
        }
        assert_eq!(all[0], all[1]);
        all.remove(0)
    }

    #[test]
    fn reads_what_a_file_says_it_is() {
        assert_eq!(read("caf\u{e9}".as_bytes()), ("caf\u{e9}".into(), 0, 0));
        let mut bytes = b"<?xml version='1.0' encoding='ISO-8859-2'?>".to_vec();
        bytes.push(0xb1);
        assert!(read(&bytes).0.ends_with('\u{105}'));
        assert_eq!(read(b"\xef\xbb\xbfx"), ("x".into(), 0, 0));
        for (mark, bytes) in [
            (&[0xff, 0xfe][..], [b'<', 0, b'\xe9', 0]),
            (&[0xfe, 0xff], [0, b'<', 0, b'\xe9']),
        ] {
            assert_eq!(read(&bytes).0, "<\u{e9}");
            assert_eq!(read(&[mark, &bytes].concat()).0, "<\u{e9}");
        }
        assert_eq!(read(b"").0, "");
    }

    #[test]
    fn reads_foreign_bytes_as_windows_1252() {
        assert_eq!(read(b"caf\xe9 \x80"), ("caf\u{e9} \u{20ac}".into(), 2, 0));
        assert_eq!(read(b"\xc3\xa9 \xe9"), ("\u{e9} \u{e9}".into(), 1, 0));
        let lied = b"<?xml version=\"1.0\" encoding=\"UTF-16\"?>\xc3\xa9";
        assert!(read(lied).0.ends_with('\u{e9}'));
    }

    #[test]
    fn gives_what_came_before_a_fault() {
        struct Breaks(bool);
        impl Read for Breaks {
            fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
                if std::mem::replace(&mut self.0, true) {
                    return Err(io::ErrorKind::InvalidData.into());
                }
                out[0] = b'x';
                Ok(1)
            }
        }
        let mut decoder = Decoder::new(Breaks(false));
        let mut text = String::new();
        assert!(decoder.read_into(&mut text).unwrap());
        assert_eq!(text, "x");
        assert!(decoder.read_into(&mut text).is_err());
    }

    #[test]
    fn counts_characters_that_cannot_be_read() {
        let mut bytes = b"<?xml version=\"1.0\" encoding=\"Shift_JIS\"?>".to_vec();
        bytes.extend(b"a\xff b\x81");
        let (text, foreign, lost) = read(&bytes);
        assert!(text.ends_with("a\u{fffd} b\u{fffd}"), "{text}");
        assert_eq!((foreign, lost), (0, 2));
    }

    #[test]
    fn shows_nothing_that_deceives() {
        assert_eq!(
            show("a\u{1b}[31m\n\u{202e}b"),
            "a\\u{1b}[31m\\u{a}\\u{202e}b"
        );
        assert_eq!(quote("a \"b\""), "\"a \\\"b\\\"\"");
        assert_eq!(name("NPO1.nl"), "NPO1.nl");
        assert_eq!(name("NPO 1"), "\"NPO 1\"");
        assert_eq!(name(""), "\"\"");
        assert_eq!(show(&"x".repeat(200)).len(), MOST_SHOWN + 3);
    }

    #[test]
    fn shows_no_password() {
        for (text, shown) in [
            (
                "http://u:p@tv.example/live/u/p/1.ts x",
                "http://tv.example/*** x",
            ),
            ("https://tv.example/", "https://tv.example"),
            ("https://tv.example?u=1", "https://tv.example/***"),
            (
                "xmltv.php?username=me&password=hush&type=m3u",
                "xmltv.php?username=***&password=***&type=m3u",
            ),
            ("API_KEY=abc", "API_KEY=***"),
            ("\u{e9}Password=abc", "\u{e9}Password=***"),
            ("1+1=2", "1+1=2"),
        ] {
            assert_eq!(show(text), shown);
            assert!(!holds_secret(text) || text != shown);
        }
        assert!(holds_secret("get.php?password=x"));
        assert!(!holds_secret("guide.xml"));
    }
}
