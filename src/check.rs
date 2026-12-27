//! Looks at guides without changing anything: what is wrong in each, where two of
//! them disagree, and which channel an entry of the playlist means.

use std::collections::{HashMap, HashSet};

use crate::collect::{Airing, Guides};
use crate::compare::{Side, Verdict, compare};
use crate::merge::{self, without_repeats};
use crate::names::{Index, Known, Match};
use crate::playlist::Playlist;
use crate::rules::Rules;
use crate::time::{MINUTE, Zone};

/// A time without a programme that is worth a note.
pub const LONG_GAP: i64 = 30 * MINUTE;

/// What one guide has, by the numbers of its channels.
#[derive(Debug, Default)]
pub struct State {
    pub first: Option<i64>,
    pub last: Option<i64>,
    /// Channels with times that state no zone.
    pub without_zone: Vec<usize>,
    /// Programmes that start before the one in front of them ends.
    pub overlaps: u64,
    pub overlapping: Vec<usize>,
    pub gaps: u64,
    pub without_end: u64,
    /// Programmes that end when they start, or before that.
    pub reversed: u64,
    pub reversing: Vec<usize>,
    pub repeated: u64,
    /// Channels with programmes and without a description, and the other way round.
    pub undescribed: Vec<usize>,
    pub empty: Vec<usize>,
}

/// The same channel in two guides.
#[derive(Debug)]
pub struct Compared {
    pub channel: usize,
    pub guide: usize,
    /// The channel and the guide that it is compared with.
    pub reference_channel: usize,
    pub reference: usize,
    pub verdict: Verdict,
}

/// A channel that has another identifier in an earlier guide.
#[derive(Debug)]
pub struct Twin {
    pub channel: usize,
    pub guide: usize,
    pub known: usize,
    /// Their programmes do not contradict it.
    pub is_sure: bool,
}

#[derive(Debug)]
pub struct Check {
    pub states: Vec<State>,
    pub compared: Vec<Compared>,
    pub twins: Vec<Twin>,
    /// What each entry of the playlist means.
    pub entries: Vec<Match>,
}

pub struct Options<'a> {
    /// Zones whose clock the guides can follow.
    pub zones: &'a [Zone],
    /// The guide whose times are right.
    pub trusted: Option<usize>,
}

/// The programmes by channel and guide, each list in the order of time.
type Lists = HashMap<(usize, usize), Vec<Airing>>;

pub fn check(
    guides: &Guides,
    rules: &Rules,
    playlist: Option<&Playlist>,
    options: &Options,
) -> Check {
    let mut lists = Lists::new();
    for airing in &guides.airings {
        let key = (airing.channel as usize, usize::from(airing.source));
        lists.entry(key).or_default().push(*airing);
    }
    for list in lists.values_mut() {
        list.sort_by_key(|airing| (airing.start, airing.at));
    }
    let known = merge::known(&guides.channels);
    // The guide that is trusted is the reference, and otherwise the first one.
    let mut order: Vec<usize> = (0..guides.sources.len()).collect();
    order.sort_by_key(|guide| Some(*guide) != options.trusted);
    let same = same_channels(guides, &known, &order);
    let mut compared = compare_all(guides, &lists, &order, &same, options);
    compared.sort_by_key(|compared| (compared.guide, compared.channel));
    let twins = twins(guides, &same, &compared);
    Check {
        states: states(guides, &lists),
        compared,
        twins,
        entries: playlist.map_or_else(Vec::new, |playlist| entries(&known, rules, playlist)),
    }
}

fn states(guides: &Guides, lists: &Lists) -> Vec<State> {
    let mut states: Vec<State> = guides.sources.iter().map(|_| State::default()).collect();
    for (at, channel) in guides.channels.iter().enumerate() {
        for (guide, state) in states.iter_mut().enumerate() {
            match lists.get(&(at, guide)) {
                Some(list) => {
                    state.add(at, list);
                    if !channel.is_described_by(guide) {
                        state.undescribed.push(at);
                    }
                }
                None if channel.is_described_by(guide) => state.empty.push(at),
                None => {}
            }
        }
    }
    states
}

