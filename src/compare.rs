//! Compares the times of one channel in two guides, and finds out by how much one
//! of them is off.
//!
//! A guide that is right may never be called wrong, so a difference only counts
//! when most programmes show it, their titles agree, and no other difference fits
//! nearly as well.

use std::collections::HashMap;

use crate::collect::{Airing, Titles};
use crate::time::{HOUR, MINUTE, Zone};

/// How many programmes both guides have to have at the same time.
pub const FEWEST: u32 = 10;
/// How many of a hundred have to agree.
const MOST_PART: u32 = 80;
/// Guides round the time that a programme starts. This much apart is the same.
const TOLERANCE: i64 = 2 * MINUTE;
/// Zones differ by a multiple of this, and by no more than `FURTHEST` for a guide
/// of the place where it is used.
const STEP: i64 = 15 * MINUTE;
const FURTHEST: i64 = 15 * HOUR;
/// Clocks that were mixed up differ by a multiple of this. Anything else is more
/// likely another showing of the same programmes.
const CLOCK_STEP: i64 = 30 * MINUTE;
/// How many programmes are enough when other channels already prove the difference.
const FEWEST_WITH_OTHERS: u32 = 3;
/// Limits on the work for one channel with very many programmes.
const MOST_COMPARED: usize = 2000;
const MOST_VOTERS: usize = 200;
const MOST_NEAR: usize = 200;
/// How many programmes that start at one time are looked at.
const MOST_AT_ONCE: usize = 8;
const CANDIDATES: usize = 12;
/// One in this many programmes is the least that makes one explanation better than
/// another one.
const MARGIN: u64 = 20;
const SHORTEST_PART: usize = 4;

/// How many programmes agree.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Evidence {
    /// Those that lie within the time that the other guide covers.
    pub compared: u32,
    /// Of these, how many start when one in the other guide does.
    pub together: u32,
    /// Of these, how many have the same title too.
    pub alike: u32,
}

impl Evidence {
    fn starts_fit(self) -> bool {
        self.compared >= FEWEST && self.together * 100 >= self.compared * MOST_PART
    }

    fn fits(self) -> bool {
        self.starts_fit() && self.alike * 2 >= self.together
    }

    /// Whether clearly more of the programmes have the same title.
    fn beats(self, other: Self) -> bool {
        let part = |own: Self, by: Self| u64::from(own.alike) * u64::from(by.compared);
        let all = u64::from(self.compared) * u64::from(other.compared);
        part(self, other) * MARGIN >= part(other, self) * MARGIN + all
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    This,
    Reference,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    /// The guides have too little in common to say anything.
    TooFew(Evidence),
    Agree(Evidence),
    /// Agrees, and would do so as well at another time, because the channel shows the
    /// same programmes again and again.
    Repeats(Evidence),
    /// This guide is later than the reference by so many seconds.
    Later(i64, Evidence),
    /// The clock of this zone was written without saying so, or as if it were UTC.
    Local {
        side: Side,
        zone: String,
        evidence: Evidence,
    },
    /// Two differences, as around a change of the clock.
    Mixed([(i64, u32); 2], Evidence),
    /// Probably later by so many seconds, by start times only or with others that
    /// fit too.
    Perhaps(i64, Evidence),
    /// Start at the same times, which are those of every channel, with other titles.
    Unclear(Evidence),
    /// The programmes are not the same ones.
    Differ(Evidence),
}

impl Verdict {
    /// One of the two guides is wrong.
    pub fn is_wrong(&self) -> bool {
        matches!(self, Self::Later(..) | Self::Local { .. } | Self::Mixed(..))
    }

    /// Whether the programmes speak against it being the same channel.
    pub fn contradicts(&self) -> bool {
        match self {
            Self::Differ(_) | Self::Unclear(_) | Self::Perhaps(..) => true,
            Self::TooFew(few) => few.compared >= FEWEST_WITH_OTHERS && few.alike * 2 < few.compared,
            Self::Agree(_)
            | Self::Repeats(_)
            | Self::Later(..)
            | Self::Local { .. }
            | Self::Mixed(..) => false,
        }
    }

