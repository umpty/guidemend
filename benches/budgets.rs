//! Measures the budgets of `docs/brief.md` and fails when one is exceeded.
//!
//! Uses two guides of 200 MB in `target/budgets`, which are made on the first run.
#![forbid(unsafe_code)]

use std::fs::{self, File};
use std::io::{self, BufWriter, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};
use std::time::{Duration, Instant};

const BINARY: &str = env!("CARGO_BIN_EXE_guidemend");
const CHANNELS: usize = 500;
const DAYS: usize = 14;
const STARTS: usize = 200;
const ROUNDS: usize = 5;
const MAX_START: Duration = Duration::from_millis(50);
const MAX_TIME: Duration = Duration::from_secs(10);
const MAX_MERGE_MIB: u64 = 100;
const MAX_CHECK_MIB: u64 = 150;

fn main() -> ExitCode {
    match measure() {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) | Err(_) => ExitCode::FAILURE,
    }
}

/// Returns whether every budget is met.
fn measure() -> io::Result<bool> {
    let mut out = io::stdout().lock();
    let directory = Path::new(env!("CARGO_MANIFEST_DIR")).join("target/budgets");
    fs::create_dir_all(&directory)?;
    let (one, other) = (
        guide(&directory, "one.xml", 0)?,
        guide(&directory, "other.xml", 60)?,
    );
    let merged = directory.join("merged.xml").display().to_string();
    let megabytes = fs::metadata(&one)?.len() / 1_000_000;

    let mut starts: Vec<Duration> = (0..STARTS).map(|_| time(&["--version"])).collect();
    starts.sort();
    let start = starts[STARTS * 99 / 100];
    writeln!(
        out,
        "start, 99th percentile: {start:?}, median: {:?}",
        starts[STARTS / 2]
    )?;
    let mut is_within = start < MAX_START;
    for (name, arguments) in [
        ("merge of one", &["merge", "-q", &one, "-o", &merged][..]),
        (
            "merge of two",
            &["merge", "-q", &one, &other, "-o", &merged],
        ),
        ("check of two", &["check", "-q", &one, &other]),
    ] {
        let mut times: Vec<Duration> = (0..ROUNDS).map(|_| time(arguments)).collect();
        times.sort();
        let (median, slowest) = (times[ROUNDS / 2], times[ROUNDS - 1]);
        let resident = resident_mib(arguments);
        let limit = if name.starts_with("merge") {
            MAX_MERGE_MIB
        } else {
            MAX_CHECK_MIB
        };
        writeln!(
            out,
            "{name}, {megabytes} MB each: median {median:.2?}, slowest {slowest:.2?}, memory {resident:?} MiB"
        )?;
        is_within &= resident.is_some_and(|mib| mib < limit);
        is_within &= !name.ends_with("one") || median < MAX_TIME;
    }
    writeln!(
        out,
        "{}",
        if is_within {
            "within budget"
        } else {
            "OVER BUDGET"
        }
    )?;
    Ok(is_within)
}

fn time(arguments: &[&str]) -> Duration {
    let mut command = Command::new(BINARY);
    command
        .args(arguments)
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let start = Instant::now();
    let status = command.status().expect("the program starts");
    assert!(status.code().is_some_and(|code| code < 2), "{arguments:?}");
    start.elapsed()
}

/// Asks the `time` of the system, which reports bytes on macOS and KiB on Linux.
fn resident_mib(arguments: &[&str]) -> Option<u64> {
    let (option, label, unit) = if cfg!(target_os = "macos") {
        ("-l", "maximum resident set size", 1024 * 1024)
    } else {
        ("-v", "Maximum resident set size", 1024)
    };
    let mut command = Command::new("/usr/bin/time");
    let output = command
        .arg(option)
        .arg(BINARY)
        .args(arguments)
        .output()
        .ok()?;
    let report = String::from_utf8(output.stderr).ok()?;
    let line = report.lines().find(|line| line.contains(label))?;
    let number = line
        .split_whitespace()
        .find_map(|word| word.parse::<u64>().ok())?;
    Some(number / unit)
}

/// A guide with programmes of 20 to 60 minutes, that start `later` minutes later.
fn guide(directory: &Path, name: &str, later: usize) -> io::Result<String> {
    let path: PathBuf = directory.join(name);
    let shown = path.display().to_string();
    if path.exists() {
        return Ok(shown);
    }
    let unfinished = directory.join("unfinished");
    let mut out = BufWriter::new(File::create(&unfinished)?);
    writeln!(out, "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<tv>")?;
    for channel in 0..CHANNELS {
        writeln!(
            out,
            "  <channel id=\"c{channel}.example\">\n    <display-name>Channel {channel}</display-name>\n  </channel>"
        )?;
    }
    let clock = |minute: usize| {
        let (day, hour) = (minute / 1440 + 1, minute / 60 % 24);
        format!("202612{day:02}{hour:02}{:02}00 +0000", minute % 60)
    };
    let text =
        "A family finds out what the neighbours have been keeping in the old mill. ".repeat(8);
    for channel in 0..CHANNELS {
        let (mut minute, mut at) = (channel % 7 * 5 + later, 0);
        while minute < DAYS * 1440 {
            let length = [20, 35, 25, 50, 40, 60, 30][(channel + at * at) % 7];
            writeln!(
                out,
                "  <programme start=\"{}\" stop=\"{}\" channel=\"c{channel}.example\">\n    \
                 <title lang=\"en\">Programme {channel} {at}</title>\n    <desc lang=\"en\">{text}</desc>\n    \
                 <category lang=\"en\">series</category>\n  </programme>",
                clock(minute),
                clock(minute + length)
            )?;
            minute += length;
            at += 1;
        }
    }
    writeln!(out, "</tv>")?;
    out.flush()?;
    fs::rename(unfinished, path)?;
    Ok(shown)
}
