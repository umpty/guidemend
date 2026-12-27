//! Reads all guides into one index. The text of the programmes goes to a file on
//! the disk, so that a guide of any size fits in memory.

use std::collections::hash_map::RandomState;
use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::hash::BuildHasher;
use std::io::{self, BufWriter, Read, Seek, SeekFrom, Write};
use std::path::Path;

use crate::failure::{Failure, reason};
use crate::guide::{self, Faults, Part, Places, Programme, Sink};
use crate::rules::{Rules, SourceName, Times};
use crate::time::{self, Reading, Stamp, Unread};

const MOST_PROGRAMMES: usize = 5_000_000;
const MOST_CHANNELS: usize = 200_000;
const MOST_CHANNEL_BYTES: usize = 64 * 1024 * 1024;
/// Attributes of the guides themselves, of which the DTD has six.
const MOST_HEAD: usize = 256;
const LONGEST_TITLE: usize = 120;
const MOST_TITLE_BYTES: usize = 64 * 1024 * 1024;
/// How much is read at once from programmes that follow each other.
const BLOCK: usize = 256 * 1024;

#[derive(Debug)]
pub struct Source {
    pub name: SourceName,
    pub faults: Faults,
    pub channels: usize,
    pub programmes: u64,
    /// Programmes whose start is no time.
    pub unplaced: Places,
    /// The first of those starts.
    pub unplaced_example: String,
    /// Programmes without a title, which the DTD asks for.
    pub untitled: u64,
    /// Ends that are no time, which were left out.
    pub unread_stops: u64,
    /// Times in another notation, which are written in that of XMLTV.
    pub rewritten: u64,
    /// Times that a zone has twice, or never.
    pub twice: u64,
    pub never: u64,
}

#[derive(Debug)]
pub struct Channel {
    pub id: String,
    pub parts: Vec<Part>,
    /// The guides that describe it, each as many times as it does.
    pub described: Vec<u16>,
}

impl Channel {
    pub fn is_described_by(&self, guide: usize) -> bool {
        self.described.iter().any(|by| usize::from(*by) == guide)
    }

    pub fn names(&self) -> impl Iterator<Item = &str> {
        let names = self.parts.iter().filter(|part| part.name == "display-name");
        names
            .map(|part| part.text.trim())
            .filter(|name| !name.is_empty())
    }
}

/// One programme, without its text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Airing {
    pub channel: u32,
    pub source: u16,
    pub is_clump: bool,
    pub start: i64,
    pub stop: Option<i64>,
    /// The offset from UTC that the guide states, after the rules.
    pub offset: Option<i32>,
    /// Its place in the file with the text.
    pub at: u64,
    pub length: u32,
    pub digest: u64,
    /// Up to two titles, made comparable.
    pub titles: [u32; 2],
}

/// Where the text of the programmes goes.
#[derive(Debug, Clone, Copy)]
pub enum Keep<'a> {
    /// Nowhere: only times and titles are wanted. The programmes are then in the order
    /// of channel, guide and time.
    Titles,
    /// To a file in this directory, which has no name and is gone at the end.
    Text(&'a Path),
}

pub struct Guides {
    pub sources: Vec<Source>,
    pub channels: Vec<Channel>,
    pub airings: Vec<Airing>,
    /// The attributes of the first guide that has any.
    pub head: Vec<(String, String)>,
    pub comments: Vec<String>,
    pub titles: Titles,
    /// Elements that XMLTV does not have, by their place in the text.
    pub others: Vec<(u64, u32)>,
    pub text: Option<Text>,
    /// The rules of which nothing was found, in words.
    pub unused: Vec<String>,
}

/// Titles by number, in one piece of text. Number 0 is no title.
#[derive(Debug, Default)]
pub struct Titles {
    text: String,
    ends: Vec<u32>,
}

