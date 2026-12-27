//! Reads a guide in XMLTV format, element by element, and keeps what is complete.

use std::fmt::Write as _;
use std::io::Read;

use crate::failure::Failure;
use crate::input;
use crate::text::{Decoder, name as shown};
use crate::xml::{self, MOST_TOKEN, Repairs, Stop, Token, Tokens, plain};

const MOST_DEPTH: usize = 64;
const MOST_COMMENTS: usize = 100;
const MOST_COMMENT_BYTES: usize = 1024 * 1024;
/// Places of faults that are remembered. The others are only counted.
const PLACES: usize = 5;

/// The order that the DTD of XMLTV gives. A strict reader refuses another one.
const PROGRAMME: [&str; 25] = [
    "title",
    "sub-title",
    "desc",
    "credits",
    "date",
    "category",
    "keyword",
    "language",
    "orig-language",
    "length",
    "icon",
    "url",
    "country",
    "episode-num",
    "video",
    "audio",
    "previously-shown",
    "premiere",
    "last-chance",
    "new",
    "subtitles",
    "rating",
    "star-rating",
    "review",
    "image",
];
const CHANNEL: [&str; 3] = ["display-name", "icon", "url"];
/// The elements that hold others and no text of their own.
const GROUPS: [&str; 6] = [
    "credits",
    "video",
    "audio",
    "subtitles",
    "rating",
    "star-rating",
];

/// A part of a channel or programme, such as one title.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Part {
    pub name: String,
    pub xml: String,
    /// Its text without any tags.
    pub text: String,
}

#[derive(Debug)]
pub struct Programme<'a> {
    pub line: u64,
    pub start: &'a str,
    pub stop: Option<&'a str>,
    pub pdc_start: Option<&'a str>,
    pub vps_start: Option<&'a str>,
    pub channel: &'a str,
    /// It shares its time with others, and says so.
    pub is_clump: bool,
    /// The other attributes, written out.
    pub rest: &'a str,
    /// What is in it, written out in the order of the DTD.
    pub body: &'a str,
    pub titles: &'a [String],
}

/// Takes what is in a guide, in the order of the file.
pub trait Sink {
    fn head(&mut self, attributes: Vec<(String, String)>);
    fn comment(&mut self, text: &str);
    fn channel(&mut self, id: &str, parts: Vec<Part>);
    fn programme(&mut self, programme: &Programme) -> Result<(), Failure>;
    /// An element that XMLTV does not have, written out.
    fn other(&mut self, xml: &str) -> Result<(), Failure>;
}

/// How many times something was seen, and the lines of the first few.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Places {
    pub count: u64,
    pub lines: Vec<u64>,
}

impl Places {
    pub fn add(&mut self, line: u64) {
        self.count += 1;
        if self.lines.len() < PLACES {
            self.lines.push(line);
        }
    }
}

/// What was wrong with the file itself.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Faults {
    pub repairs: Repairs,
    /// Bytes that were not in the encoding of the file.
    pub foreign: u64,
    /// Pieces of text between the elements, which belong to nothing.
    pub stray: u64,
    /// Characters that could not be read in the encoding of the file.
    pub unreadable: u64,
    /// The file defines entities of its own, which are not resolved.
    pub has_entities: bool,
    /// Programmes that stand in a comment, which hides them.
    pub hidden: u64,
    /// Channels and programmes that were not complete and were left out.
    pub incomplete: Places,
    /// The line where the file breaks off, and why.
    pub cut: Option<(u64, String)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Channel,
    Programme,
    Other,
}

struct Element {
    kind: Kind,
    name: String,
    line: u64,
    attributes: Vec<(String, String)>,
    /// The names of the open tags in it.
    open: Vec<String>,
    body: String,
    /// The rank and the end of each part in the body.
    parts: Vec<(usize, usize, String)>,
    text: String,
    texts: Vec<String>,
    is_damaged: bool,
    /// Something that is no text started inside a text, such as `desc` in `title`.
    has_part_in_text: bool,
    /// An end tag is known to be missing, so a part ends where the next one starts.
    ends_early: bool,
}

enum State {
    /// Before the first tag of the guide, or after the last one.
    Outside,
    Between,
    /// After a broken start of a channel or programme.
    Lost,
    Within(Box<Element>),
}

