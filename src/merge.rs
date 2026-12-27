//! Chooses what goes into the merged guide, and writes it.

use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;
use std::io;

use serde::Serialize;

use crate::collect::{Airing, Channel, Guides};
use crate::failure::Failure;
use crate::guide::write_attributes;
use crate::names::{Index, Known};
use crate::playlist::{Entry, Playlist};
use crate::rules::{Link, Rules};
use crate::text::{name as shown, quote};
use crate::time::{self, HOUR, Stamp};
use crate::xml::escape;

/// How long a programme without an end can last at most. The next one ends it, but
/// not when that starts much later, because then the guide has a hole.
pub const LONGEST_OPEN: i64 = 6 * HOUR;

/// A channel of the merged guide.
#[derive(Debug, PartialEq, Eq)]
pub struct Target {
    pub id: String,
    /// Its place among the channels of the guides.
    pub channel: usize,
    /// Seconds that are added to every time, for a channel such as One +1.
    pub shift: i64,
    /// Names that it gets besides its own.
    pub names: Vec<String>,
}

#[derive(Debug, Default)]
pub struct Targets {
    pub all: Vec<Target>,
    /// Entries of the playlist that no channel of a guide belongs to.
    pub without: Vec<String>,
    pub linked: usize,
    /// What the rules ask for that cannot be, in words.
    pub unused: Vec<String>,
}

/// All channels, or those of the playlist under the names that it uses.
pub fn targets(
    guides: &Guides,
    rules: &Rules,
    playlist: Option<&Playlist>,
) -> Result<Targets, Failure> {
    let Some(playlist) = playlist else {
        return Ok(Targets {
            all: every_channel(guides),
            ..Targets::default()
        });
    };
    let known = known(&guides.channels);
    let index = Index::new(&known);
    let ids: HashMap<&str, usize> = known
        .iter()
        .enumerate()
        .map(|(at, channel)| (channel.id, at))
        .collect();
    let mut found = Targets::default();
    let mut places: HashMap<String, usize> = HashMap::new();
    let mut used = HashSet::new();
    let mut links: HashMap<&str, usize> = HashMap::new();
    for (at, link) in rules.playlist.iter().enumerate() {
        links.insert(&link.entry, at);
    }
    for entry in &playlist.entries {
        let link = [&entry.id, &entry.name]
            .into_iter()
            .find_map(|name| links.get(name.as_str()));
        let wanted = match link {
            Some(at) => {
                used.insert(*at);
                let link = &rules.playlist[*at];
                if link.shift != 0 && entry.shift != 0 {
                    found.unused.push(format!(
                        "[[playlist]] for {}: the playlist has a tvg-shift for it too, so a player \
                         that reads that moves it twice",
                        quote(&link.entry)
                    ));
                }
                if let Some(channel) = ids.get(link.channel.as_str()) {
                    vec![linked(entry, link, *channel)]
                } else {
                    let (entry, channel) = (quote(&link.entry), shown(&link.channel));
                    let unused =
                        format!("[[playlist]] for {entry}: no guide has a channel {channel}");
                    if !found.unused.contains(&unused) {
                        found.unused.push(unused);
                    }
                    Vec::new()
                }
            }
            None => index
                .exact(entry)
                .into_iter()
                .map(|channel| Target {
                    id: known[channel].id.to_owned(),
                    channel,
                    shift: 0,
                    names: Vec::new(),
                })
                .collect(),
        };
        if wanted.is_empty() {
            found.without.push(entry.label().to_owned());
            continue;
        }
        found.linked += 1;
        for target in wanted {
            let Some(at) = places.get(&target.id) else {
                places.insert(target.id.clone(), found.all.len());
                found.all.push(target);
                continue;
            };
            let other = &mut found.all[*at];
            if (other.channel, other.shift) != (target.channel, target.shift) {
                return Err(Failure::Usage(format!(
                    "two entries of the playlist use {}, and the rules give them different \
                     guides. Give each a tvg-id of its own",
                    shown(&target.id)
                )));
            }
            for name in target.names {
                if !other.names.contains(&name) {
                    other.names.push(name);
                }
            }
        }
    }
    for (at, link) in rules.playlist.iter().enumerate() {
        if !used.contains(&at) {
            let entry = quote(&link.entry);
            found
                .unused
                .push(format!("[[playlist]]: the playlist has no {entry}"));
        }
    }
    Ok(found)
}

