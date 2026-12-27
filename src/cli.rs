//! The command line: arguments in, output and exit code out.

use std::fmt::Write as _;
use std::io::{self, IsTerminal, Read, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use clap::{Args, CommandFactory, Parser, Subcommand, ValueEnum};
use serde::Serialize;

use crate::collect::{Guides, Keep, collect};
use crate::failure::{Failure, reason};
use crate::findings::{self, Style, Subject};
use crate::merge::{self, Summary, Targets};
use crate::output::Output;
use crate::playlist::{self, Playlist};
use crate::progress::Progress;
use crate::report::{self, Table, count, grouped, some};
use crate::rules::{self, Rules, SourceName};
use crate::text::name as shown;
use crate::time::Zone;
use crate::{check, input, propose, text};

const WRONG_USAGE: u8 = 2;
const NOT_ALL: u8 = 3;
/// Rules and playlists are far smaller than guides.
const MOST_RULES: u64 = 16 * 1024 * 1024;

const HELP: &str = "\
A guide is a file in XMLTV format, also when it is packed with gzip. - is
standard input.

Examples:
  guidemend check first.xml second.xml.gz --list my.m3u
  guidemend propose first.xml second.xml.gz --list my.m3u > fix.toml
  guidemend merge first.xml second.xml.gz --list my.m3u --rules fix.toml \\
    --output guide.xml

Exit codes:
  0  done, and for check: nothing is certainly wrong
  1  check found something that is wrong, or a command failed and wrote nothing
  2  wrong usage, or a fault in the rules
  3  done, but not everything could be read or used. What is missing is named
Stopped by a signal: 128 and its number, 130 for Ctrl-C.";

const CHECK_HELP: &str = "\
Nothing is changed. First comes what is certainly wrong, and after an empty line
what is only useful to know.

A second guide shows whether the times are right. For each channel that both have,
the start times and titles are compared. A difference counts when at least 10
programmes can be compared, 8 of 10 start together once it is taken away, half of
those have the same title, and no other difference fits even half as well. When
three channels are off by the same, that settles the doubts about the others. A
channel that repeats itself and fits at more than one time is reported as that.
Which of the two guides is wrong cannot be seen from all this. --trust names the
right one.

A guide in local time is found when its clock is that of --zone, or without it of
the time zone of this machine.

With --rules the guides are checked as merge would read them.

--json writes one object:
  findings             how many things are certainly wrong
  guides               for each guide: guide, channels, programmes, first, last,
                       without_zone, overlaps, overlapping, gaps, without_end,
                       reversed, repeated
  times                for each channel in two guides: guide, channel, reference,
                       reference_channel, result (agrees, repeats, later, zone,
                       mixed, perhaps, too-few, other-titles or other-programmes),
                       minutes_later, zone, zone_of, compared, together, alike
  names                channels with another identifier in an earlier guide: guide,
                       channel, is, sure
  playlist             for each entry: entry, tvg_id, result (linked, sure, perhaps
                       or none), channels, why, minutes_later, player_minutes
  notes                what is good to know about a guide, in words
  repairs, missing     what merge repairs and what cannot be used, in words";

const PROPOSE_HELP: &str = "\
Writes a rules file for merge, made from what check finds. A rule that is certain
is switched on. One that is not is there behind a #, with the reason: remove the #
when you know that it is right. With --rules only those are written that are not in
that file yet: add them to it.";

const MERGE_HELP: &str = "\
The first guide counts. Where it has nothing for a channel, the next one fills
the hole. Two guides mean the same channel when it has the same identifier.

Only what the rules say is changed in times and names. What makes a file
unreadable is always repaired: raw &, a wrong encoding, tags without an end.
Programmes that are not complete are left out and named, with exit code 3. A guide
without any programme is named with that code too.

--list keeps the channels that a playlist has: those with its tvg-id, or
otherwise with its name. A tvg-shift in the playlist is left to the player.

The rules file is TOML. Every part of it can be left out:

  add-stops = true        # a programme without a real end gets the start of the next
  trim-overlaps = true    # a programme ends when the next one starts

  [[times]]               # how the times of a guide are read
  source = \"first.xml\"    # as on the command line, or only the file name
  channels = [\"One.nl\"]   # all channels when this is left out
  zone = \"Europe/Amsterdam\"  # for times that state no zone
  ignore-offsets = true   # for times that do state one too
  shift = \"-1h\"           # is added after that

  [[rename]]              # a guide has another identifier for a channel
  source = \"second.xml.gz\"
  channel = \"one\"
  to = \"One.nl\"

  [[prefer]]              # another guide counts first for these channels
  source = \"second.xml.gz\"
  channels = [\"One.nl\"]

  [[playlist]]            # an entry, by its name or tvg-id, has this guide
  entry = \"One +1\"
  channel = \"One.nl\"
  shift = \"1h\"

--json writes one object to standard output:
  output               the file, null for --dry-run
  channels, programmes in the merged guide
  guides               for each guide: guide, used, covered, repeated, unlisted.
                       covered had another guide at that time, repeated was there
                       twice, unlisted is not in the playlist
  stops_added, overlaps_trimmed  by the rules
  without_guide        entries of the playlist for which there is none
  notes                what is good to know about a guide, in words
  repairs, missing     what was repaired and what could not be used, in words";

/// Merges TV guides in XMLTV format and repairs their times and channel names
#[derive(Debug, Parser)]
#[command(name = "guidemend", bin_name = "guidemend", version, about, after_help = HELP)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Report what is wrong in guides, and exit with 1 when something is
    #[command(after_help = CHECK_HELP)]
    Check(Check),
    /// Write a rules file with what would repair it
    #[command(after_help = PROPOSE_HELP)]
    Propose(Propose),
    /// Write one guide made of others
    #[command(after_help = MERGE_HELP)]
    Merge(Merge),
    /// Print the completion script for a shell
    Completions { shell: clap_complete::Shell },
    /// Print the manual page of the program or of one command
    Man { command: Option<Page> },
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum Page {
    Check,
    Propose,
    Merge,
}

#[derive(Debug, Args)]
struct Check {
    #[command(flatten)]
    reading: Reading,
    #[command(flatten)]
    comparing: Comparing,
    #[command(flatten)]
    telling: Telling,
}

#[derive(Debug, Args)]
struct Propose {
    #[command(flatten)]
    reading: Reading,
    #[command(flatten)]
    comparing: Comparing,
}

#[derive(Debug, Args)]
struct Comparing {
    /// A time zone whose clock a guide can follow, such as Europe/Amsterdam. Can be
    /// given more than once. By default the one of this machine
    #[arg(long, value_name = "ZONE", value_parser = Zone::named)]
    zone: Vec<Zone>,
    /// The guide whose times are right
    #[arg(long, value_name = "GUIDE")]
    trust: Option<PathBuf>,
}

#[derive(Debug, Args)]
struct Merge {
    #[command(flatten)]
    reading: Reading,
    #[command(flatten)]
    telling: Telling,
    /// Write the guide to this file, packed when its name ends in .gz. By default
    /// it goes to standard output
    #[arg(long, short, value_name = "FILE")]
    output: Option<PathBuf>,
    /// Do everything except writing the file
    #[arg(long, short = 'n')]
    dry_run: bool,
}

#[derive(Debug, Args)]
struct Reading {
    /// Guides to read, the most important one first
    #[arg(value_name = "GUIDE", required = true)]
    guides: Vec<PathBuf>,
    /// A playlist in M3U format with the channels that you have
    #[arg(long, short, value_name = "PLAYLIST")]
    list: Option<PathBuf>,
    /// The file with what was decided about times and names
    #[arg(long, short, value_name = "RULES")]
    rules: Option<PathBuf>,
    /// Refuse a file that is larger than this when it is unpacked
    #[arg(long, value_name = "SIZE", default_value = "2G", value_parser = read_size)]
    max_size: u64,
}

#[derive(Debug, Args)]
struct Telling {
    /// Write the result as JSON
    #[arg(long)]
    json: bool,
    /// Write only errors and what is missing
    #[arg(long, short, conflicts_with = "verbose")]
    quiet: bool,
    /// Name everything that is otherwise only counted
    #[arg(long, short)]
    verbose: bool,
}

fn read_size(text: &str) -> Result<u64, String> {
    let wrong = || format!("{text:?} is not a size such as 500M or 2G");
    let end = text.find(|character: char| !character.is_ascii_digit());
    let (number, unit) = text.split_at(end.unwrap_or(text.len()));
    let unit = match unit.to_ascii_uppercase().as_str() {
        "" => 0,
        "K" => 1,
        "M" => 2,
        "G" => 3,
        "T" => 4,
        _ => return Err(wrong()),
    };
    let number: u64 = number.parse().map_err(|_| wrong())?;
    number
        .checked_mul(1 << (10 * unit))
        .filter(|size| *size > 0)
        .ok_or_else(wrong)
}

pub fn main() -> ExitCode {
    let cli = match Cli::try_parse() {
        Ok(cli) => cli,
        Err(error) => {
            let code = u8::try_from(error.exit_code()).unwrap_or(WRONG_USAGE);
            _ = error.print();
            return ExitCode::from(code);
        }
    };
    watch_signals();
    match run(&cli) {
        Ok(code) => code,
        Err(Failure::Closed) => ExitCode::SUCCESS,
        Err(failure) => {
            complain(&failure.to_string());
            ExitCode::from(if matches!(failure, Failure::Usage(_)) {
                WRONG_USAGE
            } else {
                1
            })
        }
    }
}

fn run(cli: &Cli) -> Result<ExitCode, Failure> {
    match &cli.command {
        Command::Check(check) => run_check(check),
        Command::Propose(propose) => run_propose(propose),
        Command::Merge(merge) => run_merge(merge),
        Command::Completions { shell } => {
            let mut script = Vec::new();
            clap_complete::generate(*shell, &mut Cli::command(), "guidemend", &mut script);
            print(&script)
        }
        Command::Man { command } => {
            let mut page = Vec::new();
            let mut whole = Cli::command();
            whole.build();
            let name = command.map(|page| match page {
                Page::Check => "check",
                Page::Propose => "propose",
                Page::Merge => "merge",
            });
            let about = match name {
                None => whole,
                Some(name) => whole
                    .find_subcommand(name)
                    .cloned()
                    .ok_or_else(|| Failure::Usage(format!("there is no command {name}")))?,
            };
            let made = clap_mangen::Man::new(about).render(&mut page);
            made.map_err(|error| Failure::writing("the output", &error))?;
            print(&page)
        }
    }
}

fn print(text: &[u8]) -> Result<ExitCode, Failure> {
    let mut out = io::stdout().lock();
    let written = out.write_all(text).and_then(|()| out.flush());
    written.map_err(|error| Failure::writing("the output", &error))?;
    Ok(ExitCode::SUCCESS)
}

fn complain(message: &str) {
    _ = writeln!(io::stderr(), "guidemend: {message}");
}

/// Ends the program at once, without the half of a file that it was writing.
#[cfg(unix)]
fn watch_signals() {
    use signal_hook::consts::{SIGHUP, SIGINT, SIGTERM};
    let Ok(mut signals) = signal_hook::iterator::Signals::new([SIGHUP, SIGINT, SIGTERM]) else {
        return;
    };
    std::thread::spawn(move || {
        if let Some(signal) = signals.forever().next() {
            crate::output::stop(128 + signal);
        }
    });
}

#[cfg(not(unix))]
fn watch_signals() {}

/// What the options of every command name, read and checked.
struct Given {
    names: Vec<SourceName>,
    rules: Rules,
    playlist: Option<Playlist>,
}

impl Reading {
    fn given(&self) -> Result<Given, Failure> {
        let inputs = self.guides.iter().chain(&self.list).chain(&self.rules);
        if inputs
            .filter(|path| path.as_path() == Path::new("-"))
            .count()
            > 1
        {
            return Err(Failure::Usage(
                "standard input can be read only once".to_owned(),
            ));
        }
        let mut names: Vec<SourceName> = Vec::new();
        for path in &self.guides {
            let name = SourceName::new(&path.to_string_lossy());
            if names.contains(&name) {
                let name = shown(&name.given);
                return Err(Failure::Usage(format!("{name} is given twice")));
            }
            names.push(name);
        }
        let rules = match &self.rules {
            None => Rules::default(),
            Some(path) => {
                let name = shown(&path.to_string_lossy());
                let mut text = String::new();
                input::open(path, MOST_RULES)?
                    .read_to_string(&mut text)
                    .map_err(|error| {
                        Failure::Failed(format!("{name} cannot be read: {}", reason(&error)))
                    })?;
                rules::read(&text, &names)
                    .map_err(|error| Failure::Usage(format!("{name}: {error}")))?
            }
        };
        if !rules.playlist.is_empty() && self.list.is_none() {
            return Err(Failure::Usage(
                "the rules have [[playlist]], so --list has to name the playlist".to_owned(),
            ));
        }
        let read = |path: &PathBuf| {
            playlist::read(&path.to_string_lossy(), input::open(path, self.max_size)?)
        };
        let playlist = self.list.as_ref().map(read).transpose()?;
        Ok(Given {
            names,
            rules,
            playlist,
        })
    }

    fn collect(&self, given: &Given, keep: Keep) -> Result<Guides, Failure> {
        let progress = Progress::start();
        collect(&given.names, &given.rules, keep, |at| {
            let source = input::open(&self.guides[at], self.max_size)?;
            Ok(progress.watch(&given.names[at].given, source))
        })
    }
}

/// The guides of a comparison, and what was found in them.
struct Examined {
    given: Given,
    guides: Guides,
    check: check::Check,
    trusted: Option<usize>,
}

impl Examined {
    fn new(reading: &Reading, comparing: &Comparing) -> Result<Self, Failure> {
        let given = reading.given()?;
        let find = |trust: &PathBuf| {
            let trust = trust.to_string_lossy();
            let place = rules::find_source(&trust, &given.names).map_err(Failure::Usage)?;
            let absent = || {
                let name = shown(&trust);
                Failure::Usage(format!("--trust: {name} is not among the guides"))
            };
            place.ok_or_else(absent)
        };
        let trusted = comparing.trust.as_ref().map(find).transpose()?;
        let guides = reading.collect(&given, Keep::Titles)?;
        let here = Zone::here();
        let zones = if comparing.zone.is_empty() {
            here.as_slice()
        } else {
            &comparing.zone
        };
        let options = check::Options { zones, trusted };
        let check = check::check(&guides, &given.rules, given.playlist.as_ref(), &options);
        Ok(Self {
            given,
            guides,
            check,
            trusted,
        })
    }

    fn subject<'a>(&'a self, list: Option<&'a str>) -> Subject<'a> {
        Subject {
            guides: &self.guides,
            check: &self.check,
            rules: &self.given.rules,
            playlist: list.zip(self.given.playlist.as_ref()),
        }
    }
}

fn run_check(options: &Check) -> Result<ExitCode, Failure> {
    let (reading, telling) = (&options.reading, &options.telling);
    let examined = Examined::new(reading, &options.comparing)?;
    let list = reading
        .list
        .as_ref()
        .map(|path| shown(&path.to_string_lossy()));
    let subject = examined.subject(list.as_deref());
    let (repairs, missing) = faults(reading, &examined.guides);
    if telling.json {
        _ = print_json(&findings::json(&subject, repairs, missing.clone()))?;
    } else {
        let style = Style {
            is_quiet: telling.quiet,
            is_verbose: telling.verbose,
        };
        let mut text = findings::words(&subject, style);
        if !telling.quiet {
            for repair in &repairs {
                _ = writeln!(text, "merge repairs {repair}");
            }
        }
        _ = print(text.as_bytes())?;
    }
    for missing in &missing {
        complain(missing);
    }
    Ok(if !missing.is_empty() {
        ExitCode::from(NOT_ALL)
    } else if examined.check.findings(&examined.given.rules) > 0 {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    })
}

fn run_propose(options: &Propose) -> Result<ExitCode, Failure> {
    let reading = &options.reading;
    let examined = Examined::new(reading, &options.comparing)?;
    let subject = examined.subject(reading.list.as_ref().map(|_| "the playlist"));
    _ = print(propose::propose(&subject, examined.trusted)?.as_bytes())?;
    let (_, missing) = faults(reading, &examined.guides);
    for missing in &missing {
        complain(missing);
    }
    Ok(if missing.is_empty() {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(NOT_ALL)
    })
}

#[derive(Serialize)]
struct Merged<'a> {
    output: Option<String>,
    #[serde(flatten)]
    summary: &'a Summary,
    without_guide: Vec<String>,
    notes: Vec<String>,
    repairs: Vec<String>,
    missing: Vec<String>,
}

fn run_merge(merge: &Merge) -> Result<ExitCode, Failure> {
    let reading = &merge.reading;
    let is_file = merge
        .output
        .as_deref()
        .is_some_and(|path| path != Path::new("-"));
    if merge.telling.json && !is_file && !merge.dry_run {
        let message = "--json goes to standard output, so --output has to name a file";
        return Err(Failure::Usage(message.to_owned()));
    }
    if !is_file && !merge.dry_run && io::stdout().is_terminal() {
        let message = "a guide is not for a screen. --output names the file to write";
        return Err(Failure::Usage(message.to_owned()));
    }
    for (option, path) in [("--list", &reading.list), ("--rules", &reading.rules)] {
        if path
            .as_deref()
            .zip(merge.output.as_deref())
            .is_some_and(|(one, other)| are_one(one, other))
        {
            return Err(Failure::Usage(format!(
                "--output would replace the file of {option}"
            )));
        }
    }
    let given = reading.given()?;
    let output = Output::open(merge.output.as_deref())?;
    let mut guides = reading.collect(&given, Keep::Text(output.directory()))?;
    let mut targets = merge::targets(&guides, &given.rules, given.playlist.as_ref())?;
    let selection = merge::select(&guides, &given.rules, &targets.all);
    let is_empty = selection.of_channel.iter().all(Vec::is_empty);
    if is_empty {
        let what = if guides.airings.is_empty() {
            "none of the guides has a programme that can be used"
        } else {
            "none of the guides has a programme for a channel of the playlist"
        };
        guides.unused.append(&mut targets.unused);
        for missing in faults(reading, &guides).1 {
            complain(&missing);
        }
        return Err(Failure::Failed(format!("{what}, so nothing was written")));
    }
    let mut fill = |out: &mut dyn Write, name: &str| {
        merge::write(
            &mut guides,
            &selection,
            &targets.all,
            &given.rules,
            out,
            name,
        )
    };
    let summary = if merge.dry_run {
        fill(&mut io::sink(), output.name())?
    } else {
        output.write(fill)?
    };
    guides.unused.append(&mut targets.unused);
    report_merge(merge, &given, &guides, &targets, &summary)
}

fn are_one(one: &Path, other: &Path) -> bool {
    let real = |path: &Path| path.canonicalize().ok();
    one != Path::new("-") && (one == other || real(one).is_some_and(|one| real(other) == Some(one)))
}

fn report_merge(
    merge: &Merge,
    given: &Given,
    guides: &Guides,
    targets: &Targets,
    summary: &Summary,
) -> Result<ExitCode, Failure> {
    let reading = &merge.reading;
    let (repairs, missing) = faults(reading, guides);
    let output = merge.output.as_ref().filter(|_| !merge.dry_run);
    let output = output.map(|path| path.to_string_lossy());
    if merge.telling.json {
        let merged = Merged {
            output: output.as_deref().map(text::show),
            summary,
            without_guide: targets
                .without
                .iter()
                .map(|name| text::show(name))
                .collect(),
            notes: guides
                .sources
                .iter()
                .flat_map(report::with_guide(report::remarks))
                .collect(),
            repairs,
            missing: missing.clone(),
        };
        _ = print_json(&merged)?;
    } else if !merge.telling.quiet {
        let mut table = Table::new();
        let name = match output {
            Some(name) => shown(&name),
            None if merge.dry_run => "not written".to_owned(),
            None => "written".to_owned(),
        };
        let channels = count(summary.channels, "channel");
        table.row(
            &name,
            format!("{channels}, {}", count(summary.programmes, "programme")),
        );
        for taken in &summary.guides {
            table.row(&taken.guide, words_of(taken));
        }
        for source in &guides.sources {
            for remark in report::remarks(source) {
                table.row(&report::guide(source), remark);
            }
        }
        if let (Some(path), Some(list)) = (&reading.list, &given.playlist) {
            let name = shown(&path.to_string_lossy());
            describe_playlist(&mut table, &name, list, targets, merge.telling.verbose);
        }
        if summary.stops_added > 0 {
            table.row(
                "rules",
                format!("{} added", count(summary.stops_added, "end")),
            );
        }
        if summary.overlaps_trimmed > 0 {
            let trimmed = count(summary.overlaps_trimmed, "programme");
            table.row(
                "rules",
                format!("{trimmed} trimmed to the start of the next"),
            );
        }
        let mut text = table.to_string();
        for repair in &repairs {
            _ = writeln!(text, "repaired {repair}");
        }
        _ = io::stderr().write_all(text.as_bytes());
    }
    for missing in &missing {
        complain(missing);
    }
    Ok(if missing.is_empty() {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(NOT_ALL)
    })
}

/// What was repaired in the guides, and what of them and of the rules is not used.
fn faults(reading: &Reading, guides: &Guides) -> (Vec<String>, Vec<String>) {
    let mut repairs = Vec::new();
    let mut missing = Vec::new();
    for source in &guides.sources {
        let name = report::guide(source);
        let with_name = |words: String| format!("{name}: {words}");
        repairs.extend(report::repairs(source).into_iter().map(with_name));
        missing.extend(report::losses(source).into_iter().map(with_name));
    }
    let rules = reading
        .rules
        .as_ref()
        .map(|path| shown(&path.to_string_lossy()));
    for unused in &guides.unused {
        missing.push(format!(
            "{}: {unused}",
            rules.as_deref().unwrap_or_default()
        ));
    }
    (repairs, missing)
}

fn print_json(value: &impl Serialize) -> Result<ExitCode, Failure> {
    let mut json = serde_json::to_vec(value).map_err(|error| Failure::Failed(error.to_string()))?;
    json.push(b'\n');
    print(&json)
}

fn describe_playlist(
    table: &mut Table,
    name: &str,
    list: &Playlist,
    targets: &Targets,
    is_verbose: bool,
) {
    let (linked, all) = (
        grouped(targets.linked as u64),
        grouped(list.entries.len() as u64),
    );
    table.row(name, format!("{linked} of {all} entries have a guide"));
    if !targets.without.is_empty() {
        let without: Vec<String> = targets
            .without
            .iter()
            .map(|name| text::quote(name))
            .collect();
        table.row(name, format!("no guide for {}", some(&without, is_verbose)));
    }
    if list.nameless > 0 {
        let entries = if list.nameless == 1 {
            "entry"
        } else {
            "entries"
        };
        let nameless = grouped(list.nameless as u64);
        table.row(
            name,
            format!("{nameless} {entries} without a name or tvg-id"),
        );
    }
}

fn words_of(used: &merge::Taken) -> String {
    let mut words = format!("{} used", count(used.used, "programme"));
    for (number, why) in [
        (used.covered, "at a time that another guide has"),
        (used.repeated, "in it twice"),
        (used.unlisted, "of channels that are not in the list"),
    ] {
        if number > 0 {
            _ = write!(words, ", {} {why}", grouped(number));
        }
    }
    words
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_definition_holds() {
        Cli::command().debug_assert();
    }

    #[test]
    fn reads_sizes() {
        for (text, size) in [
            ("7", 7),
            ("2k", 2048),
            ("3M", 3 << 20),
            ("2G", 2 << 30),
            ("1T", 1 << 40),
        ] {
            assert_eq!(read_size(text), Ok(size));
        }
        for text in ["", "G", "0", "-1", "1.5G", "2GB", "99999999999T"] {
            assert!(read_size(text).is_err(), "{text}");
        }
    }
}