impl Titles {
    /// Past the limit a title keeps its number and loses its text. Equal titles are
    /// still equal then, and only parts of each other are not seen any more.
    pub fn add(&mut self, title: &str) -> u32 {
        if self.text.len() + title.len() <= MOST_TITLE_BYTES {
            self.text.push_str(title);
        }
        self.ends
            .push(u32::try_from(self.text.len()).unwrap_or(u32::MAX));
        u32::try_from(self.ends.len()).unwrap_or(0)
    }

    pub fn get(&self, number: u32) -> &str {
        let end = |number: u32| {
            let at = usize::try_from(number).ok()?.checked_sub(1)?;
            usize::try_from(*self.ends.get(at)?).ok()
        };
        let start = number.checked_sub(1).and_then(end).unwrap_or(0);
        end(number)
            .and_then(|end| self.text.get(start..end))
            .unwrap_or_default()
    }
}

/// What is known about a channel, to add only what is new.
#[derive(Default)]
struct Described {
    names: HashSet<String>,
    kinds: HashSet<String>,
}

/// The programme before this one on the same channel.
#[derive(Clone, Copy)]
struct Last {
    start: i64,
    /// What the clock showed at its end, and when that was.
    end: Option<(i64, i64)>,
}

struct Route<'a> {
    channel: u32,
    times: Option<&'a Times>,
    last: Option<Last>,
}

struct Collector<'a> {
    rules: &'a Rules,
    source: u16,
    ids: HashMap<String, u32>,
    routes: HashMap<String, Route<'a>>,
    known_titles: HashMap<u64, u32>,
    random: RandomState,
    text: Option<Spool>,
    channel_bytes: usize,
    described: HashMap<u32, Described>,
    is_full: bool,
    record: String,
    guides: Guides,
}

/// Reads the guides in their order. `open` gives the content of each.
pub fn collect<R: Read>(
    names: &[SourceName],
    rules: &Rules,
    keep: Keep,
    mut open: impl FnMut(usize) -> Result<R, Failure>,
) -> Result<Guides, Failure> {
    let text = match keep {
        Keep::Titles => None,
        Keep::Text(directory) => Some(Spool::new(directory)?),
    };
    let mut collector = Collector {
        rules,
        source: 0,
        ids: HashMap::new(),
        routes: HashMap::new(),
        known_titles: HashMap::new(),
        random: RandomState::new(),
        text,
        channel_bytes: 0,
        described: HashMap::new(),
        is_full: false,
        record: String::new(),
        guides: Guides {
            sources: Vec::new(),
            channels: Vec::new(),
            airings: Vec::new(),
            head: Vec::new(),
            comments: Vec::new(),
            titles: Titles::default(),
            others: Vec::new(),
            text: None,
            unused: Vec::new(),
        },
    };
    let mut seen_channels = Vec::new();
    for (at, name) in names.iter().enumerate() {
        collector.source =
            u16::try_from(at).map_err(|_| Failure::Usage("too many guides at once".to_owned()))?;
        collector.routes = HashMap::new();
        collector.guides.sources.push(Source {
            name: name.clone(),
            faults: Faults::default(),
            channels: 0,
            programmes: 0,
            unplaced: Places::default(),
            unplaced_example: String::new(),
            untitled: 0,
            unread_stops: 0,
            rewritten: 0,
            twice: 0,
            never: 0,
        });
        let faults = guide::read(&name.given, open(at)?, &mut collector)?;
        if collector.is_full {
            return Err(Failure::Failed(format!(
                "{}: the guides have more than {} channels, or too much is said about them",
                crate::text::name(&name.given),
                crate::report::grouped(MOST_CHANNELS as u64)
            )));
        }
        let source = collector.source();
        source.faults = faults;
        let channels = collector.routes.len();
        collector.source().channels = channels;
        seen_channels.push(std::mem::take(&mut collector.routes).into_keys().collect());
    }
    let mut guides = collector.guides;
    for channel in &mut guides.channels {
        channel
            .parts
            .sort_by_key(|part| guide::channel_rank(&part.name));
    }
    if matches!(keep, Keep::Titles) {
        // Each channel of each guide is then one piece, in the order of time.
        let order = |airing: &Airing| (airing.channel, airing.source, airing.start, airing.at);
        guides.airings.sort_unstable_by_key(order);
    }
    guides.unused = unused(rules, names, &seen_channels);
    guides.text = collector.text.map(Spool::finish).transpose()?;
    Ok(guides)
}

