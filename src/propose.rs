//! Writes a rules file from what `check` found. What is certain is a rule, and what
//! is not is there behind a `#`, with the reason.

use std::collections::{BTreeMap, HashMap};
use std::fmt::Write as _;

use crate::check::Compared;
use crate::compare::{Side, Verdict};
use crate::failure::Failure;
use crate::findings::{Subject, suspicion};
use crate::names::{Match, Why};
use crate::playlist::Entry;
use crate::report::grouped;
use crate::text::{holds_secret, is_visible, name as shown, quote};
use crate::time::write_shift;

/// One table of the rules file.
struct Proposal {
    is_sure: bool,
    comments: Vec<String>,
    lines: Vec<String>,
}

impl Proposal {
    fn write(&self, out: &mut String) {
        out.push('\n');
        for comment in &self.comments {
            _ = writeln!(out, "# {comment}");
        }
        if self.lines.iter().any(|line| holds_secret(line)) {
            out.push_str(
                "# This holds an address or a password. Think of that before you share the file.\n",
            );
        }
        let mark = if self.is_sure { "" } else { "# " };
        for line in &self.lines {
            _ = writeln!(out, "{mark}{line}");
        }
    }
}

/// The rules file. `trusted` is the guide whose times are right.
pub fn propose(subject: &Subject, trusted: Option<usize>) -> Result<String, Failure> {
    let names: Vec<String> = subject
        .guides
        .sources
        .iter()
        .map(|source| {
            let file = &source.name.file;
            let alike = subject.guides.sources.iter().filter(|other| other.name.file == *file);
            let name = if alike.count() == 1 { file } else { &source.name.given };
            if holds_secret(name) {
                return Err(Failure::Usage(format!(
                    "the name {} holds a password, and the rules would show it. Give the file another name",
                    shown(name)
                )));
            }
            Ok(name.clone())
        })
        .collect::<Result<_, _>>()?;
    let writer = Writer {
        subject,
        names,
        trusted,
    };
    let mut proposals = writer.times();
    proposals.extend(writer.renames());
    proposals.extend(writer.entries());
    let mut out = String::from(
        "# Rules for guidemend merge --rules. Remove the # in front of a rule that is right.\n",
    );
    writer.switches(&mut out);
    let mut has_rule = false;
    for proposal in &proposals {
        has_rule |= proposal.is_sure;
        proposal.write(&mut out);
    }
    if proposals.is_empty() {
        out.push_str("\n# Nothing else to decide.\n");
    } else if !has_rule {
        out.push_str("\n# None of these is certain, so none is switched on.\n");
    }
    Ok(out)
}

struct Writer<'a> {
    subject: &'a Subject<'a>,
    names: Vec<String>,
    trusted: Option<usize>,
}

/// What the rule for the times of a channel says, to put equal ones together.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct Fix {
    guide: usize,
    is_unsure: bool,
    zone: Option<String>,
    ignores_offsets: bool,
    shift: i64,
    reason: String,
}

struct Blamed {
    guide: usize,
    is_zoneless: bool,
}