struct Reader<'a> {
    state: State,
    faults: Faults,
    sink: &'a mut dyn Sink,
    is_guide: bool,
    has_content: bool,
    comments: usize,
    comment_bytes: usize,
}

/// Reads a whole guide into `sink`. `file` is its name for messages.
pub fn read(file: &str, source: impl Read, sink: &mut dyn Sink) -> Result<Faults, Failure> {
    let mut tokens = Tokens::new(source);
    let mut reader = Reader {
        state: State::Outside,
        faults: Faults::default(),
        sink,
        is_guide: false,
        has_content: false,
        comments: 0,
        comment_bytes: 0,
    };
    let cut = loop {
        match tokens.read() {
            Ok(None) => break None,
            Ok(Some((_, Token::Unfinished))) => break Some("it ends there".to_owned()),
            Ok(Some((line, token))) => reader.take(line, token)?,
            Err(Stop::Read(error)) if input::is_too_large(&error) => {
                return Err(Failure::Failed(format!(
                    "{}: {error}. --max-size allows more",
                    shown(file)
                )));
            }
            Err(Stop::Read(error)) if !input::is_damage(&error) => {
                return Err(Failure::Failed(format!(
                    "{} cannot be read: {}",
                    shown(file),
                    crate::failure::reason(&error)
                )));
            }
            Err(Stop::Read(error)) => break Some(format!("the packed file is damaged: {error}")),
            Err(stop @ Stop::TooLong) => break Some(stop.to_string()),
        }
    };
    let line = tokens.line;
    let Decoder { foreign, lost, .. } = tokens.decoder;
    let is_open = !matches!(reader.state, State::Outside);
    reader.leave_open();
    let mut faults = reader.faults;
    if !reader.is_guide {
        let found = match cut {
            Some(reason) => format!("no guide was found before line {line}, where {reason}"),
            None => "it has no <tv> element, so it is not a guide in XMLTV format".to_owned(),
        };
        return Err(Failure::Failed(format!("{}: {found}", shown(file))));
    }
    faults.foreign = foreign;
    faults.unreadable = lost;
    faults.cut = match cut {
        Some(reason) => Some((line, reason)),
        None if is_open => Some((line, "it ends there without </tv>".to_owned())),
        None => None,
    };
    Ok(faults)
}