fn unused(rules: &Rules, names: &[SourceName], seen: &[HashSet<String>]) -> Vec<String> {
    use crate::text::name as shown;
    let mut unused = Vec::new();
    for name in &rules.absent {
        unused.push(format!("{} is not among the guides", shown(name)));
    }
    let source = |at: usize| shown(&names[at].given);
    for times in &rules.times {
        let mut is_there = true;
        for channel in times.channels.iter().flatten() {
            if !seen[times.source].contains(channel) {
                is_there = false;
                let channel = shown(channel);
                unused.push(format!(
                    "[[times]]: {} has no channel {channel}",
                    source(times.source)
                ));
            }
        }
        if is_there && !times.is_used.get() && times.zone.is_some() {
            let zone = times.zone.as_ref().map_or("", |zone| &zone.name);
            unused.push(format!(
                "[[times]]: {} has no time without a zone, so {zone} changed nothing. \
                 ignore-offsets = true reads the others that way too",
                source(times.source)
            ));
        }
    }
    for rename in &rules.rename {
        if !seen[rename.source].contains(&rename.channel) {
            let channel = shown(&rename.channel);
            unused.push(format!(
                "[[rename]]: {} has no channel {channel}",
                source(rename.source)
            ));
        }
    }
    for prefer in &rules.prefer {
        let mut own = seen[prefer.source].iter();
        if !own.any(|id| rules.renamed(prefer.source, id) == prefer.channel) {
            unused.push(format!(
                "[[prefer]]: {} has no channel {}",
                source(prefer.source),
                shown(&prefer.channel)
            ));
        }
    }
    unused
}

impl<'a> Collector<'a> {
    fn source(&mut self) -> &mut Source {
        self.guides
            .sources
            .last_mut()
            .expect("a source is added before it is read")
    }

    fn route(&mut self, id: &str) -> &mut Route<'a> {
        if !self.routes.contains_key(id) {
            let source = usize::from(self.source);
            let to = self.rules.renamed(source, id);
            let channel = if let Some(channel) = self.ids.get(to) {
                *channel
            } else {
                let next = self.guides.channels.len();
                self.channel_bytes += to.len();
                self.is_full |= next >= MOST_CHANNELS || self.channel_bytes > MOST_CHANNEL_BYTES;
                let next = u32::try_from(next).unwrap_or(0);
                if !self.is_full {
                    self.guides.channels.push(Channel {
                        id: to.to_owned(),
                        parts: Vec::new(),
                        described: Vec::new(),
                    });
                    self.ids.insert(to.to_owned(), next);
                }
                next
            };
            let times = self.rules.times_of(source, id);
            let route = Route {
                channel,
                times,
                last: None,
            };
            self.routes.insert(id.to_owned(), route);
        }
        self.routes.get_mut(id).expect("it was just added")
    }

    fn title(&mut self, title: &str) -> u32 {
        let title = comparable(title);
        if title.is_empty() {
            return 0;
        }
        let digest = self.random.hash_one(&title);
        let titles = &mut self.guides.titles;
        *self
            .known_titles
            .entry(digest)
            .or_insert_with(|| titles.add(&title))
    }

    /// Applies the rules to one time, and writes it when it is not the same any more.
    fn moved(
        &mut self,
        times: Option<&Times>,
        written: &str,
        read: time::Read,
        after: Option<i64>,
        out: &mut String,
    ) -> Stamp {
        let (stamp, reading) = match times {
            Some(times) => times.apply(read.stamp, after),
            None => (read.stamp, Reading::Clear),
        };
        match reading {
            Reading::Clear => {}
            Reading::Twice => self.source().twice += 1,
            Reading::Never => self.source().never += 1,
        }
        if stamp == read.stamp && read.is_standard {
            out.push_str(written.trim_ascii());
        } else {
            if stamp == read.stamp {
                self.source().rewritten += 1;
            }
            out.push_str(&stamp.to_string());
        }
        stamp
    }
}

