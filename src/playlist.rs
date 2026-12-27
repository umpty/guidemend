//! Reads the channels of an M3U playlist. The addresses in it are never kept:
//! they often hold a password.

use std::collections::HashSet;
use std::io::Read;

use crate::failure::{Failure, reason};
use crate::input;
use crate::text::{Decoder, holds_secret, name as shown};
use crate::time::HOUR;

const LONGEST_LINE: usize = 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Entry {
    /// What the list shows, empty when that is an address or missing.
    pub name: String,
    /// Its `tvg-id`, or empty.
    pub id: String,
    /// Its `tvg-name`, or empty.
    pub other_name: String,
    /// Seconds that the player adds to the guide of this entry by itself.
    pub shift: i64,
}

impl Entry {
    /// What it is called in the rules and in messages.
    pub fn label(&self) -> &str {
        if self.name.is_empty() {
            &self.id
        } else {
            &self.name
        }
    }

    pub fn is_called(&self, name: &str) -> bool {
        !name.is_empty() && (self.name == name || self.id == name)
    }
}

#[derive(Debug, Default)]
pub struct Playlist {
    /// Every entry once, in the order of the list.
    pub entries: Vec<Entry>,
    /// Entries that have neither a name nor a `tvg-id`.
    pub nameless: usize,
}

pub fn read(file: &str, source: impl Read) -> Result<Playlist, Failure> {
    let mut decoder = Decoder::new(source);
    let mut text = String::new();
    let mut reader = Reader::default();
    loop {
        let has_more = decoder.read_into(&mut text).map_err(|error| {
            let limit = if input::is_too_large(&error) {
                ". --max-size allows more"
            } else {
                ""
            };
            let reason = reason(&error);
            Failure::Failed(format!("{} cannot be read: {reason}{limit}", shown(file)))
        })?;
        let end = if has_more {
            text.rfind(['\n', '\r']).map_or(0, |end| end + 1)
        } else {
            text.len()
        };
        text[..end]
            .split(['\n', '\r'])
            .for_each(|line| reader.take(line));
        text.drain(..end);
        if !has_more {
            break;
        }
        if text.len() > LONGEST_LINE {
            let file = shown(file);
            return Err(Failure::Failed(format!(
                "{file} is not a playlist: it has a line of more than 1 MiB"
            )));
        }
    }
    let list = reader.list;
    if list.entries.is_empty() {
        let file = shown(file);
        return Err(Failure::Failed(format!(
            "{file} has no channels: no line in it starts with #EXTINF and has a name"
        )));
    }
    Ok(list)
}

#[derive(Default)]
struct Reader {
    list: Playlist,
    seen: HashSet<Entry>,
    shift: i64,
}

impl Reader {
    fn take(&mut self, line: &str) {
        let line = line.trim();
        if let Some(header) = line.strip_prefix("#EXTM3U") {
            self.shift = attribute(header, "tvg-shift").map_or(0, |shift| hours(&shift));
        }
        let Some(rest) = line.strip_prefix("#EXTINF:") else {
            return;
        };
        let (attributes, name) = split(rest);
        let value = |key| attribute(attributes, key).unwrap_or_default();
        let clean = |text: &str| {
            let text = text.trim();
            if holds_secret(text) {
                String::new()
            } else {
                text.to_owned()
            }
        };
        let shift = attribute(attributes, "tvg-shift").map(|shift| hours(&shift));
        let entry = Entry {
            name: clean(name),
            id: clean(&value("tvg-id")),
            other_name: clean(&value("tvg-name")),
            shift: shift.unwrap_or(self.shift),
        };
        if entry.label().is_empty() {
            self.list.nameless += 1;
        } else if self.seen.insert(entry.clone()) {
            self.list.entries.push(entry);
        }
    }
}