impl Reader<'_> {
    fn take(&mut self, line: u64, token: Token) -> Result<(), Failure> {
        if let Token::Comment(text) = token {
            self.faults.hidden += text.matches("<programme ").count() as u64;
        }
        if let State::Within(element) = &mut self.state {
            match element.take(token, &mut self.faults.repairs) {
                Step::Inside => return Ok(()),
                Step::Complete => return self.finish(),
                Step::Interrupted => {}
            }
        }
        self.take_between(line, token)
    }

    fn take_between(&mut self, line: u64, token: Token) -> Result<(), Failure> {
        if let Token::Comment(text) = token
            && text.contains("<programme ")
            && !is_comment(text)
        {
            // Nobody can tell where such a comment was meant to end.
            self.faults.incomplete.add(line);
        }
        let is_outside = matches!(self.state, State::Outside);
        match token {
            Token::Start {
                name: "tv",
                attributes,
                is_empty,
            } => {
                self.leave_open();
                let read = xml::attributes(attributes, &mut self.faults.repairs);
                self.sink.head(owned(read.unwrap_or_default()));
                self.is_guide = true;
                self.state = if is_empty {
                    State::Outside
                } else {
                    State::Between
                };
            }
            Token::End("tv") => {
                self.leave_open();
                self.state = State::Outside;
            }
            Token::Comment(text) if !self.has_content => {
                self.comments += 1;
                self.comment_bytes += text.len();
                let is_little =
                    self.comments <= MOST_COMMENTS && self.comment_bytes <= MOST_COMMENT_BYTES;
                if is_little && is_comment(text) {
                    self.sink.comment(text);
                }
            }
            Token::Doctype(text) => self.faults.has_entities |= text.contains("<!ENTITY"),
            _ if is_outside => {}
            Token::Start {
                name,
                attributes,
                is_empty,
            } => {
                self.leave_open();
                return self.start(line, name, attributes, is_empty);
            }
            Token::End("programme" | "channel") if matches!(self.state, State::Lost) => {
                self.state = State::Between;
            }
            _ if matches!(self.state, State::Lost) => {}
            Token::Broken(text) => {
                let is_start = ["<programme", "<channel"]
                    .iter()
                    .any(|start| text.starts_with(start));
                if is_start {
                    self.leave_open();
                    self.faults.incomplete.add(line);
                    self.state = State::Lost;
                } else {
                    self.faults.stray += 1;
                }
            }
            Token::Text(text) if text.trim_ascii().is_empty() => {}
            Token::Text(_) | Token::CData(_) | Token::End(_) => self.faults.stray += 1,
            Token::Comment(_) | Token::Instruction(_) | Token::Unfinished => {}
        }
        Ok(())
    }

    fn start(
        &mut self,
        line: u64,
        name: &str,
        attributes: &str,
        is_empty: bool,
    ) -> Result<(), Failure> {
        self.has_content = true;
        let kind = match name {
            "channel" => Kind::Channel,
            "programme" => Kind::Programme,
            _ => Kind::Other,
        };
        let attributes = xml::attributes(attributes, &mut self.faults.repairs);
        // A title on its own is what is left of a programme.
        let is_piece = kind == Kind::Other && rank(&PROGRAMME, name) < PROGRAMME.len();
        let Some(attributes) = attributes.filter(|_| !is_piece) else {
            if !matches!(self.state, State::Lost) {
                self.faults.incomplete.add(line);
            }
            self.state = State::Lost;
            return Ok(());
        };
        let element = Element::new(kind, name.to_owned(), line, owned(attributes));
        self.state = State::Within(Box::new(element));
        if is_empty { self.finish() } else { Ok(()) }
    }

    /// Gives up the element that is open, because something starts that cannot be
    /// in it.
    fn leave_open(&mut self) {
        if let State::Within(element) = &self.state {
            self.faults.incomplete.add(element.line);
            self.state = State::Between;
        }
    }

    fn finish(&mut self) -> Result<(), Failure> {
        let State::Within(mut element) = std::mem::replace(&mut self.state, State::Between) else {
            return Ok(());
        };
        if element.is_damaged {
            self.faults.incomplete.add(element.line);
            return Ok(());
        }
        let mut take = |wanted: &str| {
            let at = element
                .attributes
                .iter()
                .position(|(name, _)| name == wanted)?;
            Some(element.attributes.remove(at).1)
        };
        match element.kind {
            Kind::Channel => match take("id") {
                Some(id) => self.sink.channel(&plain(&id), element.into_parts()),
                None => self.faults.incomplete.add(element.line),
            },
            Kind::Programme => {
                let (start, channel) = (take("start"), take("channel"));
                let (Some(start), Some(channel)) = (start, channel) else {
                    self.faults.incomplete.add(element.line);
                    return Ok(());
                };
                let (stop, pdc_start, vps_start) =
                    (take("stop"), take("pdc-start"), take("vps-start"));
                let clump = element
                    .attributes
                    .iter()
                    .find(|(name, _)| name == "clumpidx");
                let is_clump = clump.is_some_and(|(_, index)| index != "0/1");
                let mut rest = String::new();
                write_attributes(&element.attributes, &mut rest);
                let body = element.ordered();
                self.sink.programme(&Programme {
                    line: element.line,
                    start: &start,
                    stop: stop.as_deref(),
                    pdc_start: pdc_start.as_deref(),
                    vps_start: vps_start.as_deref(),
                    channel: &plain(&channel),
                    is_clump,
                    rest: &rest,
                    body: &body,
                    titles: &element.texts,
                })?;
            }
            Kind::Other => {
                let mut xml = format!("<{}", element.name);
                write_attributes(&element.attributes, &mut xml);
                xml.push('>');
                xml.push_str(&element.body);
                _ = write!(xml, "</{}>", element.name);
                self.sink.other(&xml)?;
            }
        }
        Ok(())
    }
}

enum Step {
    Inside,
    Complete,
    /// The token cannot be in this element, which therefore never ended.
    Interrupted,
}