fn every_channel(guides: &Guides) -> Vec<Target> {
    let all = guides
        .channels
        .iter()
        .enumerate()
        .map(|(at, channel)| Target {
            id: channel.id.clone(),
            channel: at,
            shift: 0,
            names: Vec::new(),
        });
    let mut all: Vec<Target> = all.collect();
    // The programmes come in the order of the channels that are described, so that the
    // merged guide keeps its order when it is merged again.
    all.sort_by_key(|target| guides.channels[target.channel].described.is_empty());
    all
}

/// A player finds a guide by `tvg-id` or by name, so the channel gets what the
/// entry has.
fn linked(entry: &Entry, link: &Link, channel: usize) -> Target {
    let id = match entry.id.as_str() {
        "" if link.shift == 0 => link.channel.clone(),
        "" => entry.name.clone(),
        id => id.to_owned(),
    };
    let name = if entry.name.is_empty() {
        &entry.other_name
    } else {
        &entry.name
    };
    Target {
        id,
        channel,
        shift: link.shift,
        names: Some(name)
            .filter(|name| !name.is_empty())
            .cloned()
            .into_iter()
            .collect(),
    }
}

pub fn known(channels: &[Channel]) -> Vec<Known<'_>> {
    channels
        .iter()
        .map(|channel| Known {
            id: &channel.id,
            names: channel.names().collect(),
        })
        .collect()
}

/// What became of the programmes of one guide.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize)]
pub struct Taken {
    pub guide: String,
    /// Programmes that are in the merged guide.
    pub used: u64,
    /// Those that a guide before it has something for at the same time.
    pub covered: u64,
    /// Those that were in this guide more than once.
    pub repeated: u64,
    /// Those of channels that the playlist does not have.
    pub unlisted: u64,
}

#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize)]
pub struct Summary {
    pub channels: usize,
    pub programmes: u64,
    pub guides: Vec<Taken>,
    pub stops_added: u64,
    pub overlaps_trimmed: u64,
}

/// The programmes of every channel, those of the first guide with holes filled from
/// the next one. The result is in the order of channels and time.
#[derive(Debug)]
pub struct Selection {
    /// Places in the list of programmes, for each channel.
    pub of_channel: Vec<Vec<usize>>,
    used: Vec<Taken>,
}

pub fn select(guides: &Guides, rules: &Rules, targets: &[Target]) -> Selection {
    let mut of_channel: Vec<Vec<usize>> = vec![Vec::new(); guides.channels.len()];
    for (at, airing) in guides.airings.iter().enumerate() {
        of_channel[airing.channel as usize].push(at);
    }
    let wanted: HashSet<usize> = targets.iter().map(|target| target.channel).collect();
    let mut used: Vec<Taken> = guides
        .sources
        .iter()
        .map(|source| Taken {
            guide: crate::text::show(&source.name.given),
            ..Taken::default()
        })
        .collect();
    let first: HashMap<&str, usize> = rules
        .prefer
        .iter()
        .map(|prefer| (prefer.channel.as_str(), prefer.source))
        .collect();
    for (place, (list, channel)) in of_channel.iter_mut().zip(&guides.channels).enumerate() {
        if !wanted.contains(&place) {
            for at in list.drain(..) {
                used[usize::from(guides.airings[at].source)].unlisted += 1;
            }
            continue;
        }
        let first = first.get(channel.id.as_str());
        let order = |airing: &Airing| {
            let source = usize::from(airing.source);
            (first != Some(&source), source, airing.start)
        };
        list.sort_by_key(|at| order(&guides.airings[*at]));
        let mut kept: Vec<usize> = Vec::with_capacity(list.len());
        let mut covered = Covered::default();
        for of_source in
            list.chunk_by(|a, b| guides.airings[*a].source == guides.airings[*b].source)
        {
            let source = &mut used[usize::from(guides.airings[of_source[0]].source)];
            let own = without_repeats(&guides.airings, of_source);
            source.repeated += (of_source.len() - own.len()) as u64;
            let spans = spans(&guides.airings, &own);
            let mut added = Vec::new();
            for (at, span) in own.into_iter().zip(spans) {
                if covered.touches(span) {
                    source.covered += 1;
                } else {
                    kept.push(at);
                    added.push(span);
                }
            }
            covered.add(added);
        }
        kept.sort_by_key(|at| (guides.airings[*at].start, *at));
        *list = kept;
    }
    Selection { of_channel, used }
}