/// Compares every channel with the same one in the first guide that has it.
fn compare_all(
    guides: &Guides,
    lists: &Lists,
    order: &[usize],
    same: &HashMap<usize, usize>,
    options: &Options,
) -> Vec<Compared> {
    let having = |channel: usize| {
        let having = order.iter().copied();
        having.filter(move |guide| lists.contains_key(&(channel, *guide)))
    };
    let mut all = Vec::new();
    for channel in 0..guides.channels.len() {
        let mut own = having(channel);
        let Some(first) = own.next() else { continue };
        let (reference_channel, reference, others) = match same.get(&channel) {
            Some(known) => match having(*known).next().filter(|guide| *guide != first) {
                Some(guide) => (*known, guide, vec![first]),
                None => continue,
            },
            None => (channel, first, own.collect()),
        };
        let sides: &[Side] = if options.trusted == Some(reference) {
            &[Side::This]
        } else {
            &[Side::This, Side::Reference]
        };
        for guide in others {
            let verdict = compare(
                &lists[&(channel, guide)],
                &lists[&(reference_channel, reference)],
                &guides.titles,
                options.zones,
                sides,
            );
            all.push(Compared {
                channel,
                guide,
                reference_channel,
                reference,
                verdict,
            });
        }
    }
    all
}

fn twins(guides: &Guides, same: &HashMap<usize, usize>, compared: &[Compared]) -> Vec<Twin> {
    let other = compared
        .iter()
        .filter(|compared| matches!(compared.verdict, Verdict::Differ(_)))
        .map(|compared| compared.channel);
    let other: HashSet<usize> = other.collect();
    let mut twins: Vec<Twin> = having(guides)
        .iter()
        .enumerate()
        .filter_map(|(channel, guides)| Some((channel, *same.get(&channel)?, guides)))
        .flat_map(|(channel, known, guides)| {
            let is_sure = !other.contains(&channel);
            guides.iter().map(move |guide| Twin {
                channel,
                guide: *guide,
                known,
                is_sure,
            })
        })
        .collect();
    twins.sort_by_key(|twin| (twin.guide, twin.channel));
    twins
}

/// The guides that have each channel, with or without programmes.
fn having(guides: &Guides) -> Vec<HashSet<usize>> {
    let mut having: Vec<HashSet<usize>> = vec![HashSet::new(); guides.channels.len()];
    for airing in &guides.airings {
        having[airing.channel as usize].insert(usize::from(airing.source));
    }
    for (having, channel) in having.iter_mut().zip(&guides.channels) {
        having.extend(channel.described.iter().map(|guide| usize::from(*guide)));
    }
    having
}

/// Entries that a rule is about count as linked: the merged guide has them.
fn entries(known: &[Known], rules: &Rules, playlist: &Playlist) -> Vec<Match> {
    let index = Index::new(known);
    let ids: HashMap<&str, usize> = known
        .iter()
        .enumerate()
        .map(|(at, channel)| (channel.id, at))
        .collect();
    let links: HashMap<&str, &str> = rules
        .playlist
        .iter()
        .map(|link| (link.entry.as_str(), link.channel.as_str()))
        .collect();
    let find = |entry: &crate::playlist::Entry| {
        let by_rule = [&entry.id, &entry.name]
            .into_iter()
            .find_map(|name| links.get(name.as_str()));
        match by_rule.and_then(|channel| ids.get(channel)) {
            Some(channel) => Match::Linked(vec![*channel]),
            None => index.find(entry),
        }
    };
    playlist.entries.iter().map(find).collect()
}

/// Channels that only a later guide has, under the name of one in an earlier guide.
fn same_channels(guides: &Guides, known: &[Known], order: &[usize]) -> HashMap<usize, usize> {
    let having = having(guides);
    let mut twins = HashMap::new();
    let mut earlier: Vec<usize> = Vec::new();
    let mut seen: HashSet<usize> = HashSet::new();
    for guide in order {
        let of_guide = (0..known.len()).filter(|at| having[*at].contains(guide));
        let new: Vec<usize> = of_guide.filter(|at| !seen.contains(at)).collect();
        if !earlier.is_empty() {
            let before: Vec<Known> = earlier
                .iter()
                .map(|at| Known {
                    id: known[*at].id,
                    names: known[*at].names.clone(),
                })
                .collect();
            let index = Index::new(&before);
            for channel in &new {
                let found = index.same(known[*channel].id, &known[*channel].names);
                // A guide that has both means two channels.
                let found = found
                    .map(|at| earlier[at])
                    .filter(|at| !having[*at].contains(guide));
                if let Some(found) = found {
                    twins.insert(*channel, found);
                }
            }
        }
        seen.extend(&new);
        earlier.extend(new);
    }
    // Two channels of one guide cannot both be the same one of another.
    let mut claims: HashMap<(usize, usize), u32> = HashMap::new();
    for (channel, known) in &twins {
        for guide in &having[*channel] {
            *claims.entry((*known, *guide)).or_default() += 1;
        }
    }
    twins.retain(|channel, known| {
        having[*channel]
            .iter()
            .all(|guide| claims[&(*known, *guide)] == 1)
    });
    twins
}