/// A time whose zone has more than one meaning still counts when a rule names the
/// zone anyway.
fn read_time(text: &str, times: Option<&Times>) -> Option<time::Read> {
    match time::read(text) {
        Ok(read) => Some(read),
        Err(Unread::Zone(stamp)) if times.is_some_and(|times| times.ignores_offsets) => {
            Some(time::Read {
                stamp,
                is_standard: false,
            })
        }
        Err(_) => None,
    }
}

impl Sink for Collector<'_> {
    fn head(&mut self, attributes: Vec<(String, String)>) {
        let is_prefix = |name: &str| name.starts_with("xmlns:");
        let head = &mut self.guides.head;
        if head.len() > MOST_HEAD {
            return;
        }
        let has_own = head.iter().any(|(name, _)| !is_prefix(name));
        for (name, value) in attributes {
            let is_known = head.iter().any(|(known, _)| *known == name);
            if !is_known && (!has_own || is_prefix(&name)) {
                head.push((name, value));
            }
        }
    }

    fn comment(&mut self, text: &str) {
        if !self.guides.comments.iter().any(|known| known == text) {
            self.guides.comments.push(text.to_owned());
        }
    }

    fn channel(&mut self, id: &str, parts: Vec<Part>) {
        let source = self.source;
        let channel = self.route(id).channel;
        self.channel_bytes += parts.iter().map(|part| part.xml.len()).sum::<usize>();
        self.is_full |= self.channel_bytes > MOST_CHANNEL_BYTES;
        if self.is_full {
            return;
        }
        let known = &mut self.guides.channels[channel as usize];
        known.described.push(source);
        // The first guide counts, and others add names and what it does not have.
        let described = self.described.entry(channel).or_default();
        let kinds: Vec<bool> = parts
            .iter()
            .map(|part| !described.kinds.contains(&part.name))
            .collect();
        for (part, is_new_kind) in parts.into_iter().zip(kinds) {
            let is_first = known.described.len() == 1;
            let is_new = if part.name == "display-name" {
                described.names.insert(part.text.trim().to_owned()) || is_first
            } else {
                is_new_kind
            };
            if is_new {
                described.kinds.insert(part.name.clone());
                known.parts.push(part);
            }
        }
    }

    fn programme(&mut self, programme: &Programme) -> Result<(), Failure> {
        let route = self.route(programme.channel);
        let (channel, times, last) = (route.channel, route.times, route.last);
        let Some(start) = read_time(programme.start, times) else {
            let source = self.source();
            if source.unplaced.count == 0 {
                programme.start.clone_into(&mut source.unplaced_example);
            }
            source.unplaced.add(programme.line);
            return Ok(());
        };
        if self.guides.airings.len() >= MOST_PROGRAMMES {
            let most = crate::report::grouped(MOST_PROGRAMMES as u64);
            return Err(Failure::Failed(format!(
                "the guides have more than {most} programmes"
            )));
        }
        let mut record = std::mem::take(&mut self.record);
        record.clear();
        // The end of the programme before it tells more than its start, when this one
        // starts at that time on the clock.
        let last = last.map(|last| match last.end {
            Some((clock, end)) if clock == start.stamp.clock => end,
            _ => last.start,
        });
        let start = self.moved(times, programme.start, start, last, &mut record);
        record.push('\n');
        let mut stop = None;
        let mut end = None;
        if let Some(written) = programme.stop.filter(|stop| !stop.trim_ascii().is_empty()) {
            if let Some(read) = read_time(written, times) {
                let after = Some(start.instant() + 1);
                let instant = self
                    .moved(times, written, read, after, &mut record)
                    .instant();
                stop = Some(instant);
                end = Some((read.stamp.clock, instant));
            } else {
                self.source().unread_stops += 1;
            }
        }
        self.route(programme.channel).last = Some(Last {
            start: start.instant(),
            end,
        });
        self.source().untitled += u64::from(programme.titles.is_empty());
        for other in [programme.pdc_start, programme.vps_start] {
            record.push('\n');
            let Some(written) = other else { continue };
            match read_time(written, times) {
                Some(read) if times.is_some() => {
                    let (stamp, _) = times.map_or((read.stamp, Reading::Clear), |times| {
                        times.apply(read.stamp, last)
                    });
                    if stamp == read.stamp && read.is_standard {
                        record.push_str(written);
                    } else {
                        record.push_str(&stamp.to_string());
                    }
                }
                _ => record.push_str(written),
            }
        }
        record.push('\n');
        record.push_str(programme.rest);
        record.push('\n');
        record.push_str(programme.body);
        let mut titles = [0; 2];
        if self.text.is_none() {
            for (slot, title) in titles.iter_mut().zip(programme.titles) {
                *slot = self.title(title);
            }
        }
        let digest = self.random.hash_one(&record);
        let (at, length) = match &mut self.text {
            Some(text) => text.add(&record)?,
            None => (self.guides.airings.len() as u64, 0),
        };
        self.record = record;
        self.source().programmes += 1;
        self.guides.airings.push(Airing {
            channel,
            source: self.source,
            is_clump: programme.is_clump,
            start: start.instant(),
            stop,
            offset: start.offset,
            at,
            length,
            digest,
            titles,
        });
        Ok(())
    }

    fn other(&mut self, xml: &str) -> Result<(), Failure> {
        if let Some(text) = &mut self.text {
            let place = text.add(xml)?;
            self.guides.others.push(place);
        }
        Ok(())
    }
}