impl Element {
    fn new(kind: Kind, name: String, line: u64, attributes: Vec<(String, String)>) -> Self {
        Self {
            kind,
            name,
            line,
            attributes,
            open: Vec::new(),
            body: String::new(),
            parts: Vec::new(),
            text: String::new(),
            texts: Vec::new(),
            is_damaged: false,
            has_part_in_text: false,
            ends_early: false,
        }
    }

    /// Reads what it has once more, now that an end tag turned out to be missing.
    /// Until then a part inside a text could have been meant that way.
    fn read_again(&mut self, repairs: &mut Repairs) {
        let attributes = std::mem::take(&mut self.attributes);
        let mut again = Self::new(self.kind, self.name.clone(), self.line, attributes);
        again.ends_early = true;
        let mut tokens = Tokens::new(self.body.as_bytes());
        while let Ok(Some((_, token))) = tokens.read() {
            again.take(token, repairs);
        }
        *self = again;
    }

    fn take(&mut self, token: Token, repairs: &mut Repairs) -> Step {
        match token {
            Token::Start {
                name: "programme" | "channel" | "tv",
                ..
            }
            | Token::End("tv") => return Step::Interrupted,
            Token::End(name) if name == self.name && !self.open.iter().any(|open| open == name) => {
                if !self.is_damaged && !self.open.is_empty() && self.has_part_in_text {
                    self.read_again(repairs);
                }
                while !self.is_damaged && !self.open.is_empty() {
                    repairs.tags += 1;
                    self.close();
                }
                return Step::Complete;
            }
            _ if self.is_damaged => return Step::Inside,
            Token::Start {
                name,
                attributes,
                is_empty,
            } => self.start(name, attributes, is_empty, repairs),
            Token::End(name) => self.end(name, repairs),
            Token::Text(text) => self.write(text, repairs),
            Token::CData(text) => {
                let has_control = text
                    .chars()
                    .any(|each| each.is_control() && !"\t\n\r".contains(each));
                if has_control || text.contains(['\u{fffe}', '\u{ffff}']) {
                    self.write(&xml::escape(text), repairs);
                } else {
                    self.body.push_str("<![CDATA[");
                    self.body.push_str(text);
                    self.body.push_str("]]>");
                    self.text.push_str(text);
                }
            }
            Token::Comment(text) => {
                if is_comment(text) {
                    _ = write!(self.body, "<!--{text}-->");
                }
            }
            Token::Broken(text) => self.broken(text, repairs),
            Token::Instruction(_) | Token::Doctype(_) | Token::Unfinished => {}
        }
        if self.body.len() > MOST_TOKEN {
            self.is_damaged = true;
            self.body = String::new();
        }
        Step::Inside
    }

    fn start(&mut self, name: &str, attributes: &str, is_empty: bool, repairs: &mut Repairs) {
        let is_part = |name: &str| rank(self.order(), name) < self.order().len();
        if is_part(name)
            && let [outer] = &self.open[..]
            && is_part(outer)
            && !GROUPS.contains(&outer.as_str())
        {
            if self.ends_early {
                repairs.tags += 1;
                self.close();
            } else {
                self.has_part_in_text = true;
            }
        }
        if self.open.len() == MOST_DEPTH {
            self.is_damaged = true;
            return;
        }
        let Some(attributes) = xml::attributes(attributes, repairs) else {
            self.is_damaged = true;
            return;
        };
        if self.open.is_empty() {
            self.text.clear();
        }
        self.body.push('<');
        self.body.push_str(name);
        for (name, value) in &attributes {
            _ = write!(self.body, " {name}=\"{value}\"");
        }
        self.open.push(name.to_owned());
        if is_empty {
            self.body.push_str("/>");
            self.closed(name);
        } else {
            self.body.push('>');
        }
    }

    fn end(&mut self, name: &str, repairs: &mut Repairs) {
        let Some(at) = self.open.iter().rposition(|open| open == name) else {
            repairs.tags += 1;
            return;
        };
        while self.open.len() > at + 1 {
            repairs.tags += 1;
            self.close();
        }
        self.close();
    }

    fn close(&mut self) {
        if let Some(name) = self.open.last().cloned() {
            _ = write!(self.body, "</{name}>");
            self.closed(&name);
        }
    }