    /// The same explanation, on other evidence.
    pub fn is_same_as(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Later(one, _), Self::Later(other, _)) => one == other,
            (
                Self::Local { side, zone, .. },
                Self::Local {
                    side: other_side,
                    zone: other_zone,
                    ..
                },
            ) => side == other_side && zone == other_zone,
            _ => false,
        }
    }

    /// Whether this explanation, which other channels prove, may take the place of what
    /// was found here. When `is_common`, most channels of the two guides prove it, and
    /// it only has to do as well. Otherwise most of them are right, and it has to do
    /// better on enough programmes, unless this channel already points that way.
    pub fn replaces(&self, other: &Self, is_common: bool) -> bool {
        let (own, others) = (self.evidence(), other.evidence());
        let at_least = u64::from(own.alike) * u64::from(others.compared)
            >= u64::from(others.alike) * u64::from(own.compared);
        match other {
            Self::Agree(_) => own.beats(others),
            Self::Perhaps(..) | Self::Later(..) | Self::Local { .. } | Self::Mixed(..) => at_least,
            _ if is_common => at_least,
            _ => own.compared >= FEWEST && own.beats(others),
        }
    }

    pub fn evidence(&self) -> Evidence {
        match self {
            Self::TooFew(evidence)
            | Self::Agree(evidence)
            | Self::Repeats(evidence)
            | Self::Later(_, evidence)
            | Self::Local { evidence, .. }
            | Self::Mixed(_, evidence)
            | Self::Perhaps(_, evidence)
            | Self::Unclear(evidence)
            | Self::Differ(evidence) => *evidence,
        }
    }
}

/// One programme, as far as it matters here.
#[derive(Debug, Clone, Copy)]
struct Show {
    start: i64,
    titles: [u32; 2],
}

/// Compares the programmes of a channel, each list in the order of time. `sides` are
/// the guides that can be wrong, and `zones` those whose clock they can follow.
pub fn compare(
    this: &[Airing],
    reference: &[Airing],
    titles: &Titles,
    zones: &[Zone],
    sides: &[Side],
) -> Verdict {
    let comparison = |this: &[Airing], reference: &[Airing]| Comparison {
        this: shows(this),
        reference: shows(reference),
        titles,
    };
    let written = comparison(this, reference);
    let now = written.at(0);
    let candidates = written.candidates();
    let mut found: Vec<(i64, Evidence)> = candidates
        .iter()
        .filter(|shift| **shift != 0)
        .map(|shift| (*shift, written.at(*shift)))
        .collect();
    found.sort_by_key(|(_, evidence)| std::cmp::Reverse(evidence.alike));
    // As much as ten programmes say about each: a few at the edge say nothing.
    let rivals: Vec<(i64, Evidence)> = found
        .iter()
        .filter(|(_, evidence)| evidence.fits())
        .copied()
        .collect();
    for zone in zones {
        for side in sides {
            let own = if *side == Side::This { this } else { reference };
            let read = in_zone(own, zone);
            if read
                .iter()
                .zip(own)
                .all(|(one, other)| one.start == other.start)
            {
                continue;
            }
            let moved = match side {
                Side::This => comparison(&read, reference),
                Side::Reference => comparison(this, &read),
            };
            let evidence = moved.at(0);
            let is_proven = if now.fits() {
                // Right on one side of the change of the clock, and wrong on the other.
                let beats_all = rivals.iter().all(|(_, rival)| evidence.beats(*rival));
                evidence.beats(now) && beats_all
            } else {
                moved.is_only(0, evidence)
            };
            if evidence.fits() && is_proven {
                return Verdict::Local {
                    side: *side,
                    zone: zone.name.clone(),
                    evidence,
                };
            }
        }
    }
    if now.fits() {
        let by_part = |one: &&(i64, Evidence), other: &&(i64, Evidence)| {
            let part = |own: Evidence, by: Evidence| u64::from(own.alike) * u64::from(by.compared);
            part(one.1, other.1).cmp(&part(other.1, one.1))
        };
        let changes = [-HOUR, HOUR].into_iter().find_map(|shift| {
            let ((right, moved), all) = written.right_until(shift)?;
            all.beats(now)
                .then(|| Verdict::Mixed([(0, right), (-shift, moved)], all))
        });
        return match rivals.iter().max_by(by_part) {
            None if let Some(mixed) = changes => mixed,
            Some((shift, best)) if best.beats(now) => Verdict::Perhaps(-shift, *best),
            Some((_, best)) if !now.beats(*best) => Verdict::Repeats(now),
            _ => Verdict::Agree(now),
        };
    }
    if let Some(mixed) = mixed(&found) {
        return mixed;
    }
    if let Some((shift, evidence)) = found.first().copied()
        && evidence.fits()
    {
        return if shift % CLOCK_STEP == 0 && written.is_only(shift, evidence) {
            Verdict::Later(-shift, evidence)
        } else {
            Verdict::Perhaps(-shift, evidence)
        };
    }
    match written.by_starts() {
        Some((0, evidence)) => return Verdict::Agree(evidence),
        _ if now.starts_fit() => return Verdict::Unclear(now),
        Some((shift, evidence)) => return Verdict::Perhaps(-shift, evidence),
        None => {}
    }
    if now.compared < FEWEST {
        return Verdict::TooFew(now);
    }
    Verdict::Differ(now)
}

