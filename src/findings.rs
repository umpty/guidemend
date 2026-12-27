//! Puts what `check` found into words and into JSON.

use std::collections::BTreeMap;

use serde::Serialize;

use crate::check::{Check, Compared, State};
use crate::collect::Guides;
use crate::compare::{Side, Verdict};
use crate::names::{Match, Why};
use crate::playlist::{Entry, Playlist};
use crate::report::{Table, count, grouped, guide, some};
use crate::rules::Rules;
use crate::text::{name as shown, quote, show};
use crate::time::{MINUTE, day, write_shift};

/// How many lines there are at most about names, unless all are asked for.
const MOST_ROWS: usize = 12;

/// Everything that the words are about.
pub struct Subject<'a> {
    pub guides: &'a Guides,
    pub check: &'a Check,
    pub rules: &'a Rules,
    pub playlist: Option<(&'a str, &'a Playlist)>,
}

#[derive(Debug, Clone, Copy)]
pub struct Style {
    /// Leaves out what is only useful to know.
    pub is_quiet: bool,
    /// Names all channels instead of the first few.
    pub is_verbose: bool,
}

impl Subject<'_> {
    fn id(&self, channel: usize) -> String {
        shown(&self.guides.channels[channel].id)
    }

    fn ids(&self, channels: &[usize]) -> Vec<String> {
        channels.iter().map(|channel| self.id(*channel)).collect()
    }

    fn guide(&self, at: usize) -> String {
        guide(&self.guides.sources[at])
    }
}

pub fn words(subject: &Subject, style: Style) -> String {
    let mut found = Table::new();
    let mut notes = Table::new();
    let Subject { guides, check, .. } = subject;
    if !style.is_quiet {
        for (at, state) in check.states.iter().enumerate() {
            found.row(&subject.guide(at), summary(guides, at, state));
        }
    }
    times(subject, style, &mut found, &mut notes);
    programmes(subject, style, &mut found, &mut notes);
    names(subject, style, &mut found, &mut notes);
    let mut text = found.to_string();
    if !style.is_quiet && !notes.is_empty() {
        if !text.is_empty() {
            text.push('\n');
        }
        text.push_str(&notes.to_string());
    }
    text
}

fn programmes(subject: &Subject, style: Style, found: &mut Table, notes: &mut Table) {
    for (at, state) in subject.check.states.iter().enumerate() {
        let guide = subject.guide(at);
        let list = |channels: &[usize]| some(&subject.ids(channels), style.is_verbose);
        if state.overlaps > 0 {
            let number = count(state.overlaps, "programme");
            let starts = if state.overlaps == 1 {
                "starts"
            } else {
                "start"
            };
            let text = format!(
                "{number} in {guide} {starts} before the one in front ends: {}",
                list(&state.overlapping)
            );
            if subject.rules.trims_overlaps {
                &mut *notes
            } else {
                &mut *found
            }
            .row("overlaps", text);
        }
        if state.reversed > 0 {
            let number = count(state.reversed, "programme");
            let ends = if state.reversed == 1 { "ends" } else { "end" };
            let text = format!(
                "{number} in {guide} {ends} no later than the start: {}",
                list(&state.reversing)
            );
            if subject.rules.adds_stops {
                &mut *notes
            } else {
                &mut *found
            }
            .row("ends", text);
        }
        if state.without_end > 0 {
            let number = count(state.without_end, "programme");
            let has = if state.without_end == 1 {
                "has"
            } else {
                "have"
            };
            notes.row("ends", format!("{number} in {guide} {has} no end"));
        }
        if state.repeated > 0 {
            notes.row(
                "repeats",
                format!(
                    "{} in {guide} more than once",
                    count(state.repeated, "programme")
                ),
            );
        }
        for remark in crate::report::remarks(&subject.guides.sources[at]) {
            notes.row("guides", format!("in {guide} {remark}"));
        }
        if state.gaps > 0 {
            notes.row(
                "gaps",
                format!(
                    "{} of more than 30 minutes in {guide}",
                    count(state.gaps, "gap")
                ),
            );
        }
        for (channels, why) in [
            (&state.undescribed, "programmes and no name"),
            (&state.empty, "a name and no programmes"),
        ] {
            if !channels.is_empty() {
                let (number, has) = (
                    count(channels.len(), "channel"),
                    if channels.len() == 1 { "has" } else { "have" },
                );
                notes.row(
                    "channels",
                    format!("{number} in {guide} {has} {why}: {}", list(channels)),
                );
            }
        }
    }
}