    fn closed(&mut self, name: &str) {
        self.open.pop();
        if self.open.is_empty() {
            let rank = rank(self.order(), name);
            self.parts.push((rank, self.body.len(), name.to_owned()));
            if name == "title" || self.kind == Kind::Channel {
                self.texts.push(std::mem::take(&mut self.text));
            }
        }
    }

    fn broken(&mut self, text: &str, repairs: &mut Repairs) {
        let innermost = self.open.last().map(String::as_str);
        let is_end = |name: &str| {
            let rest = text
                .strip_prefix("</")
                .and_then(|rest| rest.strip_prefix(name));
            rest.is_some_and(|rest| rest.trim_ascii().is_empty())
        };
        match innermost {
            Some(name) if is_end(name) => {
                repairs.tags += 1;
                self.close();
            }
            Some(name) if !GROUPS.contains(&name) => self.write(text, repairs),
            _ if text == "<" => self.write(text, repairs),
            _ if matches!(text, "<!--" | "<![CDATA[" | "<?") => repairs.tags += 1,
            _ => self.is_damaged = true,
        }
    }

    fn write(&mut self, text: &str, repairs: &mut Repairs) {
        let start = self.body.len();
        xml::write_text(text, &mut self.body, repairs);
        self.text.push_str(&plain(&self.body[start..]));
    }

    fn order(&self) -> &'static [&'static str] {
        match self.kind {
            Kind::Channel => &CHANNEL,
            Kind::Programme => &PROGRAMME,
            Kind::Other => &[],
        }
    }

    /// The parts, each with what is in front of it, and the text behind the last.
    fn pieces(&self) -> Vec<(usize, &str, &str)> {
        let mut start = 0;
        let mut pieces = Vec::new();
        for (rank, end, name) in &self.parts {
            pieces.push((*rank, name.as_str(), self.body[start..*end].trim_ascii()));
            start = *end;
        }
        pieces.sort_by_key(|(rank, ..)| *rank);
        let rest = self.body[start..].trim_ascii();
        if !rest.is_empty() {
            pieces.push((usize::MAX, "", rest));
        }
        pieces
    }

    fn ordered(&self) -> String {
        let mut out = String::with_capacity(self.body.len() + 8 * self.parts.len());
        for (_, _, xml) in self.pieces() {
            out.push_str("    ");
            out.push_str(xml);
            out.push('\n');
        }
        out
    }

    fn into_parts(self) -> Vec<Part> {
        let mut texts = self.texts.iter();
        let mut parts = Vec::new();
        let mut start = 0;
        for (rank, end, name) in &self.parts {
            let part = Part {
                name: name.clone(),
                xml: self.body[start..*end].trim_ascii().to_owned(),
                text: texts.next().cloned().unwrap_or_default(),
            };
            parts.push((*rank, part));
            start = *end;
        }
        parts.sort_by_key(|(rank, _)| *rank);
        parts.into_iter().map(|(_, part)| part).collect()
    }
}

/// The place of a part of a channel in the order of the DTD, last when it is none.
pub fn channel_rank(name: &str) -> usize {
    rank(&CHANNEL, name)
}

fn rank(order: &[&str], name: &str) -> usize {
    let known = order.iter().position(|known| *known == name);
    known.unwrap_or(order.len())
}

fn owned(attributes: Vec<(&str, String)>) -> Vec<(String, String)> {
    let owned = |(name, value): (&str, String)| (name.to_owned(), value);
    attributes.into_iter().map(owned).collect()
}

pub fn write_attributes(attributes: &[(String, String)], out: &mut String) {
    for (name, value) in attributes {
        _ = write!(out, " {name}=\"{value}\"");
    }
}