/// Whether an explanation that other channels of the same two guides prove holds for
/// this one too. It takes less for that, because it does not stand alone.
pub fn confirm(
    this: &[Airing],
    reference: &[Airing],
    titles: &Titles,
    zones: &[Zone],
    proven: &Verdict,
) -> Option<Verdict> {
    let mut comparison = Comparison {
        this: shows(this),
        reference: shows(reference),
        titles,
    };
    let shift = match proven {
        Verdict::Later(seconds, _) => -seconds,
        Verdict::Local { side, zone, .. } => {
            let zone = zones.iter().find(|known| known.name == *zone)?;
            match side {
                Side::This => comparison.this = shows(&in_zone(this, zone)),
                Side::Reference => comparison.reference = shows(&in_zone(reference, zone)),
            }
            0
        }
        _ => return None,
    };
    let evidence = comparison.at(shift);
    let holds = evidence.compared >= FEWEST_WITH_OTHERS
        && evidence.together * 100 >= evidence.compared * MOST_PART
        && evidence.alike * 2 >= evidence.together;
    holds.then(|| match proven {
        Verdict::Local { side, zone, .. } => Verdict::Local {
            side: *side,
            zone: zone.clone(),
            evidence,
        },
        _ => Verdict::Later(-shift, evidence),
    })
}

/// Two differences of which one is an hour more than the other, and that explain the
/// programmes together: the clock was changed in between.
fn mixed(found: &[(i64, Evidence)]) -> Option<Verdict> {
    let [(first, one), (second, two), ..] = found else {
        return None;
    };
    let compared = one.compared.min(two.compared);
    let alike = one.alike + two.alike;
    let explains =
        compared >= FEWEST && alike * 100 >= compared * MOST_PART && alike * 100 <= compared * 105;
    let is_change = (first - second).abs() == HOUR && two.alike >= 4 && two.alike * 20 >= compared;
    let evidence = Evidence {
        compared,
        together: (one.together + two.together).min(compared),
        alike: alike.min(compared),
    };
    let both = [(-first, one.alike), (-second, two.alike)];
    (explains && is_change).then_some(Verdict::Mixed(both, evidence))
}

/// The same programmes, with their digits read on the clock of a zone.
fn in_zone(airings: &[Airing], zone: &Zone) -> Vec<Airing> {
    let mut last = None;
    let read = |airing: &Airing| {
        let clock = airing.start + i64::from(airing.offset.unwrap_or(0));
        let start = zone.read(clock, last).0.instant();
        last = Some(start);
        Airing { start, ..*airing }
    };
    airings.iter().map(read).collect()
}

fn shows(airings: &[Airing]) -> Vec<Show> {
    let show = |airing: &Airing| Show {
        start: airing.start,
        titles: airing.titles,
    };
    let mut shows: Vec<Show> = airings.iter().map(show).collect();
    shows.sort_by_key(|show| show.start);
    shows
}

struct Comparison<'a> {
    this: Vec<Show>,
    reference: Vec<Show>,
    titles: &'a Titles,
}

