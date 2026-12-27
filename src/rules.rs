//! The rules file: what was decided about times, names and the order of guides.

use std::cell::Cell;
use std::collections::HashSet;

use serde::Deserialize;

use crate::text::{name as shown, quote};
use crate::time::{Reading, Stamp, Zone, read_shift};

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
struct File {
    #[serde(default)]
    add_stops: bool,
    #[serde(default)]
    trim_overlaps: bool,
    #[serde(default)]
    times: Vec<TimesTable>,
    #[serde(default)]
    rename: Vec<RenameTable>,
    #[serde(default)]
    prefer: Vec<PreferTable>,
    #[serde(default)]
    playlist: Vec<PlaylistTable>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
struct TimesTable {
    source: String,
    channels: Option<Vec<String>>,
    zone: Option<String>,
    #[serde(default)]
    ignore_offsets: bool,
    shift: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
struct RenameTable {
    source: String,
    channel: String,
    to: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
struct PreferTable {
    source: String,
    channels: Vec<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
struct PlaylistTable {
    entry: String,
    channel: String,
    shift: Option<String>,
}

/// How the times of some channels of one guide are read.
#[derive(Debug)]
pub struct Times {
    pub source: usize,
    pub channels: Option<Vec<String>>,
    pub zone: Option<Zone>,
    pub ignores_offsets: bool,
    pub shift: i64,
    /// It changed at least one time.
    pub is_used: Cell<bool>,
}

impl Times {
    /// The time that is meant by one that a guide states.
    pub fn apply(&self, stamp: Stamp, after: Option<i64>) -> (Stamp, Reading) {
        let (read, reading) = match &self.zone {
            Some(zone) if stamp.offset.is_none() || self.ignores_offsets => {
                let after = after.map(|after| after - self.shift);
                self.is_used.set(true);
                zone.read(stamp.clock, after)
            }
            _ => (stamp, Reading::Clear),
        };
        if self.shift != 0 {
            self.is_used.set(true);
        }
        (read.shifted(self.shift), reading)
    }
}

#[derive(Debug)]
pub struct Rename {
    pub source: usize,
    pub channel: String,
    pub to: String,
}

#[derive(Debug)]
pub struct Prefer {
    pub source: usize,
    pub channel: String,
}

#[derive(Debug)]
pub struct Link {
    pub entry: String,
    pub channel: String,
    pub shift: i64,
}

#[derive(Debug, Default)]
pub struct Rules {
    pub adds_stops: bool,
    pub trims_overlaps: bool,
    pub times: Vec<Times>,
    pub rename: Vec<Rename>,
    pub prefer: Vec<Prefer>,
    pub playlist: Vec<Link>,
    /// Guides that rules are about and that were not given.
    pub absent: Vec<String>,
}

/// The names under which rules know the guides: as given, and the file name alone.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceName {
    pub given: String,
    pub file: String,
}

impl SourceName {
    pub fn new(given: &str) -> Self {
        let path = std::path::Path::new(given);
        let file = path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned());
        Self {
            given: given.to_owned(),
            file: file.unwrap_or_else(|| given.to_owned()),
        }
    }
}

/// Reads the rules for these guides. What is wrong in them is said with its line.
pub fn read(text: &str, sources: &[SourceName]) -> Result<Rules, String> {
    let file: File = toml::from_str(text).map_err(|error| {
        let line = error.span().map(|span| {
            let end = span.start.min(text.len());
            memchr::memchr_iter(b'\n', &text.as_bytes()[..end]).count() + 1
        });
        let reason = error
            .message()
            .lines()
            .next()
            .unwrap_or_default()
            .to_owned();
        match line {
            Some(line) => format!("line {line}: {reason}"),
            None => reason,
        }
    })?;
    let mut rules = Rules {
        adds_stops: file.add_stops,
        trims_overlaps: file.trim_overlaps,
        ..Rules::default()
    };
    for table in file.times {
        let source = find(&table.source, sources, &mut rules.absent)?;
        let about = format!("[[times]] for {}", shown(&table.source));
        let zone = table.zone.as_deref().map(Zone::named).transpose();
        let zone = zone.map_err(|error| format!("{about}: {error}"))?;
        let shift = table.shift.as_deref().map(read_shift).transpose();
        let shift = shift.map_err(|error| format!("{about}: {error}"))?;
        if zone.is_none() && shift.is_none() {
            return Err(format!("{about} has no zone and no shift"));
        }
        if table.ignore_offsets && zone.is_none() {
            return Err(format!("{about} has ignore-offsets without a zone"));
        }
        if table.channels.as_ref().is_some_and(Vec::is_empty) {
            return Err(format!("{about} has an empty list of channels"));
        }
        let Some(source) = source else { continue };
        rules.times.push(Times {
            source,
            channels: table.channels,
            zone,
            ignores_offsets: table.ignore_offsets,
            shift: shift.unwrap_or_default(),
            is_used: Cell::new(false),
        });
    }
    for table in file.rename {
        if table.to.trim().is_empty() {
            let channel = shown(&table.channel);
            return Err(format!("[[rename]] for {channel}: to is empty"));
        }
        if let Some(source) = find(&table.source, sources, &mut rules.absent)? {
            rules.rename.push(Rename {
                source,
                channel: table.channel,
                to: table.to,
            });
        }
    }
    for table in file.prefer {
        let source = find(&table.source, sources, &mut rules.absent)?;
        for channel in table.channels {
            if let Some(source) = source {
                rules.prefer.push(Prefer { source, channel });
            }
        }
    }
    for table in file.playlist {
        let shift = table.shift.as_deref().map(read_shift).transpose();
        let entry = quote(&table.entry);
        let shift = shift.map_err(|error| format!("[[playlist]] for {entry}: {error}"))?;
        rules.playlist.push(Link {
            entry: table.entry,
            channel: table.channel,
            shift: shift.unwrap_or_default(),
        });
    }
    rules.refuse_doubles()?;
    Ok(rules)
}

impl Rules {
    /// Two rules about the same thing: nobody can tell which one was meant.
    fn refuse_doubles(&self) -> Result<(), String> {
        let mut seen = HashSet::new();
        let mut check = |kind: &str, source: Option<usize>, about: Option<&str>| {
            let is_new = seen.insert((kind.to_owned(), source, about.map(str::to_owned)));
            let about = about.map_or("all channels".to_owned(), quote);
            if is_new {
                Ok(())
            } else {
                Err(format!("there are two [[{kind}]] for {about}"))
            }
        };
        for times in &self.times {
            match &times.channels {
                None => check("times", Some(times.source), None)?,
                Some(channels) => {
                    for channel in channels {
                        check("times", Some(times.source), Some(channel))?;
                    }
                }
            }
        }
        for rename in &self.rename {
            check("rename", Some(rename.source), Some(&rename.channel))?;
        }
        for prefer in &self.prefer {
            check("prefer", None, Some(&prefer.channel))?;
        }
        for link in &self.playlist {
            check("playlist", None, Some(&link.entry))?;
        }
        Ok(())
    }