fn summary(guides: &Guides, at: usize, state: &State) -> String {
    let source = &guides.sources[at];
    let (channels, programmes) = (
        count(source.channels, "channel"),
        count(source.programmes, "programme"),
    );
    match (state.first, state.last) {
        (Some(first), Some(last)) => {
            format!("{channels}, {programmes}, {} to {}", day(first), day(last))
        }
        _ => format!("{channels}, {programmes}"),
    }
}

/// Channels with the same verdict about the same guides go on one line.
fn times(subject: &Subject, style: Style, found: &mut Table, notes: &mut Table) {
    let mut lines: BTreeMap<(bool, String), Vec<String>> = BTreeMap::new();
    let mut compared_channels = 0;
    for compared in &subject.check.compared {
        let evidence = compared.verdict.evidence();
        let channel = subject.id(compared.channel);
        let is_wrong = compared.verdict.is_wrong();
        if !matches!(compared.verdict, Verdict::TooFew(_) | Verdict::Repeats(_)) {
            compared_channels += 1;
        }
        let example = format!(
            "{channel} {} of {} programmes",
            evidence.together, evidence.compared
        );
        let line = describe(subject, compared);
        lines.entry((!is_wrong, line)).or_default().push(example);
    }
    for ((is_note, line), examples) in lines {
        let number = count(examples.len(), "channel");
        let text = format!("{number}: {line}: {}", some(&examples, style.is_verbose));
        if is_note { &mut *notes } else { &mut *found }.row("times", text);
    }
    for (at, state) in subject.check.states.iter().enumerate() {
        if !state.without_zone.is_empty() {
            let number = count(state.without_zone.len(), "channel");
            let state_no = if state.without_zone.len() == 1 {
                "states"
            } else {
                "state"
            };
            let list = some(&subject.ids(&state.without_zone), style.is_verbose);
            let guide = subject.guide(at);
            notes.row(
                "times",
                format!("{number} in {guide} {state_no} no zone, which means UTC: {list}"),
            );
        }
    }
    let all = subject.guides.channels.len();
    let text = if subject.guides.sources.len() == 1 {
        "not compared, because that takes a second guide".to_owned()
    } else {
        format!(
            "{} of {} could be compared",
            grouped(compared_channels),
            count(all, "channel")
        )
    };
    notes.row("times", text);
}

fn describe(subject: &Subject, compared: &Compared) -> String {
    let (this, reference) = (
        subject.guide(compared.guide),
        subject.guide(compared.reference),
    );
    match &compared.verdict {
        Verdict::Agree(_) => format!("{this} agrees with {reference}"),
        Verdict::Repeats(_) => format!(
            "{this} repeats itself, so it agrees with {reference} at more than one time and proves nothing"
        ),
        Verdict::Later(seconds, _) => {
            format!(
                "{this} is {} {reference}{}",
                than(*seconds),
                hint(subject, compared)
            )
        }
        Verdict::Local { side, zone, .. } => {
            let (own, other) = match side {
                Side::This => (this, reference),
                Side::Reference => (reference, this),
            };
            format!("{own} has the clock of {zone}, and read that way it agrees with {other}")
        }
        Verdict::Mixed([(one, _), (two, _)], _) => format!(
            "{this} is partly {} and partly {} {reference}, as around a change of the clock{}",
            later(*one),
            than(*two),
            hint(subject, compared)
        ),
        Verdict::Perhaps(seconds, _) => format!("{this} is perhaps {} {reference}", than(*seconds)),
        Verdict::TooFew(_) => {
            format!("{this} has too few programmes at the same time as {reference}")
        }
        Verdict::Unclear(_) => {
            format!("{this} starts programmes at the same times as {reference}, with other titles")
        }
        Verdict::Differ(_) => format!("{this} has other programmes than {reference}"),
    }
}

