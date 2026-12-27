//! Compares the reading of local times with `zdump`, on every minute around the
//! nights that the clock changes.

use std::collections::BTreeMap;
use std::fmt::Write;
use std::process::Command;

use crate::run::Place;

/// The changes that `zdump` knows, as the last second before each, in seconds since
/// 1970, with the offset before and after.
fn changes(zone: &str, year: &str) -> Vec<(i64, i64, i64)> {
    let output = Command::new("zdump")
        .args(["-v", "-c", "2026,2028", zone])
        .output()
        .unwrap();
    let text = String::from_utf8(output.stdout).unwrap();
    let mut offsets: BTreeMap<i64, i64> = BTreeMap::new();
    for line in text
        .lines()
        .filter(|line| line.contains(&format!(" {year} U")) && line.contains("gmtoff="))
    {
        let words: Vec<&str> = line.split_whitespace().collect();
        let month = "JanFebMarAprMayJunJulAugSepOctNovDec"
            .find(words[2])
            .unwrap()
            / 3
            + 1;
        let day: i64 = words[3].parse().unwrap();
        let time: Vec<i64> = words[4]
            .split(':')
            .map(|part| part.parse().unwrap())
            .collect();
        let before = [0, 31, 59, 90, 120, 151, 181, 212, 243, 273, 304, 334][month - 1];
        // 2027 is no leap year and starts 20,819 days after 1970.
        let days = 20_819 + before + day - 1;
        let instant = days * 86_400 + time[0] * 3600 + time[1] * 60 + time[2];
        let offset = line
            .rsplit_once("gmtoff=")
            .unwrap()
            .1
            .trim()
            .parse()
            .unwrap();
        offsets.insert(instant, offset);
    }
    let all: Vec<(i64, i64)> = offsets.into_iter().collect();
    all.windows(2)
        .filter(|pair| pair[0].1 != pair[1].1 && pair[1].0 - pair[0].0 == 1)
        .map(|pair| (pair[0].0, pair[0].1, pair[1].1))
        .collect()
}

fn write(clock: i64) -> String {
    let (days, time) = (clock.div_euclid(86_400) - 20_819, clock.rem_euclid(86_400));
    let lengths = [31, 28, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];
    let (mut month, mut day) = (0, days);
    while day >= lengths[month] {
        day -= lengths[month];
        month += 1;
    }
    format!(
        "2027{:02}{:02}{:02}{:02}{:02}",
        month + 1,
        day + 1,
        time / 3600,
        time / 60 % 60,
        time % 60
    )
}

#[test]
fn local_times_are_what_zdump_says() {
    for zone in [
        "Europe/Amsterdam",
        "America/New_York",
        "Australia/Lord_Howe",
        "America/St_Johns",
        "Pacific/Auckland",
    ] {
        let changes = changes(zone, "2027");
        assert_eq!(changes.len(), 2, "{zone}");
        for (last, before, after) in changes {
            // Every five minutes from four hours before until four hours after, as
            // the clock on the wall showed them.
            let instants: Vec<i64> = (-48..48).map(|step| last + 1 + step * 300).collect();
            let offset = |instant: i64| if instant <= last { before } else { after };
            let mut inner = String::new();
            for instant in &instants {
                let clock = write(instant + offset(*instant));
                writeln!(inner, "<programme start='{clock}' channel='a'/>").unwrap();
            }
            let rules = format!("[[times]]\nsource = 'a.xml'\nzone = '{zone}'\n");
            let place = Place::new(&[
                ("a.xml", format!("<tv>{inner}</tv>").as_bytes()),
                ("fix.toml", rules.as_bytes()),
            ]);
            let answer = place.run(&["merge", "a.xml", "-r", "fix.toml", "-q"]);
            assert_eq!(answer.code, Some(0), "{}", answer.err);
            let read: Vec<&str> = answer
                .out
                .lines()
                .filter_map(|line| line.split("start=\"").nth(1))
                .map(|rest| rest.split('"').next().unwrap())
                .collect();
            let expected: Vec<String> = instants
                .iter()
                .map(|instant| {
                    let offset = offset(*instant);
                    let sign = if offset < 0 { '-' } else { '+' };
                    let minutes = offset.abs() / 60;
                    format!(
                        "{} {sign}{:02}{:02}",
                        write(instant + offset),
                        minutes / 60,
                        minutes % 60
                    )
                })
                .collect();
            assert_eq!(read, expected, "{zone}");
        }
    }
}

#[test]
fn a_time_that_never_was_moves_with_the_clock() {
    let rules = "[[times]]\nsource = 'a.xml'\nzone = 'Europe/Amsterdam'\n";
    let place = Place::new(&[
        (
            "a.xml",
            b"<tv><programme start='20270328023000' stop='20270328040000' channel='a'/></tv>",
        ),
        ("fix.toml", rules.as_bytes()),
    ]);
    let answer = place.run(&["merge", "a.xml", "-r", "fix.toml"]);
    assert!(
        answer
            .out
            .contains("start=\"20270328033000 +0200\" stop=\"20270328040000 +0200\""),
        "{}",
        answer.out
    );
    assert!(
        answer
            .err
            .contains("1 time moved that the change of the clock skips"),
        "{}",
        answer.err
    );
}