    /// The rule for a channel by its name in that guide. One that names it goes
    /// before one for all channels.
    pub fn times_of(&self, source: usize, channel: &str) -> Option<&Times> {
        let of_source = || self.times.iter().filter(|times| times.source == source);
        let names = |times: &&Times| {
            let channels = times.channels.as_ref();
            channels.is_some_and(|all| all.iter().any(|known| known == channel))
        };
        of_source()
            .find(names)
            .or_else(|| of_source().find(|times| times.channels.is_none()))
    }

    pub fn renamed<'a>(&'a self, source: usize, channel: &'a str) -> &'a str {
        let found = self
            .rename
            .iter()
            .find(|rename| rename.source == source && rename.channel == channel);
        found.map_or(channel, |rename| &rename.to)
    }
}

fn find(
    name: &str,
    sources: &[SourceName],
    absent: &mut Vec<String>,
) -> Result<Option<usize>, String> {
    let found = find_source(name, sources)?;
    if found.is_none() && !absent.iter().any(|known| known == name) {
        absent.push(name.to_owned());
    }
    Ok(found)
}

/// The guide with this path, or else with this file name when only one has it.
pub fn find_source(name: &str, sources: &[SourceName]) -> Result<Option<usize>, String> {
    if let Some(at) = sources.iter().position(|source| source.given == name) {
        return Ok(Some(at));
    }
    let mut all = sources
        .iter()
        .enumerate()
        .filter(|(_, source)| source.file == name);
    match (all.next(), all.next()) {
        (Some(_), Some(_)) => Err(format!(
            "two guides are called {}. Write the path as it is on the command line",
            shown(name)
        )),
        (found, _) => Ok(found.map(|(at, _)| at)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sources() -> Vec<SourceName> {
        ["in/a.xml", "b.xml.gz", "x/same.xml", "y/same.xml"]
            .map(SourceName::new)
            .to_vec()
    }

    #[test]
    fn reads_every_kind_of_rule() {
        let rules = read(
            r#"
            add-stops = true
            trim-overlaps = true
            [[times]]
            source = "a.xml"
            zone = "europe/amsterdam"
            ignore-offsets = true
            [[times]]
            source = "in/a.xml"
            channels = ["One"]
            shift = "-1h"
            [[rename]]
            source = "b.xml.gz"
            channel = "1"
            to = "One"
            [[prefer]]
            source = "b.xml.gz"
            channels = ["One", "Two"]
            [[playlist]]
            entry = "One +1"
            channel = "One"
            shift = "1h"
            [[rename]]
            source = "gone.xml"
            channel = "1"
            to = "One"
            "#,
            &sources(),
        )
        .unwrap();
        assert!(rules.adds_stops && rules.trims_overlaps);
        assert_eq!(rules.times_of(0, "One").unwrap().shift, -3600);
        let zone = rules.times_of(0, "Two").unwrap().zone.as_ref();
        assert_eq!(zone.unwrap().name, "Europe/Amsterdam");
        assert!(rules.times_of(1, "One").is_none());
        assert_eq!((rules.renamed(1, "1"), rules.renamed(0, "1")), ("One", "1"));
        assert_eq!(rules.prefer[1].channel, "Two");
        assert_eq!(rules.playlist[0].shift, 3600);
        assert_eq!(rules.absent, ["gone.xml"]);
        assert!(read("", &sources()).unwrap().times.is_empty());
    }

    #[test]
    fn refuses_rules_that_say_nothing_clear() {
        for (text, reason) in [
            ("\nshfit = 1", "line 2: unknown field `shfit`"),
            ("[[times]]\nsource = \"a.xml\"", "has no zone and no shift"),
            (
                "[[times]]\nsource = \"a.xml\"\nshfit = \"1h\"",
                "line 3: unknown field",
            ),
            (
                "[[times]]\nsource = \"a.xml\"\nshift = \"1\"",
                "is not a shift",
            ),
            (
                "[[times]]\nsource = \"a.xml\"\nzone = \"CET+1\"",
                "there is no time zone",
            ),
            (
                "[[times]]\nsource = \"a.xml\"\nshift = \"1h\"\nchannels = []",
                "empty list",
            ),
            (
                "[[times]]\nsource = \"a.xml\"\nshift = \"1h\"\nignore-offsets = true",
                "without a zone",
            ),
            (
                "[[times]]\nsource = \"same.xml\"\nshift = \"1h\"",
                "two guides are called same.xml",
            ),
            (
                "[[times]]\nsource = \"a.xml\"\nshift = \"1h\"\n[[times]]\nsource = \"in/a.xml\"\nshift = \"2h\"",
                "two [[times]] for all channels",
            ),
            (
                "[[times]]\nsource = \"a.xml\"\nshift = \"1h\"\nchannels = [\"a\", \"a\"]",
                "two [[times]] for \"a\"",
            ),
            (
                "[[rename]]\nsource = \"a.xml\"\nchannel = \"1\"\nto = \" \"",
                "to is empty",
            ),
            (
                "[[playlist]]\nentry = \"a\"\nchannel = \"1\"\nshift = \"x\"",
                "[[playlist]] for \"a\"",
            ),
            (
                "[[playlist]]\nentry = \"a\"\nchannel = \"1\"\n[[playlist]]\nentry = \"a\"\nchannel = \"2\"",
                "two [[playlist]]",
            ),
        ] {
            let error = read(text, &sources()).unwrap_err();
            assert!(error.contains(reason), "{text}: {error}");
        }
    }

    #[test]
    fn a_zone_is_for_times_without_one_unless_told_otherwise() {
        let rules = |more: &str| {
            let text =
                format!("[[times]]\nsource = \"a.xml\"\nzone = \"Europe/Amsterdam\"\n{more}");
            read(&text, &sources()).unwrap()
        };
        let bare = Stamp {
            clock: 0,
            offset: None,
        };
        let utc = Stamp {
            clock: 0,
            offset: Some(0),
        };
        let plain = rules("");
        let times = &plain.times[0];
        assert_eq!(times.apply(utc, None).0, utc);
        assert!(!times.is_used.get());
        assert_eq!(times.apply(bare, None).0.offset, Some(3600));
        assert!(times.is_used.get());
        let ignores = rules("ignore-offsets = true\nshift = \"30m\"");
        let read = ignores.times[0].apply(utc, None).0;
        assert_eq!(
            read,
            Stamp {
                clock: 1800,
                offset: Some(3600)
            }
        );
    }
}