/// What finds out more about a guide that is probably in local time.
fn hint(subject: &Subject, compared: &Compared) -> String {
    let states = &subject.check.states;
    let sides = [
        (compared.guide, compared.channel),
        (compared.reference, compared.reference_channel),
    ];
    let zoneless = sides
        .iter()
        .find(|(guide, channel)| states[*guide].without_zone.binary_search(channel).is_ok());
    match (zoneless, &compared.verdict) {
        (Some((guide, _)), _) => {
            format!(
                " (--zone with the zone of {} can explain it)",
                subject.guide(*guide)
            )
        }
        (None, Verdict::Mixed(..)) => " (--zone with the right zone can explain it)".to_owned(),
        _ => String::new(),
    }
}

fn later(seconds: i64) -> String {
    if seconds == 0 {
        return "right".to_owned();
    }
    let word = if seconds < 0 { "earlier" } else { "later" };
    format!("{} {word}", &write_shift(seconds)[1..])
}

fn than(seconds: i64) -> String {
    format!("{} than", later(seconds))
}

fn names(subject: &Subject, style: Style, found: &mut Table, notes: &mut Table) {
    let (mut sure, mut unsure) = (Vec::new(), Vec::new());
    for twin in &subject.check.twins {
        let (guide, known) = (subject.guide(twin.guide), subject.id(twin.known));
        let channel = subject.id(twin.channel);
        if twin.is_sure {
            sure.push(format!("{channel} in {guide} is {known}"));
        } else {
            unsure.push(format!(
                "{channel} in {guide} has the name of {known}, and its programmes do not prove that it is the same"
            ));
        }
    }
    let (mut linked, mut without) = (0, Vec::new());
    let entries = subject
        .playlist
        .map_or(&[][..], |(_, playlist)| &playlist.entries);
    for (entry, meant) in entries.iter().zip(&subject.check.entries) {
        let label = quote(entry.label());
        match meant {
            Match::Linked(_) => linked += 1,
            Match::None => without.push(label),
            Match::Suggested(channel, why) => {
                let words = suspicion(entry, &subject.id(*channel), *why);
                let list = if why.is_sure() {
                    &mut sure
                } else {
                    &mut unsure
                };
                list.push(format!("{label} {words}"));
            }
        }
    }
    rows("names", sure, style, found);
    rows("names", unsure, style, notes);
    let Some((list, playlist)) = subject.playlist else {
        return;
    };
    let all = grouped(playlist.entries.len() as u64);
    notes.row(
        list,
        format!("{} of {all} entries have a guide", grouped(linked)),
    );
    if !without.is_empty() {
        notes.row(
            list,
            format!("no guide for {}", some(&without, style.is_verbose)),
        );
    }
    if playlist.nameless > 0 {
        let number = grouped(playlist.nameless as u64);
        let entries = if playlist.nameless == 1 {
            "entry"
        } else {
            "entries"
        };
        notes.row(list, format!("{number} {entries} without a name or tvg-id"));
    }
    let shifted: Vec<String> = playlist
        .entries
        .iter()
        .filter(|entry| entry.shift != 0)
        .map(|entry| format!("{} {}", quote(entry.label()), write_shift(entry.shift)))
        .collect();
    if !shifted.is_empty() {
        notes.row(
            list,
            format!(
                "the player itself moves the times of {}",
                some(&shifted, style.is_verbose)
            ),
        );
    }
}

/// One line for each, or for the first few and how many more there are.
fn rows(name: &str, mut lines: Vec<String>, style: Style, table: &mut Table) {
    let more = lines.len().saturating_sub(MOST_ROWS);
    if more > 1 && !style.is_verbose {
        lines.truncate(MOST_ROWS);
        lines.push(format!(
            "and {} more, which --verbose names",
            grouped(more as u64)
        ));
    }
    for line in lines {
        table.row(name, line);
    }
}

/// Why an entry can be a channel, to follow its name.
pub fn suspicion(entry: &Entry, channel: &str, why: Why) -> String {
    match why {
        Why::Capitals => format!(
            "has the tvg-id {}, which is {channel} in other capitals",
            shown(&entry.id)
        ),
        Why::Name => format!("is {channel}"),
        Why::Several => format!("fits more than one channel, such as {channel}"),
        Why::Later(seconds) => format!("is perhaps {channel}, {}", later(seconds)),
        Why::Country => format!("is perhaps {channel}, whose country is not certain"),
        Why::Sharper => format!("is perhaps {channel}, or a channel of its own"),
        Why::Identifier => format!("is perhaps {channel}, by its identifier alone"),
    }
}