fn is_comment(text: &str) -> bool {
    let is_allowed = |each: char| !each.is_control() || "\t\n\r".contains(each);
    !text.contains("--") && !text.ends_with('-') && text.chars().all(is_allowed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct Seen {
        head: Vec<(String, String)>,
        comments: Vec<String>,
        channels: Vec<(String, Vec<String>, Vec<String>)>,
        programmes: Vec<String>,
        titles: Vec<String>,
        other: Vec<String>,
    }

    impl Sink for Seen {
        fn head(&mut self, attributes: Vec<(String, String)>) {
            self.head.extend(attributes);
        }
        fn comment(&mut self, text: &str) {
            self.comments.push(text.to_owned());
        }
        fn channel(&mut self, id: &str, parts: Vec<Part>) {
            let texts = parts.iter().map(|part| part.text.clone()).collect();
            let xml = parts.into_iter().map(|part| part.xml).collect();
            self.channels.push((id.to_owned(), xml, texts));
        }
        fn programme(&mut self, programme: &Programme) -> Result<(), Failure> {
            self.programmes.push(format!(
                "{} {} {}{}|{}",
                programme.start,
                programme.stop.unwrap_or("-"),
                programme.channel,
                programme.rest,
                programme.body.trim_ascii().replace("\n    ", "")
            ));
            self.titles.extend_from_slice(programme.titles);
            Ok(())
        }
        fn other(&mut self, xml: &str) -> Result<(), Failure> {
            self.other.push(xml.to_owned());
            Ok(())
        }
    }

    fn guide(inner: &str) -> (Seen, Faults) {
        let mut seen = Seen::default();
        let source = format!("<tv>{inner}</tv>");
        let faults = read("a.xml", source.as_bytes(), &mut seen).unwrap();
        (seen, faults)
    }

    /// The body of one programme, after reading it.
    fn body(inner: &str) -> (String, Faults) {
        let (seen, faults) = guide(&format!(
            "<programme start=\"1\" channel=\"a\">{inner}</programme>"
        ));
        let body = seen
            .programmes
            .first()
            .map(|all| all.split_once('|').unwrap().1.to_owned());
        (body.unwrap_or_else(|| "none".into()), faults)
    }

    #[test]
    fn keeps_everything_that_is_in_a_guide() {
        let source = "<?xml version='1.0'?><!-- free to use --><!DOCTYPE tv><tv date='2026' xmlns:x='urn:x'>\
            <channel id='a&amp;b'><icon src='i'/><display-name lang='nl'>E&eacute;n</display-name><lcn>1</lcn></channel>\
            <x:more n='1'><y/>z</x:more>\
            <programme start='1' stop='2' channel='a&amp;b' clumpidx='0/2' showview='7'>\
            <title lang='nl'>T <![CDATA[<1>]]></title><title>U</title><new/><x-stream>7</x-stream><!-- c --></programme></tv>";
        let mut seen = Seen::default();
        let faults = read("a.xml", source.as_bytes(), &mut seen).unwrap();
        assert_eq!(faults.repairs.named, 1);
        assert_eq!(seen.head[0], ("date".into(), "2026".into()));
        assert_eq!(seen.comments, [" free to use "]);
        assert_eq!(seen.channels[0].0, "a&b");
        assert_eq!(
            seen.channels[0].1,
            [
                "<display-name lang=\"nl\">E\u{e9}n</display-name>",
                "<icon src=\"i\"/>",
                "<lcn>1</lcn>"
            ]
        );
        assert_eq!(seen.other, ["<x:more n=\"1\"><y/>z</x:more>"]);
        assert_eq!(
            seen.programmes,
            [
                "1 2 a&b clumpidx=\"0/2\" showview=\"7\"|<title lang=\"nl\">T <![CDATA[<1>]]></title><title>U</title><new/><x-stream>7</x-stream><!-- c -->"
            ]
        );
        assert_eq!(seen.titles, ["T <1>", "U"]);
    }

    #[test]
    fn puts_parts_in_the_order_of_the_dtd() {
        let (body, faults) =
            body("<category>c</category><desc>1</desc><title>t</title><desc>2</desc>");
        assert_eq!(
            body,
            "<title>t</title><desc>1</desc><desc>2</desc><category>c</category>"
        );
        assert_eq!(faults, Faults::default());
    }

    #[test]
    fn repairs_what_is_clear() {
        for (inner, expected) in [
            ("<title>A & B</title>", "<title>A &amp; B</title>"),
            ("<desc>1 < 2 <3</desc>", "<desc>1 &lt; 2 &lt;3</desc>"),
            ("<desc>a <b</desc>", "<desc>a &lt;b</desc>"),
            ("<desc>a<br>b</desc>", "<desc>a<br>b</br></desc>"),
            ("<title>a<desc>b</desc>", "<title>a</title><desc>b</desc>"),
            (
                "<title>a</title<desc>b</desc>",
                "<title>a</title><desc>b</desc>",
            ),
            ("<title>a</title></b>", "<title>a</title>"),
            ("<title lang=en>a", "<title lang=\"en\">a</title>"),
            ("<desc><![CDATA[a\u{1}<]]></desc>", "<desc>a&lt;</desc>"),
            ("<desc>a <!-- b</desc>", "<desc>a &lt;!-- b</desc>"),
            (
                "<title>a</title><!-- <desc>b</desc>",
                "<title>a</title><desc>b</desc>",
            ),
        ] {
            let (body, faults) = body(inner);
            assert_eq!(body, expected, "{inner}");
            assert_ne!(faults.repairs, Repairs::default(), "{inner}");
            assert_eq!(faults.incomplete.count, 0, "{inner}");
        }
    }

    #[test]
    fn keeps_a_part_inside_another_one_when_its_end_is_there() {
        for inner in [
            "<title>a<desc>b</desc>c</title>",
            "<title>a</title><subtitle type=\"x\"><language>b</language></subtitle>",
            "<title>a</title><review type=\"url\"><url>b</url></review>",
        ] {
            let (body, faults) = body(inner);
            assert_eq!(body, inner);
            assert_eq!(faults, Faults::default(), "{inner}");
        }
    }

    #[test]
    fn leaves_out_only_what_is_damaged() {
        let good = "<programme start='1' channel='a'><title>good</title></programme>";
        for bad in [
            "<programme start='2' channel='a'><title>bad</title>",
            "<programme start='2' <title>bad</title></programme>",
            "<programme start='2'><title>bad</title></programme>",
            "<programme channel='a'><title>bad</title></programme>",
            "<programme start='2' channel='a'><title lang='x</title></programme>",
            "<programme start='2' channel='a' ='3'><title>bad</title></programme>",
            "<channel><display-name>bad</display-name></channel>",
            "<title>bad</title><desc>bad</desc></programme>",
        ] {
            let (seen, faults) = guide(&format!("{good}\n{bad}\n{good}"));
            assert_eq!(seen.titles, ["good", "good"], "{bad}");
            assert_eq!(faults.incomplete.count, 1, "{bad}");
            assert_eq!(faults.incomplete.lines, [2], "{bad}");
            assert_eq!(faults.cut, None);
        }
    }

    #[test]
    fn says_where_a_guide_breaks_off() {
        let good = "<tv>\n<programme start='1' channel='a'><title>good</title></programme>\n";
        for (rest, incomplete) in [
            ("", 0),
            ("<programme start='2' cha", 0),
            ("<programme start='2' channel='a'><title>b", 1),
        ] {
            let mut seen = Seen::default();
            let faults = read("a", format!("{good}{rest}").as_bytes(), &mut seen).unwrap();
            assert_eq!(seen.titles, ["good"]);
            assert_eq!(faults.incomplete.count, incomplete);
            assert_eq!(faults.cut.unwrap().0, 3, "{rest}");
        }
    }

    #[test]
    fn refuses_what_is_no_guide() {
        for source in ["", "<html><p>404</p></html>", "<!-- <tv> -->", "<html"] {
            let error = read("a.xml", source.as_bytes(), &mut Seen::default());
            assert!(error.unwrap_err().to_string().starts_with("a.xml: "));
        }
    }

    #[test]
    fn goes_on_in_a_second_document() {
        let one = "<?xml?><tv><programme start='1' channel='a'><title>x</title></programme></tv>\n";
        let mut seen = Seen::default();
        let faults = read("a", format!("{one}{one}").as_bytes(), &mut seen).unwrap();
        assert_eq!(seen.titles, ["x", "x"]);
        assert_eq!(faults, Faults::default());
    }

    #[test]
    fn a_deep_nest_is_left_out() {
        let (body, faults) = body(&format!("<title>{}</title>", "<b>".repeat(100)));
        assert_eq!((body.as_str(), faults.incomplete.count), ("none", 1));
        let huge = "x".repeat(MOST_TOKEN - 9);
        let (body, faults) = self::body(&format!("<desc>{huge}</desc><desc>{huge}</desc>"));
        assert_eq!((body.as_str(), faults.incomplete.count), ("none", 1));
    }
}