impl Writer<'_> {
    fn switches(&self, out: &mut String) {
        let states = &self.subject.check.states;
        let rules = self.subject.rules;
        if !rules.adds_stops
            && states
                .iter()
                .any(|state| state.without_end + state.reversed > 0)
        {
            out.push_str("\n# Some programmes have no end, or one that is no later than the start. They get the start of the next one.\nadd-stops = true\n");
        }
        if !rules.trims_overlaps && states.iter().any(|state| state.overlaps > 0) {
            out.push_str(
                "\n# Some programmes overlap. This ends each when the next one starts.\n# trim-overlaps = true\n",
            );
        }
    }

    /// The name of a channel in the guide itself, which is what rules use.
    fn original(&self, guide: usize, channel: usize) -> &str {
        let id = self.subject.guides.channels[channel].id.as_str();
        let renamed = self
            .subject
            .rules
            .rename
            .iter()
            .find(|rename| rename.source == guide && rename.to == id);
        renamed.map_or(id, |rename| &rename.channel)
    }

    fn times(&self) -> Vec<Proposal> {
        let mut fixes: BTreeMap<Fix, Vec<(String, String)>> = BTreeMap::new();
        let mut known = Vec::new();
        for compared in &self.subject.check.compared {
            let Some(fix) = self.fix(compared) else {
                continue;
            };
            let channel = if fix.guide == compared.guide {
                compared.channel
            } else {
                compared.reference_channel
            };
            let channel = self.original(fix.guide, channel).to_owned();
            let evidence = compared.verdict.evidence();
            let proof = format!(
                "{} of {} programmes start together, {} with the same title",
                evidence.together, evidence.compared, evidence.alike
            );
            if self.subject.rules.times_of(fix.guide, &channel).is_some() {
                known.push(format!(
                    "{} in {}: {}",
                    shown(&channel),
                    shown(&self.names[fix.guide]),
                    fix.reason
                ));
                continue;
            }
            fixes.entry(fix).or_default().push((channel, proof));
        }
        let mut proposals: Vec<Proposal> = fixes
            .into_iter()
            .map(|(fix, channels)| {
                let mut comments = vec![format!("{}:", fix.reason)];
                comments.extend(
                    channels
                        .iter()
                        .map(|(channel, proof)| format!("  {}: {proof}", shown(channel))),
                );
                comments.extend(self.others(&fix));
                let ids: Vec<String> = channels.iter().map(|(channel, _)| toml(channel)).collect();
                let mut lines = vec![
                    "[[times]]".to_owned(),
                    format!("source = {}", toml(&self.names[fix.guide])),
                    format!("channels = [{}]", ids.join(", ")),
                ];
                if let Some(zone) = &fix.zone {
                    lines.push(format!("zone = {}", toml(zone)));
                }
                if fix.ignores_offsets {
                    lines.push("ignore-offsets = true".to_owned());
                }
                if fix.shift != 0 {
                    lines.push(format!("shift = {}", toml(&write_shift(fix.shift))));
                }
                Proposal {
                    is_sure: !fix.is_unsure,
                    comments,
                    lines,
                }
            })
            .collect();
        if !known.is_empty() {
            known.insert(0, "Still not right with the rule that is there:".to_owned());
            proposals.push(Proposal {
                is_sure: true,
                comments: known,
                lines: Vec::new(),
            });
        }
        proposals
    }

    /// The guide that is more likely wrong: the one that states no zone when the other
    /// one does, and otherwise the one that is not the reference.
    fn blamed(&self, compared: &Compared) -> Blamed {
        let states = &self.subject.check.states;
        let is_zoneless = |guide: usize, channel: usize| {
            states[guide].without_zone.binary_search(&channel).is_ok()
        };
        let this = is_zoneless(compared.guide, compared.channel);
        let reference = is_zoneless(compared.reference, compared.reference_channel);
        let is_trusted = self.trusted == Some(compared.reference);
        if reference && !this && !is_trusted {
            return Blamed {
                guide: compared.reference,
                is_zoneless: true,
            };
        }
        Blamed {
            guide: compared.guide,
            is_zoneless: this && !reference,
        }
    }

    fn doubt(&self, compared: &Compared, seconds: i64) -> Fix {
        let name = |guide: usize| shown(&self.names[guide]);
        Fix {
            guide: compared.guide,
            is_unsure: true,
            zone: None,
            ignores_offsets: false,
            shift: -seconds,
            reason: format!(
                "{} differs perhaps from {} by {}, but nothing proves it",
                name(compared.guide),
                name(compared.reference),
                write_shift(seconds)
            ),
        }
    }

    fn fix(&self, compared: &Compared) -> Option<Fix> {
        let (this, reference) = (
            shown(&self.names[compared.guide]),
            shown(&self.names[compared.reference]),
        );
        let is_trusted = self.trusted == Some(compared.reference);
        let which = "Nothing says which of the two is right. --trust names it";
        match &compared.verdict {
            Verdict::Local { side, zone, .. } => {
                let (guide, channel, own, other) = match side {
                    Side::This => (compared.guide, compared.channel, &this, &reference),
                    Side::Reference => (
                        compared.reference,
                        compared.reference_channel,
                        &reference,
                        &this,
                    ),
                };
                let states_offset = self.subject.check.states[guide]
                    .without_zone
                    .binary_search(&channel)
                    .is_err();
                let is_unsure = states_offset && !is_trusted;
                let mut reason = format!(
                    "{own} has the clock of {zone}, and read that way it agrees with {other}"
                );
                if states_offset {
                    reason.push_str(", although it states another offset");
                }
                if is_unsure {
                    reason = format!("{reason}. {which}");
                }
                Some(Fix {
                    guide,
                    is_unsure,
                    zone: Some(zone.clone()),
                    ignores_offsets: states_offset,
                    shift: 0,
                    reason,
                })
            }
            Verdict::Later(seconds, _) => {
                let blamed = self.blamed(compared);
                let mut reason = format!(
                    "{this} differs from {reference} by {}",
                    write_shift(*seconds)
                );
                if blamed.is_zoneless {
                    let guide = shown(&self.names[blamed.guide]);
                    _ = write!(
                        reason,
                        ". {guide} states no zone, so it is probably local time. \
                         Run this again with --zone and its zone"
                    );
                } else if !is_trusted {
                    _ = write!(reason, ". {which}");
                }
                Some(Fix {
                    guide: blamed.guide,
                    is_unsure: !is_trusted || blamed.is_zoneless,
                    zone: None,
                    ignores_offsets: false,
                    shift: if blamed.guide == compared.guide {
                        -seconds
                    } else {
                        *seconds
                    },
                    reason,
                })
            }
            Verdict::Perhaps(seconds, _) => Some(self.doubt(compared, *seconds)),
            Verdict::Mixed([(one, _), (two, _)], _) => {
                let blamed = self.blamed(compared);
                let guide = shown(&self.names[blamed.guide]);
                Some(Fix {
                    guide: blamed.guide,
                    is_unsure: true,
                    zone: Some("Area/City".to_owned()),
                    ignores_offsets: !blamed.is_zoneless,
                    shift: 0,
                    reason: format!(
                        "{this} differs from {reference} by {} and by {}, as around a change of the \
                         clock. {guide} is probably in local time. Run this again with --zone and its zone",
                        write_shift(*one),
                        write_shift(*two)
                    ),
                })
            }
            Verdict::Repeats(_)
            | Verdict::Agree(_)
            | Verdict::TooFew(_)
            | Verdict::Unclear(_)
            | Verdict::Differ(_) => None,
        }
    }

    /// Says how many channels of a guide that is off could not be compared. They are
    /// probably off too, and nothing proves it.
    fn others(&self, fix: &Fix) -> Option<String> {
        let (guides, check) = (self.subject.guides, self.subject.check);
        let having = guides.sources[fix.guide].channels - check.states[fix.guide].empty.len();
        let is_settled = |compared: &&Compared| {
            let is_clear = matches!(compared.verdict, Verdict::Agree(_) | Verdict::Differ(_));
            [compared.guide, compared.reference].contains(&fix.guide)
                && (is_clear || compared.verdict.is_wrong())
        };
        let settled = check.compared.iter().filter(is_settled).count();
        let others = having.checked_sub(settled).filter(|others| *others > 0)?;
        (!fix.is_unsure).then(|| {
            format!(
                "{} more {} could not be compared. Without the line with channels this counts \
                 for every channel of the guide.",
                grouped(others as u64),
                if others == 1 { "channel" } else { "channels" }
            )
        })
    }

    fn renames(&self) -> Vec<Proposal> {
        let table = |twin: &crate::check::Twin| {
            let known = &self.subject.guides.channels[twin.known].id;
            let comments = if twin.is_sure {
                Vec::new()
            } else {
                vec![format!(
                    "This has the name of {}, and its programmes do not prove that it is the same:",
                    shown(known)
                )]
            };
            Proposal {
                is_sure: twin.is_sure,
                comments,
                lines: vec![
                    "[[rename]]".to_owned(),
                    format!("source = {}", toml(&self.names[twin.guide])),
                    format!(
                        "channel = {}",
                        toml(self.original(twin.guide, twin.channel))
                    ),
                    format!("to = {}", toml(known)),
                ],
            }
        };
        self.subject.check.twins.iter().map(table).collect()
    }

    fn id(&self, channel: usize) -> &str {
        &self.subject.guides.channels[channel].id
    }

    fn entries(&self) -> Vec<Proposal> {
        let Some((_, playlist)) = self.subject.playlist else {
            return Vec::new();
        };
        let mut keys: HashMap<&str, usize> = HashMap::new();
        for entry in &playlist.entries {
            for key in [&entry.name, &entry.id] {
                *keys.entry(key).or_default() += 1;
            }
            if entry.name == entry.id {
                *keys.entry(&entry.id).or_default() -= 1;
            }
        }
        // The name when only this entry has it, because it is what a person knows.
        let key = |entry: &Entry| -> Option<String> {
            let names = [&entry.name, &entry.id]
                .into_iter()
                .filter(|key| !key.is_empty());
            names
                .into_iter()
                .find(|key| keys[key.as_str()] == 1)
                .cloned()
        };
        let sure = self.subject.check.twins.iter().filter(|twin| twin.is_sure);
        let renamed: HashMap<usize, usize> = sure.map(|twin| (twin.channel, twin.known)).collect();
        let mut proposals = Vec::new();
        for (entry, meant) in playlist.entries.iter().zip(&self.subject.check.entries) {
            let (channel, why) = match meant {
                Match::Suggested(channel, why) => (*channel, Some(*why)),
                // A rename above takes away the identifier that this entry has.
                Match::Linked(all) => match all[..] {
                    [channel] if renamed.contains_key(&channel) && self.id(channel) == entry.id => {
                        (channel, None)
                    }
                    _ => continue,
                },
                Match::None => continue,
            };
            let id = self.id(*renamed.get(&channel).unwrap_or(&channel));
            let mut comments = Vec::new();
            if let Some(why) = why.filter(|why| !why.is_sure()) {
                comments.push(format!(
                    "{} {}:",
                    quote(entry.label()),
                    suspicion(entry, &shown(id), why)
                ));
            }
            let unique = key(entry);
            if unique.is_none() {
                comments.push(format!(
                    "More than one entry is called {}, and all of them get this:",
                    quote(entry.label())
                ));
            }
            let mut lines = vec![
                "[[playlist]]".to_owned(),
                format!(
                    "entry = {}",
                    toml(unique.as_deref().unwrap_or(entry.label()))
                ),
                format!("channel = {}", toml(id)),
            ];
            if let Some(Why::Later(seconds)) = why {
                if entry.shift == seconds {
                    comments.push(
                        "The player moves the times of this entry by itself, so there is no shift."
                            .to_owned(),
                    );
                } else {
                    lines.push(format!("shift = {}", toml(&write_shift(seconds))));
                }
            }
            let is_sure = why.is_none_or(Why::is_sure) && unique.is_some();
            proposals.push(Proposal {
                is_sure,
                comments,
                lines,
            });
        }
        proposals
    }
}

fn toml(text: &str) -> String {
    let mut out = String::from("\"");
    for character in text.chars() {
        match character {
            '"' | '\\' => {
                out.push('\\');
                out.push(character);
            }
            _ if !is_visible(character) => {
                _ = write!(out, "\\U{:08X}", u32::from(character));
            }
            _ => out.push(character),
        }
    }
    out.push('"');
    out
}