#[derive(Serialize)]
struct JsonGuide {
    guide: String,
    channels: usize,
    programmes: u64,
    first: Option<String>,
    last: Option<String>,
    without_zone: Vec<String>,
    overlaps: u64,
    overlapping: Vec<String>,
    gaps: u64,
    without_end: u64,
    reversed: u64,
    repeated: u64,
}

#[derive(Serialize)]
struct JsonTimes {
    guide: String,
    channel: String,
    reference: String,
    reference_channel: String,
    result: &'static str,
    minutes_later: Option<i64>,
    zone: Option<String>,
    zone_of: Option<String>,
    compared: u32,
    together: u32,
    alike: u32,
}

#[derive(Serialize)]
struct JsonName {
    guide: String,
    channel: String,
    is: String,
    sure: bool,
}

#[derive(Serialize)]
struct JsonEntry {
    entry: String,
    tvg_id: String,
    result: &'static str,
    channels: Vec<String>,
    why: Option<&'static str>,
    minutes_later: Option<i64>,
    player_minutes: i64,
}

#[derive(Serialize)]
pub struct Json {
    findings: usize,
    guides: Vec<JsonGuide>,
    times: Vec<JsonTimes>,
    names: Vec<JsonName>,
    playlist: Option<Vec<JsonEntry>>,
    notes: Vec<String>,
    repairs: Vec<String>,
    missing: Vec<String>,
}

pub fn json(subject: &Subject, repairs: Vec<String>, missing: Vec<String>) -> Json {
    let check = subject.check;
    let names = check.twins.iter().map(|twin| JsonName {
        guide: subject.json_guide(twin.guide),
        channel: subject.json_id(twin.channel),
        is: subject.json_id(twin.known),
        sure: twin.is_sure,
    });
    let playlist = subject.playlist.map(|(_, playlist)| {
        let entries = playlist.entries.iter().zip(&check.entries);
        entries
            .map(|(entry, meant)| subject.json_entry(entry, meant))
            .collect()
    });
    let guides = check.states.iter().enumerate();
    Json {
        findings: check.findings(subject.rules),
        guides: guides
            .map(|(at, state)| subject.json_state(at, state))
            .collect(),
        times: check
            .compared
            .iter()
            .map(|compared| subject.json_times(compared))
            .collect(),
        names: names.collect(),
        playlist,
        notes: subject
            .guides
            .sources
            .iter()
            .flat_map(crate::report::with_guide(crate::report::remarks))
            .collect(),
        repairs,
        missing,
    }
}