impl State {
    /// Adds a channel with its programmes in the order of time.
    fn add(&mut self, channel: usize, airings: &[Airing]) {
        let places: Vec<usize> = (0..airings.len()).collect();
        let own = without_repeats(airings, &places);
        self.repeated += (airings.len() - own.len()) as u64;
        if airings.iter().any(|airing| airing.offset.is_none()) {
            self.without_zone.push(channel);
        }
        let (mut overlaps, mut reversed) = (0, 0);
        let mut before: Option<(Airing, i64)> = None;
        for airing in own.iter().map(|at| airings[*at]) {
            self.first = Some(
                self.first
                    .map_or(airing.start, |first| first.min(airing.start)),
            );
            let end = airing.stop.filter(|stop| *stop > airing.start);
            match airing.stop {
                None => self.without_end += 1,
                Some(stop) if stop <= airing.start => reversed += 1,
                _ => {}
            }
            let last = end.unwrap_or(airing.start);
            self.last = Some(self.last.map_or(last, |known| known.max(last)));
            if let Some((other, until)) = before {
                let shares_slot = airing.is_clump && other.is_clump && airing.start == other.start;
                if airing.start < until && !shares_slot {
                    overlaps += 1;
                } else if other.stop.is_some() && airing.start - until > LONG_GAP {
                    self.gaps += 1;
                }
            }
            let until = before.map_or(last, |(_, until)| until.max(last));
            before = Some((airing, until));
        }
        self.overlaps += overlaps;
        self.reversed += reversed;
        if overlaps > 0 {
            self.overlapping.push(channel);
        }
        if reversed > 0 {
            self.reversing.push(channel);
        }
    }
}