impl Comparison<'_> {
    /// What agrees when this guide is moved by `shift` seconds.
    fn at(&self, shift: i64) -> Evidence {
        let mut evidence = Evidence::default();
        let (Some(first), Some(last)) = (self.reference.first(), self.reference.last()) else {
            return evidence;
        };
        let covered = first.start - TOLERANCE..=last.start + TOLERANCE;
        let inside = self
            .this
            .iter()
            .filter(|show| covered.contains(&(show.start + shift)));
        for show in inside.take(MOST_COMPARED) {
            evidence.compared += 1;
            let mut near = self
                .near(show.start + shift, TOLERANCE)
                .take(MOST_AT_ONCE)
                .peekable();
            if near.peek().is_some() {
                evidence.together += 1;
                evidence.alike += u32::from(near.any(|other| self.are_alike(show, other)));
            }
        }
        evidence
    }

    /// How many programmes are right and how many are moved by `shift`, when nearly all
    /// of the first come before nearly all of the others, or after them.
    fn right_until(&self, shift: i64) -> Option<((u32, u32), Evidence)> {
        const LEAST: u32 = 4;
        let (first, last) = (self.reference.first()?.start, self.reference.last()?.start);
        let shows = self
            .this
            .iter()
            .filter(|show| (first..=last).contains(&show.start));
        let fits = |show: &Show, shift: i64| {
            let mut near = self.near(show.start + shift, TOLERANCE).take(MOST_AT_ONCE);
            u32::from(near.any(|other| self.are_alike(show, other)))
        };
        let fits: Vec<(u32, u32)> = shows
            .take(MOST_COMPARED)
            .map(|show| (fits(show, 0), fits(show, shift)))
            .collect();
        let compared = u32::try_from(fits.len()).ok()?;
        let all_right: u32 = fits.iter().map(|(right, _)| right).sum();
        let all_moved: u32 = fits.iter().map(|(_, moved)| moved).sum();
        let (mut right, mut moved) = (0, 0);
        let mut best = (0, 0);
        for (is_right, is_moved) in fits {
            right += is_right;
            moved += is_moved;
            for (right, moved) in [(right, all_moved - moved), (all_right - right, moved)] {
                if right + moved > best.0 + best.1 && right.min(moved) >= LEAST {
                    best = (right, moved);
                }
            }
        }
        let alike = best.0 + best.1;
        let all = Evidence {
            compared,
            together: alike,
            alike,
        };
        (compared >= FEWEST && alike * 100 >= compared * 95).then_some((best, all))
    }

    fn near(&self, time: i64, distance: i64) -> impl Iterator<Item = &Show> {
        let from = self
            .reference
            .partition_point(|show| show.start < time - distance);
        let near = self.reference[from..].iter();
        near.take_while(move |show| show.start <= time + distance)
            .take(MOST_NEAR)
    }

    fn are_alike(&self, one: &Show, other: &Show) -> bool {
        let is_alike = |one: u32, other: u32| {
            if one == 0 || other == 0 {
                return false;
            }
            if one == other {
                return true;
            }
            let (one, other) = (self.titles.get(one), self.titles.get(other));
            let (short, long) = if one.len() < other.len() {
                (one, other)
            } else {
                (other, one)
            };
            short.chars().nth(SHORTEST_PART - 1).is_some() && long.contains(short)
        };
        one.titles
            .iter()
            .any(|one| other.titles.iter().any(|other| is_alike(*one, *other)))
    }

    /// The shifts at which most programmes with the same title start together.
    fn candidates(&self) -> Vec<i64> {
        let mut votes: HashMap<i64, u32> = HashMap::new();
        let step = self.this.len().div_ceil(MOST_VOTERS).max(1);
        for show in self.this.iter().step_by(step) {
            for other in self.near(show.start, FURTHEST) {
                let distance = other.start - show.start;
                let rounded = (distance + STEP / 2).div_euclid(STEP) * STEP;
                if (distance - rounded).abs() <= TOLERANCE && self.are_alike(show, other) {
                    *votes.entry(rounded).or_default() += 1;
                }
            }
        }
        let mut votes: Vec<(i64, u32)> = votes.into_iter().collect();
        votes.sort_by_key(|(shift, votes)| (std::cmp::Reverse(*votes), shift.abs(), *shift));
        votes
            .into_iter()
            .take(CANDIDATES)
            .map(|(shift, _)| shift)
            .collect()
    }

    /// No other shift gives even half as many programmes with the same title. On a
    /// channel that repeats itself several do, and then nothing is certain.
    fn is_only(&self, shift: i64, evidence: Evidence) -> bool {
        let mut others = self.candidates();
        others.push(0);
        others.retain(|other| *other != shift);
        others
            .iter()
            .all(|other| self.at(*other).alike * 2 <= evidence.alike)
    }

    /// The shift that the start times alone show, for guides in two languages.
    fn by_starts(&self) -> Option<(i64, Evidence)> {
        let steps = FURTHEST / STEP;
        let all = (-steps..=steps).map(|step| step * STEP);
        let mut found: Vec<(i64, Evidence)> = all.map(|shift| (shift, self.at(shift))).collect();
        found.sort_by_key(|(shift, evidence)| (std::cmp::Reverse(evidence.together), shift.abs()));
        let (shift, evidence) = *found.first()?;
        let next = found.get(1).map_or(0, |(_, evidence)| evidence.together);
        (evidence.starts_fit() && next * 2 <= evidence.together).then_some((shift, evidence))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::time::{DAY, Stamp};

    const SUMMER: i64 = 1_792_800_000; // 2026-10-24 00:00 in UTC

    /// Programmes that last as long as `lengths` says, in turn, from `start` on.
    fn channel(start: i64, lengths: &[i64], count: u32, title: impl Fn(u32) -> u32) -> Vec<Airing> {
        let mut time = start;
        (0..count)
            .map(|at| {
                let airing = Airing {
                    channel: 0,
                    source: 0,
                    is_clump: false,
                    start: time,
                    stop: None,
                    offset: Some(0),
                    at: 0,
                    length: 0,
                    digest: 0,
                    titles: [title(at), 0],
                };
                time += lengths[at as usize % lengths.len()] * MINUTE;
                airing
            })
            .collect()
    }

    fn moved(airings: &[Airing], seconds: i64) -> Vec<Airing> {
        airings
            .iter()
            .map(|airing| Airing {
                start: airing.start + seconds,
                ..*airing
            })
            .collect()
    }

    fn titles() -> Titles {
        let mut titles = Titles::default();
        for at in 1..500 {
            titles.add(&format!("title{at}x"));
        }
        titles
    }

    fn verdict(this: &[Airing], reference: &[Airing], zones: &[&str]) -> Verdict {
        let zones: Vec<Zone> = zones
            .iter()
            .map(|name| Zone::named(name).unwrap())
            .collect();
        compare(
            this,
            reference,
            &titles(),
            &zones,
            &[Side::This, Side::Reference],
        )
    }

    const LENGTHS: [i64; 7] = [30, 45, 25, 60, 90, 35, 55];

    #[test]
    fn guides_that_agree_are_left_alone() {
        let one = channel(SUMMER, &LENGTHS, 60, |at| at + 1);
        assert!(matches!(
            verdict(&one, &one, &["Europe/Paris"]),
            Verdict::Agree(_)
        ));
        let nearly = moved(&one, 100);
        assert!(matches!(
            verdict(&nearly, &one, &["Europe/Paris"]),
            Verdict::Agree(_)
        ));
        let mut translated = one.clone();
        for airing in &mut translated {
            airing.titles[0] += 200;
        }
        assert!(matches!(
            verdict(&translated, &one, &["Europe/Paris"]),
            Verdict::Agree(_)
        ));
    }

    #[test]
    fn finds_the_difference_and_its_direction() {
        let one = channel(SUMMER, &LENGTHS, 60, |at| at + 1);
        for minutes in [60, -60, 120, 330, -300, 90, 840] {
            let found = verdict(&moved(&one, minutes * MINUTE), &one, &[]);
            let Verdict::Later(seconds, evidence) = found else {
                panic!("{minutes} {found:?}")
            };
            assert_eq!(seconds, minutes * MINUTE);
            assert!(evidence.alike >= 35, "{evidence:?}");
        }
    }

    #[test]
    fn two_good_guides_with_other_programmes_are_not_moved() {
        for seed in 1..40_usize {
            let lengths = |by: usize| -> Vec<i64> {
                (0..13)
                    .map(|at| [25, 30, 30, 45, 60, 60, 90][(at * by + seed) % 7])
                    .collect()
            };
            let one = channel(SUMMER, &lengths(3), 80, |at| at + 1);
            let other = channel(
                SUMMER + [0, 15, 30, 45][seed % 4] * MINUTE,
                &lengths(5),
                80,
                |at| at + 200,
            );
            let found = verdict(&one, &other, &["Europe/Paris", "America/New_York"]);
            assert!(!found.is_wrong(), "{seed} {found:?}");
        }
    }

    #[test]
    fn a_channel_that_repeats_itself_proves_nothing() {
        let hourly = channel(SUMMER, &[60], 80, |_| 1);
        let found = verdict(&moved(&hourly, HOUR), &hourly, &["Europe/Paris"]);
        assert!(!found.is_wrong(), "{found:?}");
        let block = channel(SUMMER, &[30, 45, 45], 80, |at| at % 6 + 1);
        let found = verdict(&moved(&block, HOUR), &block, &["Europe/Paris"]);
        assert!(!found.is_wrong(), "{found:?}");
        let found = verdict(&moved(&block, 2 * HOUR), &block, &["Africa/Johannesburg"]);
        assert!(!found.is_wrong(), "{found:?}");
        let news = channel(SUMMER, &[30], 80, |at| if at % 2 == 0 { 1 } else { at + 1 });
        let found = verdict(&moved(&news, 2 * HOUR), &news, &[]);
        assert!(matches!(
            found,
            Verdict::Later(7200, _) | Verdict::Agree(_) | Verdict::Perhaps(..)
        ));
    }

    #[test]
    fn a_channel_that_mostly_fits_an_hour_off_does_not_agree() {
        // Most titles come twice in a row, half an hour each.
        let double = |every: u32| {
            channel(SUMMER, &[30], 150, move |at| {
                if at / 4 % every == 0 {
                    at + 1
                } else {
                    at / 4 % 40 + 200
                }
            })
        };
        for every in [2, 3, 5, 9] {
            let one = double(every);
            for (shift, zones) in [
                (HOUR, &[][..]),
                (-HOUR, &[]),
                (30 * MINUTE, &["Europe/Paris"]),
            ] {
                let found = verdict(&moved(&one, shift), &one, zones);
                assert!(
                    !matches!(found, Verdict::Agree(_)),
                    "{every} {shift} {found:?}"
                );
            }
            let found = verdict(&one, &one, &["Europe/Paris"]);
            assert!(matches!(found, Verdict::Agree(_)), "{every} {found:?}");
        }
        let same = channel(SUMMER, &[60], 80, |_| 1);
        for other in [moved(&same, HOUR), same.clone()] {
            let found = verdict(&other, &same, &["Europe/Paris"]);
            assert!(matches!(found, Verdict::Repeats(_)), "{found:?}");
        }
    }

    #[test]
    fn a_guide_that_is_only_wrong_in_summer_does_not_agree() {
        let good = channel(SUMMER + 12 * HOUR, &LENGTHS, 150, |at| at + 1);
        let local: Vec<Airing> = good
            .iter()
            .map(|airing| {
                let is_summer = airing.start < SUMMER + DAY + HOUR;
                let clock = airing.start + if is_summer { HOUR } else { 0 };
                Airing {
                    start: clock,
                    offset: None,
                    ..*airing
                }
            })
            .collect();
        let found = verdict(&local, &good, &["Europe/London"]);
        assert!(
            matches!(
                found,
                Verdict::Local {
                    side: Side::This,
                    ..
                }
            ),
            "{found:?}"
        );
        let found = verdict(&local, &good, &[]);
        assert!(
            matches!(found, Verdict::Mixed([(0, _), (HOUR, _)], _)),
            "{found:?}"
        );
    }

    #[test]
    fn no_clock_is_off_by_three_quarters_of_an_hour() {
        let one = channel(SUMMER, &LENGTHS, 60, |at| at + 1);
        for minutes in [45, 435] {
            let found = verdict(&moved(&one, minutes * MINUTE), &one, &[]);
            assert!(matches!(found, Verdict::Perhaps(..)), "{found:?}");
        }
    }

    #[test]
    fn a_channel_on_every_hour_with_other_titles_is_unclear() {
        let one = channel(SUMMER, &[60], 40, |at| at + 1);
        let other = channel(SUMMER, &[60], 40, |at| at + 200);
        assert!(matches!(verdict(&one, &other, &[]), Verdict::Unclear(_)));
    }

    #[test]
    fn other_channels_can_prove_what_few_programmes_cannot() {
        let one = channel(SUMMER, &LENGTHS, 5, |at| at + 1);
        let later = moved(&one, HOUR);
        let proven = Verdict::Later(HOUR, Evidence::default());
        let holds = |this: &[Airing], proven: &Verdict| {
            confirm(this, &one, &titles(), &[], proven).is_some_and(|found| found.is_wrong())
        };
        assert!(holds(&later, &proven));
        assert!(!holds(&one, &proven));
        assert!(!holds(&later[..2], &proven));
        assert!(!holds(
            &later,
            &Verdict::Later(2 * HOUR, Evidence::default())
        ));
        assert!(!holds(&later, &Verdict::Agree(Evidence::default())));
    }

    #[test]
    fn eight_of_ten_is_the_least() {
        let one = channel(SUMMER, &LENGTHS, 50, |at| at + 1);
        let with_others = |every: usize| -> Vec<Airing> {
            let mut other = moved(&one, HOUR);
            for airing in other.iter_mut().step_by(every) {
                airing.start += 7 * MINUTE;
            }
            other
        };
        assert!(verdict(&with_others(6), &one, &[]).is_wrong());
        assert!(!verdict(&with_others(4), &one, &[]).is_wrong());
        let few = moved(&one[..9], HOUR);
        assert!(matches!(verdict(&few, &one, &[]), Verdict::TooFew(_)));
        assert!(matches!(verdict(&[], &one, &[]), Verdict::TooFew(_)));
        assert!(matches!(verdict(&one, &[], &[]), Verdict::TooFew(_)));
    }

    #[test]
    fn a_zone_explains_two_differences_at_once() {
        let good = channel(SUMMER, &LENGTHS, 80, |at| at + 1);
        let zone = Zone::named("Europe/Amsterdam").unwrap();
        // The night of the change starts in the middle of this.
        let local: Vec<Airing> = good
            .iter()
            .map(|airing| {
                let hours = if airing.start < SUMMER + DAY + HOUR {
                    2
                } else {
                    1
                };
                let clock = airing.start + hours * HOUR;
                let stamp = Stamp {
                    clock,
                    offset: None,
                };
                Airing {
                    start: stamp.instant(),
                    offset: None,
                    ..*airing
                }
            })
            .collect();
        let found = verdict(&local, &good, &["America/New_York", "Europe/Amsterdam"]);
        let Verdict::Local {
            side,
            zone: name,
            evidence,
        } = found
        else {
            panic!("{found:?}")
        };
        assert_eq!((side, name), (Side::This, zone.name));
        assert!(
            evidence.alike * 100 >= evidence.compared * 95,
            "{evidence:?}"
        );
        let found = verdict(&good, &local, &["Europe/Amsterdam"]);
        assert!(
            matches!(
                found,
                Verdict::Local {
                    side: Side::Reference,
                    ..
                }
            ),
            "{found:?}"
        );
        let found = verdict(&local, &good, &[]);
        let Verdict::Mixed([(one, _), (two, _)], _) = found else {
            panic!("{found:?}")
        };
        assert_eq!(one + two, 3 * HOUR);
    }

    #[test]
    fn a_few_hours_after_the_change_are_enough_to_see_it() {
        let good = channel(SUMMER + 7 * HOUR, &LENGTHS, 40, |at| at + 1);
        let local: Vec<Airing> = good
            .iter()
            .map(|airing| {
                let hours = if airing.start < SUMMER + DAY + HOUR {
                    2
                } else {
                    1
                };
                Airing {
                    start: airing.start + hours * HOUR,
                    ..*airing
                }
            })
            .collect();
        let found = verdict(&local, &good, &[]);
        assert!(matches!(found, Verdict::Mixed(..)), "{found:?}");
    }

    #[test]
    fn start_times_alone_are_only_a_hint() {
        let one = channel(
            SUMMER,
            &[17, 41, 33, 68, 26, 90, 52, 11, 75, 39, 50],
            70,
            |at| at + 1,
        );
        let mut translated = moved(&one, HOUR);
        for airing in &mut translated {
            airing.titles[0] += 200;
        }
        let found = verdict(&translated, &one, &["Europe/Paris"]);
        assert!(matches!(found, Verdict::Perhaps(HOUR, _)), "{found:?}");
    }
}