impl Subject<'_> {
    fn json_id(&self, channel: usize) -> String {
        show(&self.guides.channels[channel].id)
    }

    fn json_ids(&self, channels: &[usize]) -> Vec<String> {
        channels
            .iter()
            .map(|channel| self.json_id(*channel))
            .collect()
    }

    fn json_guide(&self, at: usize) -> String {
        show(&self.guides.sources[at].name.given)
    }

    fn json_state(&self, at: usize, state: &State) -> JsonGuide {
        let source = &self.guides.sources[at];
        JsonGuide {
            guide: self.json_guide(at),
            channels: source.channels,
            programmes: source.programmes,
            first: state.first.map(day),
            last: state.last.map(day),
            without_zone: self.json_ids(&state.without_zone),
            overlaps: state.overlaps,
            overlapping: self.json_ids(&state.overlapping),
            gaps: state.gaps,
            without_end: state.without_end,
            reversed: state.reversed,
            repeated: state.repeated,
        }
    }

    fn json_times(&self, compared: &Compared) -> JsonTimes {
        let (mut minutes_later, mut zone, mut zone_of) = (None, None, None);
        let result = match &compared.verdict {
            Verdict::Agree(_) => "agrees",
            Verdict::Repeats(_) => "repeats",
            Verdict::Later(seconds, _) => {
                minutes_later = Some(seconds / MINUTE);
                "later"
            }
            Verdict::Local {
                side, zone: name, ..
            } => {
                zone = Some(name.clone());
                zone_of = Some(match side {
                    Side::This => self.json_guide(compared.guide),
                    Side::Reference => self.json_guide(compared.reference),
                });
                "zone"
            }
            Verdict::Mixed(..) => "mixed",
            Verdict::Perhaps(seconds, _) => {
                minutes_later = Some(seconds / MINUTE);
                "perhaps"
            }
            Verdict::TooFew(_) => "too-few",
            Verdict::Unclear(_) => "other-titles",
            Verdict::Differ(_) => "other-programmes",
        };
        let evidence = compared.verdict.evidence();
        JsonTimes {
            guide: self.json_guide(compared.guide),
            channel: self.json_id(compared.channel),
            reference: self.json_guide(compared.reference),
            reference_channel: self.json_id(compared.reference_channel),
            result,
            minutes_later,
            zone,
            zone_of,
            compared: evidence.compared,
            together: evidence.together,
            alike: evidence.alike,
        }
    }

    fn json_entry(&self, entry: &Entry, meant: &Match) -> JsonEntry {
        let (result, channels, why) = match meant {
            Match::Linked(all) => ("linked", self.json_ids(all), None),
            Match::Suggested(channel, why) => {
                let result = if why.is_sure() { "sure" } else { "perhaps" };
                (result, vec![self.json_id(*channel)], Some(*why))
            }
            Match::None => ("none", Vec::new(), None),
        };
        let minutes_later = match why {
            Some(Why::Later(seconds)) => Some(seconds / MINUTE),
            _ => None,
        };
        JsonEntry {
            entry: show(entry.label()),
            tvg_id: show(&entry.id),
            result,
            channels,
            why: why.map(|why| match why {
                Why::Capitals => "capitals",
                Why::Name => "name",
                Why::Several => "several",
                Why::Later(_) => "later",
                Why::Country => "country",
                Why::Sharper => "sharper",
                Why::Identifier => "identifier",
            }),
            minutes_later,
            player_minutes: entry.shift / MINUTE,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::check::{self, Options, Twin};
    use crate::collect::tests::guides;
    use crate::compare::Evidence;
    use crate::playlist;
    use crate::propose::propose;
    use crate::time::HOUR;

    const EVIDENCE: Evidence = Evidence {
        compared: 20,
        together: 18,
        alike: 17,
    };

    fn verdicts() -> Vec<Verdict> {
        let local = |side| Verdict::Local {
            side,
            zone: "Europe/Paris".to_owned(),
            evidence: EVIDENCE,
        };
        vec![
            Verdict::TooFew(EVIDENCE),
            Verdict::Agree(EVIDENCE),
            Verdict::Repeats(EVIDENCE),
            Verdict::Later(HOUR, EVIDENCE),
            local(Side::This),
            local(Side::Reference),
            Verdict::Mixed([(HOUR, 9), (2 * HOUR, 8)], EVIDENCE),
            Verdict::Perhaps(-90 * MINUTE, EVIDENCE),
            Verdict::Unclear(EVIDENCE),
            Verdict::Differ(EVIDENCE),
        ]
    }

    /// What is said and proposed about one channel, when nothing else is known.
    fn told(verdict: Verdict, trusted: Option<usize>) -> (String, String, String) {
        let guides = guides(
            &[
                "<programme start='202612251000 +0000' channel='1'/>",
                "<programme start='202612251000 +0000' channel='1'/>",
            ],
            "",
            false,
        );
        let options = Options {
            zones: &[],
            trusted,
        };
        let rules = Rules::default();
        let mut found = check::check(&guides, &rules, None, &options);
        found.compared[0].verdict = verdict;
        found.twins.push(Twin {
            channel: 0,
            guide: 1,
            known: 0,
            is_sure: false,
        });
        let subject = Subject {
            guides: &guides,
            check: &found,
            rules: &rules,
            playlist: None,
        };
        let style = Style {
            is_quiet: false,
            is_verbose: false,
        };
        let json = serde_json::to_string(&json(&subject, Vec::new(), Vec::new())).unwrap();
        (
            words(&subject, style),
            json,
            propose(&subject, trusted).unwrap(),
        )
    }

    #[test]
    fn every_verdict_has_its_words() {
        let expected = [
            ("too few programmes at the same time", "too-few", None),
            ("b.xml agrees with a.xml", "agrees", None),
            (
                "b.xml repeats itself, so it agrees with a.xml at more",
                "repeats",
                None,
            ),
            (
                "b.xml is 1h later than a.xml",
                "later",
                Some("# shift = \"-1h\""),
            ),
            (
                "b.xml has the clock of Europe/Paris, and read that way it agrees with a.xml",
                "zone",
                Some("# zone = \"Europe/Paris\""),
            ),
            (
                "a.xml has the clock of Europe/Paris, and read that way it agrees with b.xml",
                "zone",
                Some("# source = \"a.xml\""),
            ),
            (
                "partly 1h later and partly 2h later than a.xml",
                "mixed",
                Some("# zone = \"Area/City\""),
            ),
            (
                "b.xml is perhaps 1h30m earlier than a.xml",
                "perhaps",
                Some("# shift = \"+1h30m\""),
            ),
            (
                "with other titles: 1 18 of 20 programmes",
                "other-titles",
                None,
            ),
            (
                "b.xml has other programmes than a.xml",
                "other-programmes",
                None,
            ),
        ];
        for (verdict, (says, result, rule)) in verdicts().into_iter().zip(expected) {
            let (words, json, proposed) = told(verdict, None);
            assert!(words.contains(says), "{says}: {words}");
            assert!(json.contains(&format!("\"result\":\"{result}\"")), "{json}");
            assert_eq!(proposed.contains("[[times]]"), rule.is_some(), "{proposed}");
            assert!(!proposed.contains("\n[[times]]"), "{proposed}");
            assert!(proposed.contains(rule.unwrap_or("")), "{proposed}");
            assert!(proposed.contains("# to = \"1\""), "{proposed}");
        }
    }

    #[test]
    fn trust_makes_a_difference_certain_and_a_guess_not() {
        for (verdict, is_certain) in verdicts().into_iter().zip([
            false, false, false, true, true, true, false, false, false, false,
        ]) {
            let (.., proposed) = told(verdict.clone(), Some(0));
            assert_eq!(
                proposed.contains("\n[[times]]"),
                is_certain,
                "{verdict:?}\n{proposed}"
            );
        }
    }

    #[test]
    fn long_lists_say_how_much_they_leave_out() {
        let channels = (0..30)
            .map(|at| {
                format!("<channel id='{at}.nl'><display-name>Name {at}</display-name></channel>")
            })
            .collect::<Vec<_>>()
            .concat();
        let guides = guides(&[&channels], "", false);
        let list = (0..30)
            .map(|at| format!("#EXTINF:0 tvg-shift=\"1\",NAME-{at}\n"))
            .collect::<Vec<_>>()
            .concat();
        let list = playlist::read("l", list.as_bytes()).unwrap();
        let rules = Rules::default();
        let options = Options {
            zones: &[],
            trusted: None,
        };
        let check = check::check(&guides, &rules, Some(&list), &options);
        let subject = Subject {
            guides: &guides,
            check: &check,
            rules: &rules,
            playlist: Some(("l", &list)),
        };
        let told = |is_verbose| {
            words(
                &subject,
                Style {
                    is_quiet: false,
                    is_verbose,
                },
            )
        };
        assert_eq!(told(false).matches("\" is ").count(), MOST_ROWS);
        assert!(told(false).contains("and 18 more, which --verbose names"));
        assert!(told(false).contains("the player itself moves the times of \"NAME-0\" +1h, "));
        assert_eq!(told(true).matches("\" is ").count(), 30);
        assert_eq!(
            propose(&subject, None)
                .unwrap()
                .matches("\n[[playlist]]")
                .count(),
            30
        );
    }

    #[test]
    fn every_doubt_has_its_reason() {
        let entry = Entry {
            name: "X".to_owned(),
            id: "x.NL".to_owned(),
            other_name: String::new(),
            shift: 0,
        };
        for (why, words) in [
            (Why::Capitals, "has the tvg-id x.NL"),
            (Why::Name, "is X.nl"),
            (Why::Several, "more than one"),
            (Why::Later(HOUR), "X.nl, 1h later"),
            (Why::Country, "country"),
            (Why::Sharper, "of its own"),
            (Why::Identifier, "identifier alone"),
        ] {
            assert!(suspicion(&entry, "X.nl", why).contains(words));
        }
    }
}