/// Leaves out programmes that are the same as another one of the same guide in
/// every character. The list is in the order of time.
pub fn without_repeats(airings: &[Airing], list: &[usize]) -> Vec<usize> {
    let mut own = Vec::with_capacity(list.len());
    let mut seen = HashSet::new();
    let mut start = None;
    for at in list {
        let airing = &airings[*at];
        if start != Some(airing.start) {
            seen.clear();
            start = Some(airing.start);
        }
        if seen.insert(airing.digest) {
            own.push(*at);
        }
    }
    own
}

/// For each programme, when the first one starts that starts later.
fn next_starts(airings: &[Airing], list: &[usize]) -> Vec<Option<i64>> {
    let mut starts = Vec::with_capacity(list.len());
    let mut next: Option<i64> = None;
    let mut following: Option<i64> = None;
    for at in list.iter().rev() {
        let start = airings[*at].start;
        if following != Some(start) {
            next = following;
            following = Some(start);
        }
        starts.push(next);
    }
    starts.reverse();
    starts
}

/// From when to when each programme lasts. One without an end lasts until the next.
fn spans(airings: &[Airing], list: &[usize]) -> Vec<(i64, i64)> {
    let span = |(at, next): (&usize, Option<i64>)| {
        let airing = &airings[*at];
        let open = next.filter(|next| next - airing.start <= LONGEST_OPEN);
        let end = airing.stop.or(open).unwrap_or(airing.start);
        (airing.start, end.max(airing.start))
    };
    let nexts = next_starts(airings, list);
    list.iter().zip(nexts).map(span).collect()
}

/// The times for which there is a programme already, in order and apart.
#[derive(Default)]
struct Covered(Vec<(i64, i64)>);

impl Covered {
    fn touches(&self, (start, end): (i64, i64)) -> bool {
        // The first that ends after this one starts. One without a length covers
        // the moment that it starts.
        let at = self
            .0
            .partition_point(|(from, to)| *to <= start && *from < start);
        self.0
            .get(at)
            .is_some_and(|(from, _)| *from < end || *from <= start)
    }

    fn add(&mut self, spans: Vec<(i64, i64)>) {
        self.0.extend(spans);
        self.0.sort_unstable();
        let mut merged: Vec<(i64, i64)> = Vec::with_capacity(self.0.len());
        for (start, end) in self.0.drain(..) {
            match merged.last_mut() {
                Some(last) if start < last.1 => last.1 = last.1.max(end),
                _ => merged.push((start, end)),
            }
        }
        self.0 = merged;
    }
}