impl Check {
    /// How many things are certainly wrong, each of them with a rule or a repair.
    pub fn findings(&self, rules: &Rules) -> usize {
        let of_state = |state: &State| {
            usize::from(state.overlaps > 0 && !rules.trims_overlaps)
                + usize::from(state.reversed > 0 && !rules.adds_stops)
        };
        let of_states: usize = self.states.iter().map(of_state).sum();
        let of_times = self
            .compared
            .iter()
            .filter(|compared| compared.verdict.is_wrong())
            .count();
        let of_twins = self.twins.iter().filter(|twin| twin.is_sure).count();
        let is_sure = |found: &&Match| matches!(found, Match::Suggested(_, why) if why.is_sure());
        of_states + of_times + of_twins + self.entries.iter().filter(is_sure).count()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::collect::tests::guides;
    use crate::names::Why;
    use crate::playlist;
    use crate::rules::{self, SourceName};
    use crate::time::HOUR;

    fn programme(channel: &str, start: &str, stop: &str, more: &str) -> String {
        let stop = if stop.is_empty() {
            String::new()
        } else {
            format!(" stop='20261225{stop}'")
        };
        format!(
            "<programme start='20261225{start}'{stop} channel='{channel}'{more}><title>{start}</title></programme>"
        )
    }

    fn channel(id: &str, name: &str) -> String {
        format!("<channel id='{id}'><display-name>{name}</display-name></channel>")
    }

    const PLAIN: Options = Options {
        zones: &[],
        trusted: None,
    };

    #[test]
    fn counts_what_is_wrong_in_a_guide() {
        let inner = [
            channel("3", "Three"),
            programme("1", "1000", "1100", ""),
            programme("1", "1000", "1100", ""),
            programme("1", "1030", "1040", ""),
            programme("1", "1050", "1130", ""),
            programme("1", "1201", "1300", ""),
            programme("1", "1300", "", ""),
            programme("1", "1500", "1500", ""),
            programme("2", "1000 +0000", "1100 +0000", " clumpidx='0/2'"),
            programme("2", "1000 +0000", "1100 +0000", " clumpidx='1/2'"),
        ]
        .concat();
        let guides = guides(&[&inner], "", false);
        let found = check(&guides, &Rules::default(), None, &PLAIN);
        let state = &found.states[0];
        assert_eq!((state.repeated, state.overlaps, state.gaps), (1, 2, 1));
        assert_eq!((state.without_end, state.reversed), (1, 1));
        let ids = |list: &[usize]| {
            list.iter()
                .map(|at| guides.channels[*at].id.clone())
                .collect::<Vec<_>>()
        };
        assert_eq!(ids(&state.overlapping), ["1"]);
        assert_eq!(ids(&state.without_zone), ["1"]);
        assert_eq!(ids(&state.undescribed), ["1", "2"]);
        assert_eq!(ids(&state.empty), ["3"]);
        assert_eq!(state.last.unwrap() - state.first.unwrap(), 5 * HOUR);
        assert_eq!(found.findings(&Rules::default()), 2);
    }

    #[test]
    fn finds_the_same_channel_under_another_name() {
        let a = [
            channel("One.nl", "One"),
            channel("Two.nl", "Two"),
            channel("Six.nl", "Six"),
        ]
        .concat();
        let b = [
            channel("1", "ONE HD"),
            channel("two.NL", "x"),
            channel("3", "Three"),
        ]
        .concat();
        let c = [
            channel("one", "One FHD"),
            channel("One.nl", "One"),
            channel("6a", "Six HD"),
            channel("6b", "SIX"),
        ]
        .concat();
        let guides = guides(&[&a, &b, &c], "", false);
        let found = check(&guides, &Rules::default(), None, &PLAIN);
        let id = |at: usize| guides.channels[at].id.as_str();
        let twins: Vec<_> = found
            .twins
            .iter()
            .map(|twin| (twin.guide, id(twin.channel), id(twin.known)))
            .collect();
        assert_eq!(twins, [(1, "1", "One.nl"), (1, "two.NL", "Two.nl")]);
    }

    #[test]
    fn a_rule_settles_an_entry() {
        let guides = guides(&[&channel("One.nl", "One")], "", false);
        let list = playlist::read(
            "l",
            "#EXTINF:0,ONE HD\n#EXTINF:0,One +1\n#EXTINF:0,Two".as_bytes(),
        )
        .unwrap();
        let find = |rules: &str| {
            let rules = rules::read(rules, &[SourceName::new("a.xml")]).unwrap();
            let found = check(&guides, &rules, Some(&list), &PLAIN);
            (found.findings(&rules), found.entries)
        };
        let (findings, entries) = find("");
        assert_eq!(findings, 1);
        assert_eq!(
            entries,
            [
                Match::Suggested(0, Why::Name),
                Match::Suggested(0, Why::Later(HOUR)),
                Match::None
            ]
        );
        let (findings, entries) = find("[[playlist]]\nentry = 'ONE HD'\nchannel = 'One.nl'");
        assert_eq!((findings, &entries[0]), (0, &Match::Linked(vec![0])));
    }

    #[test]
    fn the_trusted_guide_is_the_reference() {
        let list = |hour: u32| -> String {
            (0..20)
                .map(|at| {
                    let minutes = hour * 60 + at * 35;
                    let start = format!("{:02}{:02}", minutes / 60, minutes % 60);
                    format!("<programme start='20261225{start} +0000' channel='1'><title>show {at}</title></programme>")
                })
                .collect::<Vec<_>>()
                .concat()
        };
        let guides = guides(&[&list(3), &list(2)], "", false);
        for (trusted, expected) in [
            (None, (1, 0, -HOUR)),
            (Some(0), (1, 0, -HOUR)),
            (Some(1), (0, 1, HOUR)),
        ] {
            let found = check(
                &guides,
                &Rules::default(),
                None,
                &Options {
                    zones: &[],
                    trusted,
                },
            );
            let compared = &found.compared[0];
            let Verdict::Later(seconds, _) = compared.verdict else {
                panic!("{:?}", compared.verdict)
            };
            assert_eq!((compared.guide, compared.reference, seconds), expected);
        }
    }
}