/// A title in small letters and digits only, so that two guides agree on it.
fn comparable(title: &str) -> String {
    let lower = title.chars().flat_map(char::to_lowercase);
    lower
        .filter(|character| character.is_alphanumeric())
        .take(LONGEST_TITLE)
        .collect()
}

struct Spool {
    file: BufWriter<File>,
    length: u64,
}

impl Spool {
    fn new(directory: &Path) -> Result<Self, Failure> {
        let file = crate::output::unnamed(directory).map_err(|error| spool_failure(&error))?;
        Ok(Self {
            file: BufWriter::with_capacity(BLOCK, file),
            length: 0,
        })
    }

    fn add(&mut self, text: &str) -> Result<(u64, u32), Failure> {
        let at = self.length;
        let length = u32::try_from(text.len())
            .map_err(|_| Failure::Failed("a programme is too large".to_owned()))?;
        self.file
            .write_all(text.as_bytes())
            .map_err(|error| spool_failure(&error))?;
        self.length += u64::from(length);
        Ok((at, length))
    }

    fn finish(self) -> Result<Text, Failure> {
        let file = self
            .file
            .into_inner()
            .map_err(|error| spool_failure(error.error()))?;
        Ok(Text {
            file,
            block: Vec::new(),
            start: 0,
            last: 0,
        })
    }
}

fn spool_failure(error: &io::Error) -> Failure {
    Failure::Failed(format!(
        "the temporary file next to the output cannot be used: {}",
        reason(error)
    ))
}

/// Gives back the text of programmes.
pub struct Text {
    file: File,
    block: Vec<u8>,
    start: u64,
    last: u64,
}

impl Text {
    pub fn get(&mut self, at: u64, length: u32) -> Result<&str, Failure> {
        let length = length as usize;
        let is_inside = |text: &Self| {
            at >= text.start && at + length as u64 <= text.start + text.block.len() as u64
        };
        if !is_inside(self) {
            // Text that follows the last one is read ahead. In any other order that
            // would read far more than is used.
            let size = if at == self.last {
                length.max(BLOCK)
            } else {
                length
            };
            self.read(at, size).map_err(|error| spool_failure(&error))?;
            if !is_inside(self) {
                return Err(spool_failure(&io::ErrorKind::UnexpectedEof.into()));
            }
        }
        self.last = at + length as u64;
        let from = usize::try_from(at - self.start).unwrap_or(usize::MAX);
        let text = self.block.get(from..).and_then(|rest| rest.get(..length));
        std::str::from_utf8(text.unwrap_or_default())
            .map_err(|error| spool_failure(&io::Error::other(error)))
    }