/// Writes the merged guide. The same guides and rules give the same bytes.
pub fn write(
    guides: &mut Guides,
    selection: &Selection,
    targets: &[Target],
    rules: &Rules,
    out: &mut dyn io::Write,
    name: &str,
) -> Result<Summary, Failure> {
    let failed = |error: io::Error| Failure::writing(name, &error);
    let mut summary = Summary {
        guides: selection.used.clone(),
        channels: targets.len(),
        ..Summary::default()
    };
    let mut xml = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
    for comment in &guides.comments {
        _ = writeln!(xml, "<!--{comment}-->");
    }
    xml.push_str("<!DOCTYPE tv SYSTEM \"xmltv.dtd\">\n<tv");
    write_attributes(&guides.head, &mut xml);
    xml.push_str(">\n");
    for target in targets {
        write_channel(&guides.channels[target.channel], target, &mut xml);
        out.write_all(xml.as_bytes()).map_err(failed)?;
        xml.clear();
    }
    let Some(text) = &mut guides.text else {
        return Err(Failure::Failed(
            "the text of the programmes was not kept".to_owned(),
        ));
    };
    for target in targets {
        let list = &selection.of_channel[target.channel];
        let id = escape(&target.id);
        let next_starts = next_starts(&guides.airings, list);
        for (at, next) in list.iter().zip(next_starts) {
            let airing = &guides.airings[*at];
            let mut stop = None;
            // An end that is no later than the start is none.
            match (airing.stop.filter(|stop| *stop > airing.start), next) {
                (None, Some(next)) if rules.adds_stops && next - airing.start <= LONGEST_OPEN => {
                    summary.stops_added += 1;
                    stop = Some(next);
                }
                (Some(own), Some(next)) if rules.trims_overlaps && own > next => {
                    summary.overlaps_trimmed += 1;
                    stop = Some(next);
                }
                _ => {}
            }
            let record = text.get(airing.at, airing.length)?;
            write_programme(record, &id, target.shift, stop, &mut xml);
            summary.programmes += 1;
            summary.guides[usize::from(airing.source)].used += 1;
        }
        out.write_all(xml.as_bytes()).map_err(failed)?;
        xml.clear();
    }
    for (at, length) in &guides.others {
        xml.push_str("  ");
        xml.push_str(text.get(*at, *length)?);
        xml.push('\n');
    }
    xml.push_str("</tv>\n");
    out.write_all(xml.as_bytes()).map_err(failed)?;
    Ok(summary)
}

fn write_channel(channel: &Channel, target: &Target, xml: &mut String) {
    let is_new = |name: &&String| !channel.names().any(|known| known == name.as_str());
    let names: Vec<&String> = target.names.iter().filter(is_new).collect();
    // A channel that no guide describes has only an identifier. That stays so.
    if channel.described.is_empty() && names.is_empty() {
        return;
    }
    _ = writeln!(xml, "  <channel id=\"{}\">", escape(&target.id));
    let own = channel
        .parts
        .iter()
        .take_while(|part| part.name == "display-name")
        .count();
    for part in &channel.parts[..own] {
        _ = writeln!(xml, "    {}", part.xml);
    }
    for name in names {
        _ = writeln!(xml, "    <display-name>{}</display-name>", escape(name));
    }
    for part in &channel.parts[own..] {
        _ = writeln!(xml, "    {}", part.xml);
    }
    xml.push_str("  </channel>\n");
}

