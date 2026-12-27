//! Reads XML as a stream of tokens, and goes on after a fault.
//!
//! A parser that keeps to the rules stops at the first raw `&` or at the place
//! where a download broke off. Guides are full of both, so this one names the
//! fault and finds the next token. It resolves no entity and opens nothing.

use std::borrow::Cow;
use std::io::{self, Read};

use memchr::{memchr, memchr_iter, memchr2, memmem};

use crate::text::Decoder;

/// The longest token that is read, far above any description.
pub const MOST_TOKEN: usize = 16 * 1024 * 1024;

/// The DTD has at most ten in one tag.
const MOST_ATTRIBUTES: usize = 256;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Token<'a> {
    Text(&'a str),
    CData(&'a str),
    Start {
        name: &'a str,
        attributes: &'a str,
        is_empty: bool,
    },
    End(&'a str),
    Comment(&'a str),
    Instruction(&'a str),
    /// The declaration of the document type, with what it defines itself.
    Doctype(&'a str),
    /// A `<` that starts no tag, or a tag that has no end before the next one.
    Broken(&'a str),
    /// What the file ends in the middle of.
    Unfinished,
}

#[derive(Debug, thiserror::Error)]
pub enum Stop {
    #[error("{0}")]
    Read(#[from] io::Error),
    #[error("one piece of it is longer than {} MiB", MOST_TOKEN / 1024 / 1024)]
    TooLong,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Shape {
    Text,
    CData,
    Tag,
    End,
    Comment,
    Instruction,
    Doctype,
    Broken,
    Unfinished,
}

pub struct Tokens<R> {
    pub decoder: Decoder<R>,
    buffer: String,
    at: usize,
    length: usize,
    failed: Option<io::Error>,
    /// Where the last token starts, and in the end where the text does.
    pub line: u64,
}

impl<R: Read> Tokens<R> {
    pub fn new(source: R) -> Self {
        Self {
            decoder: Decoder::new(source),
            buffer: String::new(),
            at: 0,
            length: 0,
            failed: None,
            line: 1,
        }
    }

    /// The next token and the line on which it starts.
    pub fn read(&mut self) -> Result<Option<(u64, Token<'_>)>, Stop> {
        let last = &self.buffer.as_bytes()[self.at..self.at + self.length];
        self.line += memchr_iter(b'\n', last).count() as u64;
        self.at += self.length;
        self.length = 0;
        let shape = loop {
            let rest = &self.buffer.as_bytes()[self.at..];
            if let Some((shape, length)) = shape(rest) {
                self.length = length;
                break shape;
            }
            let hides = hides_programmes(rest);
            if rest.len() > MOST_TOKEN {
                if let Some(length) = hides {
                    self.length = length;
                    break Shape::Broken;
                }
                return Err(Stop::TooLong);
            }
            if !self.fill()? {
                if let Some(length) = hides {
                    self.length = length;
                    break Shape::Broken;
                }
                self.length = self.buffer.len() - self.at;
                match self.buffer.as_bytes().get(self.at) {
                    None => return Ok(None),
                    Some(b'<') => break Shape::Unfinished,
                    Some(_) => break Shape::Text,
                }
            }
        };
        let text = &self.buffer[self.at..self.at + self.length];
        Ok(Some((self.line, token(shape, text))))
    }

    /// Reads at least as much as there is, so that a long token is not looked at
    /// again for each small piece.
    fn fill(&mut self) -> Result<bool, Stop> {
        if let Some(error) = self.failed.take() {
            return Err(error.into());
        }
        self.buffer.drain(..self.at);
        self.at = 0;
        let before = self.buffer.len();
        while self.buffer.len() <= before * 2 {
            match self.decoder.read_into(&mut self.buffer) {
                Ok(true) => {}
                Ok(false) => break,
                Err(error) if self.buffer.len() == before => return Err(error.into()),
                // What came before the fault is read first.
                Err(error) => {
                    self.failed = Some(error);
                    break;
                }
            }
        }
        Ok(self.buffer.len() > before)
    }
}

/// The kind and the length of the token at the start, or none when it goes on
/// after the end of `rest`.
fn shape(rest: &[u8]) -> Option<(Shape, usize)> {
    if *rest.first()? != b'<' {
        return memchr(b'<', rest).map(|length| (Shape::Text, length));
    }
    let could_be = |open: &[u8]| rest.len() < open.len() && open.starts_with(rest);
    match *rest.get(1)? {
        b'!' if rest.starts_with(b"<!--") => comment(rest),
        b'!' if rest.starts_with(b"<![CDATA[") => section(rest),
        b'!' if rest.starts_with(b"<!DOCTYPE") => {
            doctype(rest).map(|length| (Shape::Doctype, length))
        }
        b'!' if could_be(b"<!--") || could_be(b"<![CDATA[") || could_be(b"<!DOCTYPE") => None,
        b'?' => instruction(rest),
        b'/' => tag(rest, Shape::End),
        first if starts_name(first) => tag(rest, Shape::Tag),
        _ => Some((Shape::Broken, 1)),
    }
}

const COMMENT: &[u8] = b"<!--";
const SECTION: &[u8] = b"<![CDATA[";

/// The end of a comment. One that another comment starts in, or that closes a
/// programme which it did not open, was never ended itself: only its `<!--` is wrong,
/// and what follows is read as if that was not there.
fn comment(rest: &[u8]) -> Option<(Shape, usize)> {
    let next = memmem::find(&rest[COMMENT.len()..], COMMENT).map(|at| at + COMMENT.len());
    let own = &rest[COMMENT.len()..next.unwrap_or(rest.len())];
    let end = memmem::find(own, b"-->");
    let inside = &own[..end.unwrap_or(own.len())];
    let is_open = match end {
        Some(_) => leaves_open(inside),
        None => next.is_some(),
    };
    if is_open || closes_first(inside) {
        return Some((Shape::Broken, COMMENT.len()));
    }
    end.map(|end| (Shape::Comment, COMMENT.len() + end + 3))
}

/// Whether a programme or channel is closed in it that it did not open.
fn closes_first(inside: &[u8]) -> bool {
    ["programme", "channel"].iter().any(|name| {
        let open = memmem::find(inside, format!("<{name} ").as_bytes());
        let close = memmem::find(inside, format!("</{name}").as_bytes());
        close.is_some_and(|close| open.is_none_or(|open| close < open))
    })
}

/// Whether the last programme or channel that it opens goes on after it.
fn leaves_open(inside: &[u8]) -> bool {
    ["programme", "channel"].iter().any(|name| {
        let last = memmem::rfind(inside, format!("<{name} ").as_bytes());
        last.map(|at| &inside[at..]).is_some_and(|last| {
            let tag = memchr(b'>', last).map(|end| &last[..end]);
            let is_closed = memmem::find(last, format!("</{name}").as_bytes()).is_some();
            !is_closed && !tag.is_some_and(|tag| tag.ends_with(b"/"))
        })
    })
}

/// The end of a CDATA section. No title holds the tags of a programme. The next
/// section is looked for first and nothing behind it, because after a broken mark the
/// same text is read again.
fn section(rest: &[u8]) -> Option<(Shape, usize)> {
    let next = memmem::find(&rest[SECTION.len()..], SECTION).map(|at| at + SECTION.len());
    let own = &rest[SECTION.len()..next.unwrap_or(rest.len())];
    let end = memmem::find(own, b"]]>");
    let inside = &own[..end.unwrap_or(own.len())];
    let marks: [&[u8]; 2] = [b"</programme", b"<programme "];
    let is_open = end.is_none() && next.is_some();
    if is_open
        || marks
            .iter()
            .any(|mark| memmem::find(inside, mark).is_some())
    {
        return Some((Shape::Broken, SECTION.len()));
    }
    end.map(|end| (Shape::CData, SECTION.len() + end + 3))
}

/// The end of an instruction, which starts with a name and holds no tags.
fn instruction(rest: &[u8]) -> Option<(Shape, usize)> {
    let broken = Some((Shape::Broken, 2));
    if !starts_name(*rest.get(2)?) {
        return broken;
    }
    let mut at = 2;
    loop {
        at += memchr2(b'<', b'?', &rest[at..])?;
        match (rest[at], rest.get(at + 1)?) {
            (b'<', _) => return broken,
            (_, b'>') => return Some((Shape::Instruction, at + 2)),
            _ => at += 1,
        }
    }
}

/// The length of the mark that starts a comment, when no end was found for it and
/// there are programmes behind it.
fn hides_programmes(rest: &[u8]) -> Option<usize> {
    let hides = rest.starts_with(COMMENT) && memmem::find(rest, b"<programme ").is_some();
    hides.then_some(COMMENT.len())
}

/// A `<` before the end of a tag is not allowed in XML, so there the tag is broken
/// and the next one starts. A quote counts only where a value starts.
fn tag(rest: &[u8], shape: Shape) -> Option<(Shape, usize)> {
    let mut at = 1;
    let mut starts_value = false;
    while at < rest.len() {
        match rest[at] {
            b'>' => return Some((shape, at + 1)),
            b'<' => return Some((Shape::Broken, at)),
            quote @ (b'"' | b'\'') if starts_value => {
                let end = at + 1 + memchr2(quote, b'<', &rest[at + 1..])?;
                if rest[end] == b'<' {
                    return Some((Shape::Broken, end));
                }
                at = end;
                starts_value = false;
            }
            b'=' => starts_value = true,
            byte if byte.is_ascii_whitespace() => {}
            _ => starts_value = false,
        }
        at += 1;
    }
    None
}

fn doctype(rest: &[u8]) -> Option<usize> {
    let mut depth = 0_u32;
    let mut at = 1;
    while at < rest.len() {
        match rest[at] {
            b'>' if depth == 0 => return Some(at + 1),
            b'[' => depth += 1,
            b']' => depth = depth.saturating_sub(1),
            quote @ (b'"' | b'\'') => at += 1 + memchr(quote, &rest[at + 1..])?,
            b'<' if rest[at..].starts_with(b"<!--") => {
                at += 4 + memmem::find(&rest[at + 4..], b"-->")? + 2;
            }
            b'<' if rest[at..].starts_with(b"<?") => {
                at += 2 + memmem::find(&rest[at + 2..], b"?>")? + 1;
            }
            _ => {}
        }
        at += 1;
    }
    None
}

fn token(shape: Shape, text: &str) -> Token<'_> {
    let inner = |open: usize, close: usize| &text[open..text.len() - close];
    match shape {
        Shape::Text => Token::Text(text),
        Shape::CData => Token::CData(inner(9, 3)),
        Shape::Comment => Token::Comment(inner(4, 3)),
        Shape::Instruction => Token::Instruction(inner(2, 2)),
        Shape::Doctype => Token::Doctype(text),
        Shape::Broken => Token::Broken(text),
        Shape::Unfinished => Token::Unfinished,
        Shape::End => match inner(2, 1).trim_end() {
            name if is_name(name) => Token::End(name),
            _ => Token::Broken(text),
        },
        Shape::Tag => {
            let tag = inner(1, 1);
            let (tag, is_empty) = tag
                .strip_suffix('/')
                .map_or((tag, false), |tag| (tag, true));
            let end = tag.find(|character: char| character.is_ascii_whitespace());
            let (name, attributes) = tag.split_at(end.unwrap_or(tag.len()));
            if is_name(name) {
                Token::Start {
                    name,
                    attributes,
                    is_empty,
                }
            } else {
                Token::Broken(text)
            }
        }
    }
}

fn starts_name(byte: u8) -> bool {
    byte.is_ascii_alphabetic() || byte == b'_' || byte >= 0x80
}

/// Whether XML allows this as a name, with at most one prefix.
pub fn is_name(text: &str) -> bool {
    let starts = |each: char| {
        each.is_ascii_alphabetic()
            || matches!(each,
                '_' | '\u{c0}'..='\u{d6}' | '\u{d8}'..='\u{f6}' | '\u{f8}'..='\u{2ff}'
                | '\u{370}'..='\u{37d}' | '\u{37f}'..='\u{1fff}' | '\u{200c}' | '\u{200d}'
                | '\u{2070}'..='\u{218f}' | '\u{2c00}'..='\u{2fef}' | '\u{3001}'..='\u{d7ff}'
                | '\u{f900}'..='\u{fdcf}' | '\u{fdf0}'..='\u{fffd}' | '\u{10000}'..='\u{effff}')
    };
    let goes_on = |each: char| {
        starts(each)
            || each.is_ascii_digit()
            || matches!(
                each,
                '-' | '.' | '\u{b7}' | '\u{300}'..='\u{36f}' | '\u{203f}' | '\u{2040}'
            )
    };
    let is_part = |part: &str| part.starts_with(starts) && part.chars().all(goes_on);
    match text.split_once(':') {
        Some((prefix, name)) => is_part(prefix) && is_part(name),
        None => is_part(text),
    }
}

/// Faults that were put right while nothing was lost.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Repairs {
    /// Raw `&` and `<` in text.
    pub escaped: u64,
    /// Characters that XML does not allow.
    pub removed: u64,
    /// Names such as `&eacute;`, which only HTML has.
    pub named: u64,
    /// Tags that were closed or left out, and attributes without quotes.
    pub tags: u64,
    /// References to entities that nothing defines here. The name stays as text.
    pub unknown: u64,
}

/// Writes text so that every XML parser reads it, and changes only what none could.
pub fn write_text(raw: &str, out: &mut String, repairs: &mut Repairs) {
    write_clean(raw, None, out, repairs);
}

fn write_clean(raw: &str, quote: Option<char>, out: &mut String, repairs: &mut Repairs) {
    let mut done = 0;
    let bytes = raw.as_bytes();
    let mut at = 0;
    while at < bytes.len() {
        let is_suspect = matches!(bytes[at], b'&' | b'<' | b'>' | b'"' | 0..=0x1f | 0xef);
        if !is_suspect {
            at += 1;
            continue;
        }
        let start = at;
        at += 1;
        let instead: Cow<str> = match bytes[start] {
            b'&' => {
                let (length, instead) = reference(&raw[start..], repairs);
                at = start + length;
                match instead {
                    None => continue,
                    Some(instead) => instead,
                }
            }
            b'<' => {
                repairs.escaped += 1;
                "&lt;".into()
            }
            b'>' if quote.is_none() && ends_section(out, &raw[done..start]) => {
                repairs.escaped += 1;
                "&gt;".into()
            }
            b'"' if quote == Some('\'') => "&quot;".into(),
            b'\t' | b'\n' | b'\r' if quote.is_some() => " ".into(),
            b'\r' if bytes.get(at) != Some(&b'\n') => "\n".into(),
            b'\r' => "".into(),
            0..=0x1f if !b"\t\n".contains(&bytes[start]) => {
                repairs.removed += 1;
                "".into()
            }
            0xef if raw[start..].starts_with(['\u{fffe}', '\u{ffff}']) => {
                repairs.removed += 1;
                at = start + 3;
                "".into()
            }
            _ => continue,
        };
        out.push_str(&raw[done..start]);
        out.push_str(&instead);
        done = at;
    }
    out.push_str(&raw[done..]);
}

/// `]]>` may not be in text, also when it only arises by what is left out.
fn ends_section(written: &str, pending: &str) -> bool {
    match pending.len() {
        0 => written.ends_with("]]"),
        1 => pending == "]" && written.ends_with(']'),
        _ => pending.ends_with("]]"),
    }
}

/// The length of the reference at the start, and what is written instead of it.
fn reference(raw: &str, repairs: &mut Repairs) -> (usize, Option<Cow<'static, str>>) {
    const LONGEST: usize = 64;
    let body = &raw[1..];
    let end = body
        .bytes()
        .take(LONGEST)
        .position(|byte| !(byte.is_ascii_alphanumeric() || byte == b'#'));
    let name = match end {
        Some(end) if end > 0 && body.as_bytes()[end] == b';' => &body[..end],
        _ => {
            repairs.escaped += 1;
            return (1, Some("&amp;".into()));
        }
    };
    let length = name.len() + 2;
    if matches!(name, "amp" | "lt" | "gt" | "quot" | "apos") {
        return (length, None);
    }
    if let Some(number) = name.strip_prefix('#') {
        if character(number).is_some() {
            return (length, None);
        }
        repairs.removed += 1;
        return (length, Some("".into()));
    }
    if let Some(character) = html_character(name) {
        repairs.named += 1;
        return (length, Some(character.to_string().into()));
    }
    if name.starts_with(|first: char| first.is_ascii_alphabetic()) && !name.contains('#') {
        repairs.unknown += 1;
    } else {
        repairs.escaped += 1;
    }
    (1, Some("&amp;".into()))
}

fn character(number: &str) -> Option<char> {
    let code = match number.strip_prefix('x') {
        Some(digits) => u32::from_str_radix(digits, 16),
        None => number.parse(),
    };
    let character = char::from_u32(code.ok()?)?;
    let is_allowed = matches!(character, '\t' | '\n' | '\r' | ' '..='\u{fffd}' | '\u{10000}'..);
    is_allowed.then_some(character)
}

/// The text that written text stands for.
pub fn plain(written: &str) -> Cow<'_, str> {
    if !written.contains('&') {
        return written.into();
    }
    let mut out = String::with_capacity(written.len());
    let mut rest = written;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        let end = rest.find(';').unwrap_or(0);
        let character = match &rest[1.min(end)..end] {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            other => other.strip_prefix('#').and_then(character),
        };
        out.push(character.unwrap_or('&'));
        rest = &rest[if character.is_some() { end + 1 } else { 1 }..];
    }
    out.push_str(rest);
    out.into()
}

/// The opposite of [`plain`], fit for an attribute between double quotes too.
pub fn escape(text: &str) -> Cow<'_, str> {
    if !text.contains(['&', '<', '>', '"']) {
        return text.into();
    }
    let text = text.replace('&', "&amp;").replace('<', "&lt;");
    text.replace('>', "&gt;").replace('"', "&quot;").into()
}

/// The attributes of a tag, each once, with values that can be written between
/// double quotes. None when it cannot be told what they are.
pub fn attributes<'a>(raw: &'a str, repairs: &mut Repairs) -> Option<Vec<(&'a str, String)>> {
    let mut found: Vec<(&str, String)> = Vec::new();
    let mut rest = raw.trim_ascii_start();
    while !rest.is_empty() {
        let is_end = |character: char| character == '=' || character.is_ascii_whitespace();
        let (name, after) = rest.split_at(rest.find(is_end).unwrap_or(rest.len()));
        if !is_name(name) {
            return None;
        }
        let after = after.trim_ascii_start();
        let mut value = String::new();
        rest = match after.strip_prefix('=').map(str::trim_ascii_start) {
            None => {
                repairs.tags += 1;
                after
            }
            Some(after) => {
                if let Some(quote) = after.chars().next().filter(|first| "\"'".contains(*first)) {
                    let end = after[1..].find(quote)? + 1;
                    write_clean(&after[1..end], Some(quote), &mut value, repairs);
                    &after[end + 1..]
                } else {
                    repairs.tags += 1;
                    let end = after.find(|each: char| each.is_ascii_whitespace());
                    let (unquoted, rest) = after.split_at(end.unwrap_or(after.len()));
                    write_clean(unquoted, Some('\''), &mut value, repairs);
                    rest
                }
            }
        }
        .trim_ascii_start();
        if found.len() == MOST_ATTRIBUTES {
            return None;
        }
        if found.iter().any(|(known, _)| *known == name) {
            repairs.tags += 1;
        } else {
            found.push((name, value));
        }
    }
    Some(found)
}

fn html_character(name: &str) -> Option<char> {
    /// The names of the characters from U+00A0 to U+00FF, in their order.
    const LATIN: &str = "nbsp iexcl cent pound curren yen brvbar sect uml copy ordf laquo not shy \
        reg macr deg plusmn sup2 sup3 acute micro para middot cedil sup1 ordm raquo frac14 frac12 \
        frac34 iquest Agrave Aacute Acirc Atilde Auml Aring AElig Ccedil Egrave Eacute Ecirc Euml \
        Igrave Iacute Icirc Iuml ETH Ntilde Ograve Oacute Ocirc Otilde Ouml times Oslash Ugrave \
        Uacute Ucirc Uuml Yacute THORN szlig agrave aacute acirc atilde auml aring aelig ccedil \
        egrave eacute ecirc euml igrave iacute icirc iuml eth ntilde ograve oacute ocirc otilde \
        ouml divide oslash ugrave uacute ucirc uuml yacute thorn yuml";
    const OTHER: [(&str, char); 24] = [
        ("OElig", '\u{152}'),
        ("oelig", '\u{153}'),
        ("Scaron", '\u{160}'),
        ("scaron", '\u{161}'),
        ("Yuml", '\u{178}'),
        ("fnof", '\u{192}'),
        ("circ", '\u{2c6}'),
        ("tilde", '\u{2dc}'),
        ("ensp", '\u{2002}'),
        ("emsp", '\u{2003}'),
        ("thinsp", '\u{2009}'),
        ("ndash", '\u{2013}'),
        ("mdash", '\u{2014}'),
        ("lsquo", '\u{2018}'),
        ("rsquo", '\u{2019}'),
        ("sbquo", '\u{201a}'),
        ("ldquo", '\u{201c}'),
        ("rdquo", '\u{201d}'),
        ("bdquo", '\u{201e}'),
        ("bull", '\u{2022}'),
        ("hellip", '\u{2026}'),
        ("euro", '\u{20ac}'),
        ("trade", '\u{2122}'),
        ("rarr", '\u{2192}'),
    ];
    let latin = LATIN.split_ascii_whitespace().zip('\u{a0}'..='\u{ff}');
    let mut all = latin.chain(OTHER);
    all.find(|(known, _)| *known == name)
        .map(|(_, character)| character)
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    fn all(source: &str) -> Vec<String> {
        let mut tokens = Tokens::new(source.as_bytes());
        let mut found = Vec::new();
        while let Some((_, token)) = tokens.read().unwrap() {
            found.push(format!("{token:?}"));
        }
        found
    }

    fn text(raw: &str) -> (String, Repairs) {
        let (mut out, mut repairs) = (String::new(), Repairs::default());
        write_text(raw, &mut out, &mut repairs);
        (out, repairs)
    }

    #[test]
    fn walks_the_structure() {
        let source = "<?xml?><!DOCTYPE tv [<!ENTITY a '>'> <!-- ' --> <?x ' ?>]><tv a=\"x>y\"><b/><![CDATA[<c>]]><!--<d>--></tv >\n";
        assert_eq!(
            all(source),
            [
                "Instruction(\"xml\")",
                "Doctype(\"<!DOCTYPE tv [<!ENTITY a '>'> <!-- ' --> <?x ' ?>]>\")",
                "Start { name: \"tv\", attributes: \" a=\\\"x>y\\\"\", is_empty: false }",
                "Start { name: \"b\", attributes: \"\", is_empty: true }",
                "CData(\"<c>\")",
                "Comment(\"<d>\")",
                "End(\"tv\")",
                "Text(\"\\n\")",
            ]
        );
    }

    #[test]
    fn a_broken_tag_ends_at_the_next_one() {
        assert_eq!(
            all("a < 5\" <b x=\"1<c><3></d/><1d></ e>"),
            [
                "Text(\"a \")",
                "Broken(\"<\")",
                "Text(\" 5\\\" \")",
                "Broken(\"<b x=\\\"1\")",
                "Start { name: \"c\", attributes: \"\", is_empty: false }",
                "Broken(\"<\")",
                "Text(\"3>\")",
                "Broken(\"</d/>\")",
                "Broken(\"<\")",
                "Text(\"1d>\")",
                "Broken(\"</ e>\")",
            ]
        );
        for cut in [
            "<a",
            "<",
            "<!-",
            "<![CDATA[x]]",
            "<!-- x --",
            "<a b=\"",
            "<?x",
            "<!DOCTYPE x [",
        ] {
            assert_eq!(all(cut), ["Unfinished"], "{cut}");
        }
    }

    #[test]
    fn what_has_no_end_hides_no_programme() {
        let end = "</a></programme><programme b=\"\"><c>";
        for (source, starts) in [
            (format!("<a>see <!-- here{end}<!-- x -->"), 3),
            (format!("<a>see <!-- here{end}--> y"), 3),
            (format!("<a>see <!-- here{end}"), 3),
            (format!("<a>see <![CDATA[ here{end}<![CDATA[x]]>"), 3),
            (format!("<a>see <![CDATA[ here{end}]]>"), 3),
            (format!("<a>see <![CDATA[ here{end}"), 3),
            (format!("<a>see <? here{end}<?x?>"), 3),
            (format!("<a>see <?here{end}<?x?>"), 3),
            (
                "<a><!-- <programme b=\"\"></programme> --><![CDATA[<b>]]><?x y?z?></a>".to_owned(),
                1,
            ),
        ] {
            let found = all(&source);
            let tags = found
                .iter()
                .filter(|token| token.starts_with("Start"))
                .count();
            assert_eq!(tags, starts, "{source}\n{found:?}");
            assert!(!found.contains(&"Unfinished".to_owned()));
        }
    }

    /// Reading the same text again at every mark would take hours here.
    #[test]
    fn many_marks_are_read_in_one_go() {
        let comment = format!("<!--{}-->", "x".repeat(4 << 20));
        for mark in [
            "<![CDATA[",
            "<!--",
            "<?",
            "<?x",
            "<![CDATA[</programme",
            "<!--</programme",
        ] {
            let source = comment.clone() + &mark.repeat((2 << 20) / mark.len());
            let mut tokens = Tokens::new(source.as_bytes());
            let mut count = 0;
            while tokens.read().unwrap().is_some() {
                count += 1;
            }
            assert!(count > 100_000, "{mark} {count}");
        }
    }

    #[test]
    fn counts_lines() {
        let mut tokens = Tokens::new("<a>\n\n<b\n/>\n<c/>".as_bytes());
        let mut lines = Vec::new();
        while let Some((line, token)) = tokens.read().unwrap() {
            if matches!(token, Token::Start { .. }) {
                lines.push(line);
            }
        }
        assert_eq!(lines, [1, 3, 5]);
    }

    #[test]
    fn refuses_a_token_without_end() {
        let endless = io::repeat(b'x');
        let mut tokens = Tokens::new(endless);
        assert!(matches!(tokens.read(), Err(Stop::TooLong)));
    }

    #[test]
    fn repairs_text() {
        let (out, repairs) =
            text("Tom & Jerry &amp; &eacute;&#233;&#xe9;&#0;\u{1}&foo; < ]]> a\r\nb");
        assert_eq!(
            out,
            "Tom &amp; Jerry &amp; \u{e9}&#233;&#xe9;&amp;foo; &lt; ]]&gt; a\nb"
        );
        let expected = Repairs {
            escaped: 3,
            removed: 2,
            named: 1,
            tags: 0,
            unknown: 1,
        };
        assert_eq!(repairs, expected);
        assert_eq!(text("]]\u{e}>").0, "]]&gt;");
        assert_eq!(text("]\u{e}]>").0, "]]&gt;");
        assert_eq!(text("a&").0, "a&amp;");
        assert_eq!(text("&;").0, "&amp;;");
        assert_eq!(text("&1;").0, "&amp;1;");
        assert_eq!(text("x\u{ffff}y\u{fffd}").0, "xy\u{fffd}");
        assert_eq!(text(&format!("&{};", "a".repeat(90))).1.escaped, 1);
        assert_eq!(text("&hellip;&yuml;&nbsp;").0, "\u{2026}\u{ff}\u{a0}");
    }

    #[test]
    fn reads_attributes() {
        let mut repairs = Repairs::default();
        let mut read = |raw| attributes(raw, &mut repairs);
        assert_eq!(
            read(" a=\"1\" b = 'say \"x\"' c=\"p & q\nr\" "),
            Some(vec![
                ("a", "1".into()),
                ("b", "say &quot;x&quot;".into()),
                ("c", "p &amp; q r".into())
            ])
        );
        assert_eq!(
            read("a=1 b a='2'"),
            Some(vec![("a", "1".into()), ("b", String::new())])
        );
        let many = (0..=MOST_ATTRIBUTES)
            .map(|at| format!(" a{at}='1'"))
            .collect::<Vec<_>>()
            .concat();
        assert_eq!(read(&many), None);
        assert_eq!(read("=1"), None);
        assert_eq!(read("a='1"), None);
        assert_eq!((repairs.tags, repairs.escaped), (3, 1));
    }

    #[test]
    fn knows_the_names_that_xml_allows() {
        for name in ["a", "_a-1.b", "x:a", "\u{e9}t\u{e9}", "a\u{b7}"] {
            assert!(is_name(name), "{name}");
        }
        for name in [
            "", "1", "-a", ":a", "a:", "a:b:c", "a\u{d7}", "a b", "a\u{aa}", "x:1",
        ] {
            assert!(!is_name(name), "{name}");
        }
    }

    #[test]
    fn undoes_its_own_escapes() {
        for text in ["a & <b> \"c\" 'd'", "", "&amp;", "&"] {
            assert_eq!(plain(&escape(text)), text);
        }
        assert_eq!(plain("&#65;&#x42;&none;&"), "AB&none;&");
    }

    proptest! {
        #[test]
        fn covers_every_byte(source in "[<>/!a b\"'=&\\-\\[\\]?\n\u{e9}CDAT]{0,80}") {
            let mut tokens = Tokens::new(source.as_bytes());
            let mut length = 0;
            while tokens.read().unwrap().is_some() {
                prop_assert!(tokens.length > 0);
                length += tokens.length;
            }
            prop_assert_eq!(length, source.len());
        }

        #[test]
        fn written_text_is_read_by_a_strict_parser(raw in "[&;#x0-9a-z<>\\]\u{0}-\u{20}\u{fffe}\u{e9}\"']{0,40}") {
            let (written, _) = text(&raw);
            let document = format!("<a>{written}</a>");
            let mut reader = quick_xml::Reader::from_str(&document);
            let mut read = String::new();
            loop {
                match reader.read_event().unwrap() {
                    quick_xml::events::Event::Eof => break,
                    quick_xml::events::Event::Text(part) => read.push_str(&part),
                    quick_xml::events::Event::GeneralRef(part) => {
                        read.push_str(&plain(&format!("&{};", &*part)));
                    }
                    _ => {}
                }
            }
            prop_assert_eq!(read, plain(&written));
            prop_assert_eq!(&text(&written).0, &written);
        }
    }
}