    fn read(&mut self, at: u64, size: usize) -> io::Result<()> {
        self.file.seek(SeekFrom::Start(at))?;
        self.block.clear();
        self.start = at;
        Read::by_ref(&mut self.file)
            .take(size as u64)
            .read_to_end(&mut self.block)?;
        Ok(())
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::rules;

    /// The guides `a.xml`, `b.xml` and so on, with what is inside their `<tv>`.
    pub fn guides(contents: &[&str], rules: &str, keep: bool) -> Guides {
        let names: Vec<SourceName> = ('a'..)
            .zip(contents)
            .map(|(name, _)| SourceName::new(&format!("{name}.xml")))
            .collect();
        let rules = rules::read(rules, &names).unwrap();
        let directory = std::env::temp_dir();
        let keep = if keep {
            Keep::Text(&directory)
        } else {
            Keep::Titles
        };
        let whole: Vec<String> = contents
            .iter()
            .map(|inner| format!("<tv>{inner}</tv>"))
            .collect();
        collect(&names, &rules, keep, |at| Ok(whole[at].as_bytes())).unwrap()
    }

    fn records(guides: &mut Guides) -> Vec<String> {
        let text = guides.text.as_mut().unwrap();
        let read = |airing: &Airing| {
            text.get(airing.at, airing.length)
                .unwrap()
                .trim_ascii()
                .replace('\n', "|")
        };
        guides.airings.iter().map(read).collect()
    }

    #[test]
    fn times_stay_as_they_are_without_a_rule() {
        let mut guides = guides(
            &[
                "<programme start='202612251830' stop='20261225190000 CET' vps-start='x' channel='1'><title>t</title></programme>\
               <programme start='2026-12-25T18:30:00Z' stop='' channel='1'/>",
            ],
            "",
            true,
        );
        assert_eq!(
            records(&mut guides),
            [
                "202612251830|20261225190000 CET||x||    <title>t</title>",
                "20261225183000 +0000"
            ]
        );
        assert_eq!(guides.sources[0].rewritten, 1);
        assert_eq!(guides.airings[1].stop, None);
    }

    #[test]
    fn a_zone_reads_the_clock_in_the_order_of_the_guide() {
        let programme = |start: &str, stop: &str| {
            format!("<programme start='{start}' stop='{stop}' pdc-start='{start}' channel='1'/>")
        };
        let inner = [
            programme("20261025013000", "20261025023000"),
            programme("20261025023000", "20261025021500"),
            programme("20261025021500", "20261025030000"),
            programme("20270328023000", "20270328040000"),
        ]
        .concat();
        let zone = "[[times]]\nsource = 'a.xml'\nzone = 'Europe/Amsterdam'";
        let mut guides = guides(&[&inner], zone, true);
        assert_eq!(
            records(&mut guides),
            [
                "20261025013000 +0200|20261025023000 +0200|20261025013000 +0200",
                "20261025023000 +0200|20261025021500 +0100|20261025023000 +0200",
                "20261025021500 +0100|20261025030000 +0100|20261025021500 +0100",
                "20270328033000 +0200|20270328040000 +0200|20270328033000 +0200",
            ]
        );
        assert_eq!((guides.sources[0].twice, guides.sources[0].never), (2, 1));
    }

    #[test]
    fn counts_what_has_no_place() {
        let inner = "\n<programme start='soon' channel='1'/><programme start='202612251830 IST' channel='1'/>\
            <programme start='202612251830' stop='x' channel='1'/>";
        let found = guides(&[inner], "", false);
        let source = &found.sources[0];
        assert_eq!((source.unplaced.count, source.programmes), (2, 1));
        assert_eq!(source.unplaced.lines, [2, 2]);
        assert_eq!(source.unplaced_example, "soon");
        assert_eq!(source.unread_stops, 1);
        let zone = "[[times]]\nsource = 'a.xml'\nzone = 'Asia/Kolkata'\nignore-offsets = true";
        assert_eq!(guides(&[inner], zone, false).sources[0].programmes, 2);
    }

    #[test]
    fn describes_a_channel_once() {
        let found = guides(
            &[
                "<channel id='1'><display-name>One</display-name><icon src='a'/><lcn>1</lcn></channel><channel id='1'><display-name>Uno</display-name></channel>",
                "<channel id='x'><display-name>One</display-name><display-name>Eins</display-name><icon src='b'/><url>u</url></channel>",
            ],
            "[[rename]]\nsource = 'b.xml'\nchannel = 'x'\nto = '1'",
            false,
        );
        assert_eq!(found.channels.len(), 1);
        let xml: Vec<&str> = found.channels[0]
            .parts
            .iter()
            .map(|part| part.xml.as_str())
            .collect();
        assert_eq!(
            xml,
            [
                "<display-name>One</display-name>",
                "<display-name>Uno</display-name>",
                "<display-name>Eins</display-name>",
                "<icon src=\"a\"/>",
                "<url>u</url>",
                "<lcn>1</lcn>"
            ]
        );
        assert_eq!(found.channels[0].described, [0, 0, 1]);
    }

    #[test]
    fn names_rules_that_fit_nothing() {
        let rules = "[[times]]\nsource = 'a.xml'\nchannels = ['1', '2']\nshift = '1h'\n\
            [[times]]\nsource = 'a.xml'\nzone = 'Europe/Paris'\n\
            [[rename]]\nsource = 'a.xml'\nchannel = '3'\nto = '1'\n\
            [[prefer]]\nsource = 'z.xml'\nchannels = ['1']\n\
            [[prefer]]\nsource = 'a.xml'\nchannels = ['4']";
        let found = guides(
            &["<programme start='20261225183000 +0000' channel='1'/>"],
            rules,
            false,
        );
        assert_eq!(found.unused.len(), 5, "{:?}", found.unused);
        for (reason, unused) in [
            "z.xml is not among",
            "no channel 2",
            "Europe/Paris changed nothing",
            "no channel 3",
            "channel 4",
        ]
        .iter()
        .zip(&found.unused)
        {
            assert!(unused.contains(reason), "{unused}");
        }
    }

    #[test]
    fn text_comes_back_in_any_order() {
        let directory = std::env::temp_dir();
        let mut spool = Spool::new(&directory).unwrap();
        let places: Vec<_> = (0..2000)
            .map(|at| {
                spool
                    .add(&format!("{at}:{}", "x".repeat(at % 700)))
                    .unwrap()
            })
            .collect();
        let mut text = spool.finish().unwrap();
        for step in [1, 7, 1999] {
            for at in (0..2000).map(|at| at * step % 2000) {
                let (place, length) = places[at];
                assert!(
                    text.get(place, length)
                        .unwrap()
                        .starts_with(&format!("{at}:"))
                );
            }
        }
        assert!(text.get(places[1999].0 + 1, places[1999].1).is_err());
    }

    #[test]
    fn titles_are_made_comparable() {
        assert_eq!(comparable("The  N\u{c9}WS, at 8!"), "then\u{e9}wsat8");
        let found = guides(
            &[
                "<programme start='202612251830' channel='1'><title>A b</title><title>C</title></programme>\
               <programme start='202612251930' channel='1'><title>a-B</title></programme>",
            ],
            "",
            false,
        );
        assert_eq!(found.airings[0].titles[0], found.airings[1].titles[0]);
        assert_eq!(
            [0, 1, 2, 3].map(|at| found.titles.get(at)),
            ["", "ab", "c", ""]
        );
        let mut titles = Titles::default();
        let long = "x".repeat(MOST_TITLE_BYTES / 2 + 1);
        assert_eq!(
            [titles.add(&long), titles.add(&long), titles.add("y")],
            [1, 2, 3]
        );
        assert_eq!([1, 2, 3].map(|at| titles.get(at).len()), [long.len(), 0, 1]);
    }
}