fn write_programme(record: &str, id: &str, shift: i64, stop: Option<i64>, xml: &mut String) {
    let mut lines = record.splitn(6, '\n');
    let mut field = || lines.next().unwrap_or_default();
    let (start, own_stop, pdc, vps, rest, body) =
        (field(), field(), field(), field(), field(), field());
    let moved = |written: &str| match time::read(written) {
        Ok(read) if shift != 0 => read.stamp.shifted(shift).to_string(),
        _ => written.to_owned(),
    };
    let stop = stop.map_or_else(
        || own_stop.to_owned(),
        |instant| {
            let offset = time::read(start).ok().and_then(|read| read.stamp.offset);
            let clock = instant + i64::from(offset.unwrap_or(0));
            Stamp { clock, offset }.to_string()
        },
    );
    xml.push_str("  <programme");
    for (name, value) in [
        ("start", start),
        ("stop", &stop),
        ("pdc-start", pdc),
        ("vps-start", vps),
    ] {
        if !value.is_empty() {
            _ = write!(xml, " {name}=\"{}\"", moved(value));
        }
    }
    _ = write!(xml, " channel=\"{id}\"{rest}>\n{body}  </programme>\n");
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::collect::tests::guides;
    use crate::playlist;
    use crate::rules::{self, SourceName};

    fn merge(
        contents: &[&str],
        rules_text: &str,
        list: Option<&str>,
    ) -> (String, Summary, Targets) {
        let names: Vec<SourceName> = ('a'..)
            .zip(contents)
            .map(|(name, _)| SourceName::new(&format!("{name}.xml")))
            .collect();
        let rules = rules::read(rules_text, &names).unwrap();
        let mut guides = guides(contents, rules_text, true);
        let list = list.map(|list| playlist::read("l.m3u", list.as_bytes()).unwrap());
        let targets = targets(&guides, &rules, list.as_ref()).unwrap();
        let selection = select(&guides, &rules, &targets.all);
        let mut out = Vec::new();
        let summary = write(
            &mut guides,
            &selection,
            &targets.all,
            &rules,
            &mut out,
            "out",
        )
        .unwrap();
        (String::from_utf8(out).unwrap(), summary, targets)
    }

    /// A programme by the clock of one day.
    fn programme(channel: &str, start: &str, stop: &str, title: &str) -> String {
        let stop = if stop.is_empty() {
            String::new()
        } else {
            format!(" stop=\"20261225{stop}00 +0000\"")
        };
        format!(
            "<programme start=\"20261225{start}00 +0000\"{stop} channel=\"{channel}\"><title>{title}</title></programme>"
        )
    }

    /// Start, stop, channel and title of what was written.
    fn lines(xml: &str) -> Vec<String> {
        let mut lines = Vec::new();
        for part in xml.split("<programme").skip(1) {
            let value = |key: &str| {
                let value = part.split(&format!("{key}=\"")).nth(1);
                value.map_or("-", |value| value.split('"').next().unwrap())
            };
            let time = |key| value(key).get(8..12).unwrap_or("-").to_owned();
            let title = part.split(['<', '>']).nth(3).unwrap();
            lines.push(format!(
                "{} {}-{} {title}",
                value("channel"),
                time("start"),
                time("stop")
            ));
        }
        lines
    }

    #[test]
    fn fills_holes_from_the_next_guide() {
        let a = [
            programme("1", "1000", "1100", "a1"),
            programme("1", "1300", "1400", "a2"),
        ];
        let b = [
            programme("1", "0900", "1000", "b1"),
            programme("1", "1030", "1130", "b2"),
            programme("1", "1130", "1300", "b3"),
            programme("1", "1330", "1335", "b4"),
            programme("1", "1400", "", "b5"),
            programme("2", "1000", "1100", "b6"),
        ];
        let (xml, summary, _) = merge(&[&a.concat(), &b.concat()], "", None);
        assert_eq!(
            lines(&xml),
            [
                "1 0900-1000 b1",
                "1 1000-1100 a1",
                "1 1130-1300 b3",
                "1 1300-1400 a2",
                "1 1400-- b5",
                "2 1000-1100 b6"
            ]
        );
        assert_eq!(
            (
                summary.programmes,
                summary.guides[1].covered,
                summary.guides[1].used
            ),
            (6, 2, 4)
        );
        let prefer = "[[prefer]]\nsource = 'b.xml'\nchannels = ['1']";
        let (xml, ..) = merge(&[&a.concat(), &b.concat()], prefer, None);
        assert_eq!(lines(&xml)[1..3], ["1 1030-1130 b2", "1 1130-1300 b3"]);
    }

    #[test]
    fn one_without_an_end_lasts_until_the_next() {
        let a = [
            programme("1", "1000", "", "a1"),
            programme("1", "1200", "", "a2"),
            programme("1", "2200", "", "a3"),
        ];
        let b = [
            programme("1", "1100", "1130", "b1"),
            programme("1", "1200", "1300", "b2"),
            programme("1", "1300", "1400", "b3"),
            programme("1", "2200", "2300", "b4"),
        ];
        let (xml, ..) = merge(&[&a.concat(), &b.concat()], "", None);
        assert_eq!(
            lines(&xml),
            [
                "1 1000-- a1",
                "1 1200-- a2",
                "1 1300-1400 b3",
                "1 2200-- a3"
            ]
        );
        let (xml, summary, _) = merge(&[&a.concat(), &b.concat()], "add-stops = true", None);
        assert_eq!(
            lines(&xml),
            [
                "1 1000-1200 a1",
                "1 1200-1300 a2",
                "1 1300-1400 b3",
                "1 2200-- a3"
            ]
        );
        assert_eq!(summary.stops_added, 2);
    }

    #[test]
    fn keeps_what_one_guide_has_except_exact_repeats() {
        let a = [
            programme("1", "1000", "1200", "a1"),
            programme("1", "1100", "1130", "a2"),
            programme("1", "1000", "1200", "a1"),
            programme("1", "1000", "1200", "other"),
        ];
        let (xml, summary, _) = merge(&[&a.concat()], "", None);
        assert_eq!(
            lines(&xml),
            ["1 1000-1200 a1", "1 1000-1200 other", "1 1100-1130 a2"]
        );
        assert_eq!(
            (summary.guides[0].repeated, summary.overlaps_trimmed),
            (1, 0)
        );
        let (xml, summary, _) = merge(&[&a.concat()], "trim-overlaps = true", None);
        assert_eq!(
            lines(&xml),
            ["1 1000-1100 a1", "1 1000-1100 other", "1 1100-1130 a2"]
        );
        assert_eq!(summary.overlaps_trimmed, 2);
    }

    #[test]
    fn keeps_only_the_channels_of_the_playlist_under_its_names() {
        let channel = |id: &str, name: &str| {
            format!(
                "<channel id=\"{id}\"><display-name>{name}</display-name><icon src=\"i\"/></channel>"
            )
        };
        let guide = [
            channel("One.nl", "One"),
            channel("Two.nl", "Two"),
            channel("Three.nl", "Three"),
            programme("One.nl", "1000", "1100", "1"),
            programme("Two.nl", "1000", "1100", "2"),
            programme("Three.nl", "1000", "1100", "3"),
        ]
        .concat();
        let list = "#EXTM3U\n#EXTINF:-1,Two\n#EXTINF:-1 tvg-id=\"uno\",One HD\n#EXTINF:-1,One +1\n#EXTINF:-1,One FHD\n#EXTINF:-1,Four";
        let rules = "[[playlist]]\nentry = 'uno'\nchannel = 'One.nl'\n\
            [[playlist]]\nentry = 'One +1'\nchannel = 'One.nl'\nshift = '1h'\n\
            [[playlist]]\nentry = 'One FHD'\nchannel = 'One.nl'\n\
            [[playlist]]\nentry = 'Six'\nchannel = 'One.nl'\n\
            [[playlist]]\nentry = 'Four'\nchannel = 'Nine.nl'";
        let (xml, summary, targets) = merge(&[&guide], rules, Some(list));
        assert_eq!(
            lines(&xml),
            [
                "Two.nl 1000-1100 2",
                "uno 1000-1100 1",
                "One +1 1100-1200 1",
                "One.nl 1000-1100 1"
            ]
        );
        assert!(xml.contains(
            "  <channel id=\"uno\">\n    <display-name>One</display-name>\n    <display-name>One HD</display-name>\n    <icon src=\"i\"/>\n  </channel>\n"
        ));
        assert_eq!(targets.without, ["Four"]);
        assert_eq!(targets.unused.len(), 2, "{:?}", targets.unused);
        assert_eq!((summary.channels, summary.guides[0].unlisted), (4, 1));
        let (xml, _, targets) = merge(&[&guide], "", Some(list));
        assert_eq!(lines(&xml), ["Two.nl 1000-1100 2"]);
        assert_eq!(targets.without.len(), 4);
    }

    #[test]
    fn warns_when_a_channel_would_be_moved_twice() {
        let guide = programme("a", "1000", "1100", "x");
        let rules = "[[playlist]]\nentry = 'One'\nchannel = 'a'\nshift = '1h'";
        for (shift, warnings) in [("", 0), (" tvg-shift=\"1\"", 1)] {
            let list = format!("#EXTINF:0{shift},One");
            let (.., targets) = merge(&[&guide], rules, Some(&list));
            assert_eq!(targets.unused.len(), warnings, "{:?}", targets.unused);
        }
    }

    #[test]
    fn refuses_two_guides_for_one_identifier() {
        let guide = "<channel id='a'/><channel id='b'/>";
        let rules_text = "[[playlist]]\nentry = 'One'\nchannel = 'a'\n[[playlist]]\nentry = 'Two'\nchannel = 'b'";
        let rules = rules::read(rules_text, &[SourceName::new("a.xml")]).unwrap();
        let guides = guides(&[guide], "", false);
        let list = "#EXTINF:-1 tvg-id=\"x\",One\n#EXTINF:-1 tvg-id=\"x\",Two";
        let list = playlist::read("l", list.as_bytes()).unwrap();
        let error = targets(&guides, &rules, Some(&list)).unwrap_err();
        assert!(
            error
                .to_string()
                .starts_with("two entries of the playlist use x")
        );
    }

    #[test]
    fn writes_the_same_again() {
        let guide = "<channel id='a&amp;\"b'><display-name lang='nl'>\u{c9}\u{e9}n &amp; twee</display-name><lcn>1</lcn></channel>\
            <programme start='202612251000' vps-start='202612251001' channel='a&amp;\"b' clumpidx='0/2' x='&lt;'><title>a</title><credits><actor role='x'>b</actor></credits><star-rating><value>4/5</value></star-rating><x>1</x></programme>\
            <more n='1'>z</more>";
        let (first, ..) = merge(&[guide], "", None);
        assert!(
            first.contains("channel=\"a&amp;&quot;b\" clumpidx=\"0/2\" x=\"&lt;\">"),
            "{first}"
        );
        let inner = first
            .split_once("<tv>")
            .unwrap()
            .1
            .rsplit_once("</tv>")
            .unwrap()
            .0;
        let (second, ..) = merge(&[inner], "", None);
        assert_eq!(first, second);
    }

    #[test]
    fn what_is_covered_is_told_apart_from_what_touches() {
        let mut covered = Covered::default();
        covered.add(vec![(10, 20), (15, 30), (40, 40), (50, 60)]);
        for (span, is_covered) in [
            ((0, 10), false),
            ((0, 11), true),
            ((29, 31), true),
            ((30, 40), false),
            ((30, 41), true),
            ((40, 45), true),
            ((40, 40), true),
            ((41, 45), false),
            ((55, 55), true),
            ((60, 60), false),
            ((10, 10), true),
        ] {
            assert_eq!(covered.touches(span), is_covered, "{span:?}");
        }
    }

    /// Reads what was written with an ordinary parser, which stops at any fault.
    fn assert_strict(xml: &str) {
        use quick_xml::events::Event;
        let mut reader = quick_xml::Reader::from_str(xml);
        let mut depth = 0;
        loop {
            match reader
                .read_event()
                .unwrap_or_else(|error| panic!("{error}\n{xml}"))
            {
                Event::Start(tag) => {
                    depth += 1;
                    assert!(tag.attributes().all(|attribute| attribute.is_ok()), "{xml}");
                }
                Event::Empty(tag) => assert!(tag.attributes().all(|attribute| attribute.is_ok())),
                Event::End(_) => depth -= 1,
                Event::Eof => break,
                _ => {}
            }
        }
        assert_eq!(depth, 0, "{xml}");
    }

    proptest::proptest! {
        #![proptest_config(proptest::prelude::ProptestConfig::with_cases(1000))]
        #[test]
        fn whatever_comes_in_a_strict_parser_reads_what_goes_out(
            pieces in proptest::collection::vec(proptest::sample::select(vec![
                "<programme start='202612251000' channel='a'>", "</programme>", "<channel id=\"a\">",
                "</channel>", "<title>", "</title>", "<title lang=nl>", "<desc", ">", "<", "/>",
                "<br>", "</b>", "<b x='1\" y=\"2'>", "text", " & ", "&amp;", "&nbsp;", "&#0;",
                "&#x41;", "&x;", "]]>", "<![CDATA[", "<!--", "-->", "--", "<?x", "?>", "\u{1}",
                "\u{e9}", "\u{ffff}", "'", "\"", "\n", "<new/>", "<x:y z='&'/>", "<credits>",
                "<actor role='x'>", "</actor>", "</credits>", "<icon src='a'/>", "stop='x'", "</tv>",
                "<tv a='1'>", "<tv xmlns:x='u'>", "<display-name>", "</display-name>", "<more>",
            ]), 0..40)
        ) {
            let inner = pieces.concat();
            let (once, ..) = merge(&[&inner], "", None);
            assert_strict(&once);
            let again = once.split_once(">\n<tv").unwrap().1;
            let inside = again.split_once(">\n").unwrap().1.strip_suffix("</tv>\n").unwrap();
            let (twice, ..) = merge(&[inside], "", None);
            proptest::prop_assert!(twice.ends_with(&format!(">\n{inside}</tv>\n")), "{}\n{}", once, twice);
        }
    }
}