/// Splits at the first comma that is not in a value, or at the last one when a
/// quote is missing.
fn split(rest: &str) -> (&str, &str) {
    let mut quote = None;
    let mut before = ' ';
    for (at, character) in rest.char_indices() {
        match quote {
            Some(open) => quote = quote.filter(|_| character != open),
            None if character == ',' => return (&rest[..at], &rest[at + 1..]),
            None if before == '=' && "\"'".contains(character) => quote = Some(character),
            None => {}
        }
        before = character;
    }
    rest.rsplit_once(',').unwrap_or((rest, ""))
}

fn attribute(text: &str, key: &str) -> Option<String> {
    let mut from = 0;
    loop {
        let at = from + text[from..].find(key)?;
        from = at + key.len();
        let starts = text[..at].ends_with([' ', '\t', '"', '\'']);
        let Some(value) = text[from..].strip_prefix('=').filter(|_| starts) else {
            continue;
        };
        let quoted = value.chars().next().filter(|first| "\"'".contains(*first));
        return Some(match quoted {
            Some(quote) => value[1..]
                .split(quote)
                .next()
                .unwrap_or_default()
                .to_owned(),
            None => value
                .split([' ', ','])
                .next()
                .unwrap_or_default()
                .to_owned(),
        });
    }
}

/// Hours with a fraction, such as `-1.5`, in seconds.
fn hours(text: &str) -> i64 {
    let hours: f64 = text.trim().parse().unwrap_or(0.0);
    if hours.is_finite() && hours.abs() <= 48.0 {
        #[expect(clippy::cast_possible_truncation, reason = "it is at most two days")]
        #[expect(clippy::cast_precision_loss, reason = "an hour has 3600 seconds")]
        return (hours * HOUR as f64).round() as i64;
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list(text: &str) -> Playlist {
        read("a.m3u", text.as_bytes()).unwrap()
    }

    fn entry(name: &str, id: &str, other_name: &str, shift: i64) -> Entry {
        let owned = str::to_owned;
        Entry {
            name: owned(name),
            id: owned(id),
            other_name: owned(other_name),
            shift,
        }
    }

    #[test]
    fn reads_what_players_read() {
        let found = list(
            "\u{feff}#EXTM3U tvg-shift=\"1\" url-tvg=\"http://u:p@x.example/g\"\r\n\
             #EXTINF:-1 tvg-id=\"One.example\" tvg-name='One, two' group-title=\"A, B\",One HD, extra\r\n\
             http://u:p@x.example/1\r\n\
             #EXTINF:0,Two\n\
             #EXTINF:-1 tvg-shift=-1.5 xtvg-id=\"no\" tvg-id=,Three\n\
             #EXTINF:-1 tvg-id=\"four,Four\n\
             #EXTINF:-1 tvg-id=\"five\",http://u:p@x.example/5\n\
             #EXTINF:-1,\n#EXTINF:0,Two",
        );
        assert_eq!(
            found.entries,
            [
                entry("One HD, extra", "One.example", "One, two", 3600),
                entry("Two", "", "", 3600),
                entry("Three", "", "", -5400),
                entry("Four", "four", "", 3600),
                entry("", "five", "", 3600),
            ]
        );
        assert_eq!(found.nameless, 1);
        assert_eq!(found.entries[4].label(), "five");
        assert!(found.entries[0].is_called("One.example") && !found.entries[1].is_called(""));
    }

    #[test]
    fn refuses_what_is_no_playlist() {
        let endless = "x".repeat(3 * LONGEST_LINE);
        for text in ["", "<html>", "#EXTM3U\n#EXTINF:10.0,\n1.ts\n", &endless] {
            let error = read("a.m3u", text.as_bytes()).unwrap_err().to_string();
            assert!(error.starts_with("a.m3u "), "{error}");
        }
    }

    #[test]
    fn a_shift_that_makes_no_sense_is_none() {
        for text in ["", "x", "inf", "NaN", "99"] {
            assert_eq!(hours(text), 0);
        }
    }
}
