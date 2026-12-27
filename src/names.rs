//! Finds the channel of a guide that an entry of a playlist means.

use std::collections::HashMap;

use crate::playlist::Entry;
use crate::time::HOUR;

/// Words that say how sharp the picture is, and nothing about which channel it is.
const QUALITY: [&str; 15] = [
    "hd", "fhd", "sd", "hq", "lq", "hevc", "h264", "h265", "x264", "x265", "1080p", "1080i",
    "720p", "576p", "576i",
];
/// The same, but such a channel often has programmes of its own.
const SHARPER: [&str; 3] = ["uhd", "4k", "8k"];

pub struct Known<'a> {
    pub id: &'a str,
    pub names: Vec<&'a str>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Why {
    /// The same identifier in other capitals.
    Capitals,
    /// The same name without spaces and words such as HD.
    Name,
    /// The name fits more than one channel.
    Several,
    /// The name ends in +1 or the like.
    Later(i64),
    /// The name starts with a country that the identifier does not confirm.
    Country,
    /// The entry is the UHD version.
    Sharper,
    /// The name looks like the identifier.
    Identifier,
}

impl Why {
    pub fn is_sure(self) -> bool {
        matches!(self, Self::Capitals | Self::Name)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Match {
    /// A player finds it by itself.
    Linked(Vec<usize>),
    Suggested(usize, Why),
    None,
}

pub struct Index<'a> {
    channels: &'a [Known<'a>],
    ids: HashMap<&'a str, usize>,
    names: HashMap<&'a str, Vec<usize>>,
    folded: HashMap<String, Vec<usize>>,
    cleaned: HashMap<String, Vec<usize>>,
    identifiers: HashMap<String, Vec<usize>>,
}

impl<'a> Index<'a> {
    pub fn new(channels: &'a [Known<'a>]) -> Self {
        let mut index = Self {
            channels,
            ids: HashMap::new(),
            names: HashMap::new(),
            folded: HashMap::new(),
            cleaned: HashMap::new(),
            identifiers: HashMap::new(),
        };
        for (at, channel) in channels.iter().enumerate() {
            index.ids.insert(channel.id, at);
            add(&mut index.folded, channel.id.to_lowercase(), at);
            let start = channel
                .id
                .rsplit_once('.')
                .map_or(channel.id, |(start, _)| start);
            add(&mut index.identifiers, clean(start).0, at);
            for name in &channel.names {
                let list = index.names.entry(name).or_default();
                if !list.contains(&at) {
                    list.push(at);
                }
                add(&mut index.cleaned, clean(name).0, at);
            }
        }
        index
    }

    /// Finds a channel by its identifier or name, as players do.
    pub fn exact(&self, entry: &Entry) -> Vec<usize> {
        if let Some(at) = self
            .ids
            .get(entry.id.as_str())
            .filter(|_| !entry.id.is_empty())
        {
            return vec![*at];
        }
        let names = [&entry.other_name, &entry.name];
        let mut names = names.into_iter().filter(|name| !name.is_empty());
        names
            .find_map(|name| self.names.get(name.as_str()).cloned())
            .unwrap_or_default()
    }

    pub fn find(&self, entry: &Entry) -> Match {
        let linked = self.exact(entry);
        if !linked.is_empty() {
            return Match::Linked(linked);
        }
        if !entry.id.is_empty()
            && let Some([only]) = self.folded.get(&entry.id.to_lowercase()).map(Vec::as_slice)
        {
            return Match::Suggested(*only, Why::Capitals);
        }
        let mut names = vec![entry.name.as_str(), entry.other_name.as_str()];
        names.dedup();
        for name in names.into_iter().filter(|name| !name.is_empty()) {
            if let Some((at, why)) = self.by_name(name) {
                return Match::Suggested(at, why);
            }
        }
        Match::None
    }

    /// The channel that has the same name as another guide gives, when only one has.
    pub fn same(&self, id: &str, names: &[&str]) -> Option<usize> {
        if let Some([only]) = self.folded.get(&id.to_lowercase()).map(Vec::as_slice) {
            return Some(*only);
        }

        names.iter().find_map(|name| match self.by_name(name) {
            Some((at, Why::Name)) => Some(at),
            _ => None,
        })
    }

    fn by_name(&self, name: &str) -> Option<(usize, Why)> {
        if let Some(found) = self.by_clean(name) {
            return Some(found);
        }
        let (country, rest) = without_country(name)?;
        let (at, why) = self.by_clean(rest)?;
        let suffix = self.channels[at]
            .id
            .rsplit_once('.')
            .map(|(_, suffix)| suffix);
        let is_confirmed = suffix.is_some_and(|suffix| suffix.eq_ignore_ascii_case(country));
        let why = if why == Why::Name && !is_confirmed {
            Why::Country
        } else {
            why
        };
        Some((at, why))
    }

    fn by_clean(&self, name: &str) -> Option<(usize, Why)> {
        let (cleaned, is_sharper) = clean(name);
        if cleaned.is_empty() {
            return None;
        }
        if let Some(found) = self.cleaned.get(&cleaned) {
            let why = match found.len() {
                1 if is_sharper => Why::Sharper,
                1 => Why::Name,
                _ => Why::Several,
            };
            return Some((found[0], why));
        }
        if let Some((base, hours)) = cleaned.rsplit_once('+')
            && let Ok(hours @ 1..=24) = hours.parse::<i64>()
            && let Some([only]) = self.cleaned.get(base).map(Vec::as_slice)
        {
            return Some((*only, Why::Later(hours * HOUR)));
        }
        match self.identifiers.get(&cleaned).map(Vec::as_slice) {
            Some([only]) => Some((*only, Why::Identifier)),
            _ => None,
        }
    }
}

fn add(index: &mut HashMap<String, Vec<usize>>, key: String, at: usize) {
    if key.is_empty() {
        return;
    }
    let list = index.entry(key).or_default();
    if !list.contains(&at) {
        list.push(at);
    }
}

/// A name without capitals, spaces, dots, dashes and words about the picture, and
/// whether one of those said that it is the sharper version. Numbers, `+1` and
/// regions stay, because they make it another channel.
fn clean(name: &str) -> (String, bool) {
    let is_space = |character: char| {
        character.is_whitespace() || "-_.:|()[]/\u{2010}\u{2013}\u{2014}\u{a0}".contains(character)
    };
    let lower = name.to_lowercase();
    let words = || lower.split(is_space).filter(|word| !word.is_empty());
    let is_about_channel = |word: &&str| !QUALITY.contains(word) && !SHARPER.contains(word);
    let kept: String = words().filter(is_about_channel).collect();
    if kept.is_empty() {
        return (words().collect(), false);
    }
    (kept, words().any(|word| SHARPER.contains(&word)))
}

/// Takes `NL` from the start of `NL: One`, `|NL| One`, `[NL] One` and `NL | One`.
fn without_country(name: &str) -> Option<(&str, &str)> {
    let name = name.trim_start_matches(['|', '[', '(', ' ']);
    let end = name.find(|character: char| !character.is_ascii_alphabetic())?;
    let (country, rest) = name.split_at(end);
    let mark = rest.trim_start();
    let is_marked = mark.starts_with([':', '|', ']', ')']) || rest.starts_with(" - ");
    ((2..=3).contains(&country.len()) && is_marked).then(|| (country, &mark[1..]))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(id: &str, name: &str) -> Entry {
        Entry {
            name: name.to_owned(),
            id: id.to_owned(),
            other_name: String::new(),
            shift: 0,
        }
    }

    fn find(id: &str, name: &str) -> String {
        let known = |id, names: &[&'static str]| Known {
            id,
            names: names.to_vec(),
        };
        let channels = [
            known("RTL4.nl", &["RTL 4"]),
            known("RTL5.nl", &["RTL 5", "RTL5"]),
            known("BBCOne.uk", &["BBC One"]),
            known("BBCOneWales.uk", &["BBC One Wales"]),
            known("Film.a", &["Film HD"]),
            known("Film.b", &["Film"]),
            known("Hits.example", &[]),
            known("HD.example", &["HD"]),
        ];
        match Index::new(&channels).find(&entry(id, name)) {
            Match::Linked(all) => {
                let ids: Vec<&str> = all.iter().map(|at| channels[*at].id).collect();
                format!("linked {}", ids.join(" "))
            }
            Match::Suggested(at, why) => format!("{} {why:?}", channels[at].id),
            Match::None => "none".to_owned(),
        }
    }

    #[test]
    fn a_player_finds_what_is_equal() {
        assert_eq!(find("RTL4.nl", "x"), "linked RTL4.nl");
        assert_eq!(find("", "RTL 5"), "linked RTL5.nl");
        assert_eq!(find("other", "Film HD"), "linked Film.a");
    }

    #[test]
    fn is_sure_only_of_the_same_name() {
        assert_eq!(find("rtl4.NL", "x"), "RTL4.nl Capitals");
        assert_eq!(find("", "rtl4 FHD"), "RTL4.nl Name");
        assert_eq!(find("", "RTL-5 (HEVC)"), "RTL5.nl Name");
        assert_eq!(find("", "NL: RTL 4 HD"), "RTL4.nl Name");
        assert_eq!(find("", "|UK| BBC One"), "BBCOne.uk Name");
        assert_eq!(find("", "BBC One Wales HD"), "BBCOneWales.uk Name");
    }

    #[test]
    fn asks_when_it_can_be_another_one() {
        assert_eq!(find("", "RTL 4+1"), "RTL4.nl Later(3600)");
        assert_eq!(find("", "NL | RTL4 +2 HD"), "RTL4.nl Later(7200)");
        assert_eq!(find("", "US: BBC One"), "BBCOne.uk Country");
        assert_eq!(find("", "RTL 4 UHD"), "RTL4.nl Sharper");
        assert_eq!(find("", "Film FHD"), "Film.a Several");
        assert_eq!(find("", "Hits"), "Hits.example Identifier");
    }

    #[test]
    fn gives_no_channel_the_guide_of_another() {
        for name in [
            "RTL",
            "RTL 45",
            "RTL 7",
            "RTL 4K",
            "BBC",
            "BBC One Scotland",
            "BBC Two",
            "4",
            "RTL 4+",
            "RTL 4 +99",
            "SPORT:",
            "-",
            "FHD",
            "HD HD",
        ] {
            assert_eq!(find("", name), "none", "{name}");
        }
    }

    #[test]
    fn finds_the_same_channel_of_another_guide() {
        let channels = [
            Known {
                id: "One.nl",
                names: vec!["One"],
            },
            Known {
                id: "Two.nl",
                names: vec!["Two", "Second"],
            },
        ];
        let index = Index::new(&channels);
        assert_eq!(index.same("one.nl", &[]), Some(0));
        assert_eq!(index.same("2", &["Other", "SECOND HD"]), Some(1));
        assert_eq!(index.same("2", &["Two +1"]), None);
    }
}
