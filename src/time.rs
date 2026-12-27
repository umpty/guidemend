//! Times as guides write them, and the zones and shifts that put them right.

use std::fmt;

use jiff::civil::DateTime;
use jiff::tz::{AmbiguousOffset, TimeZone};

pub const MINUTE: i64 = 60;
pub const HOUR: i64 = 60 * MINUTE;
pub const DAY: i64 = 24 * HOUR;
const YEARS: std::ops::RangeInclusive<i64> = 1950..=2199;
const MOST_SHIFT: i64 = 2 * DAY;
/// Programmes that start this long after each other are taken to follow each other.
const SAME_NIGHT: i64 = 12 * HOUR;

/// A time as a guide states it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Stamp {
    /// What the clock shows, in seconds since 1970 on that same clock.
    pub clock: i64,
    /// Seconds ahead of UTC, or none when the guide does not say.
    pub offset: Option<i32>,
}

impl Stamp {
    /// Seconds since 1970 in UTC, which is also what a time without a zone is in.
    pub fn instant(self) -> i64 {
        self.clock - i64::from(self.offset.unwrap_or(0))
    }

    #[must_use]
    pub fn shifted(self, seconds: i64) -> Self {
        let clock = self.clock + seconds;
        Self { clock, ..self }
    }
}

/// In the notation of XMLTV.
impl fmt::Display for Stamp {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (year, month, day) = date(self.clock.div_euclid(DAY));
        let time = self.clock.rem_euclid(DAY);
        let (hour, minute, second) = (time / HOUR, time % HOUR / MINUTE, time % MINUTE);
        write!(
            f,
            "{year:04}{month:02}{day:02}{hour:02}{minute:02}{second:02}"
        )?;
        let Some(offset) = self.offset else {
            return Ok(());
        };
        let sign = if offset < 0 { '-' } else { '+' };
        let minutes = offset.abs() / 60;
        write!(f, " {sign}{:02}{:02}", minutes / 60, minutes % 60)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Read {
    pub stamp: Stamp,
    /// It is written as XMLTV asks for, so it can stay as it is.
    pub is_standard: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unread {
    /// It is no time, or has no hour.
    Time,
    /// Its digits are a time, and what follows is not a zone that has one meaning.
    Zone(Stamp),
}

/// Reads `YYYYMMDDhhmmss +0100` and what is left out of it in practice, and the
/// notation of ISO 8601.
pub fn read(text: &str) -> Result<Read, Unread> {
    let text = text.trim_ascii();
    let bytes = text.as_bytes();
    let run = bytes
        .iter()
        .take_while(|byte| byte.is_ascii_digit())
        .count();
    let (digits, rest, is_iso) = match run {
        10 | 12 | 14 => (text[..run].to_owned(), &text[run..], false),
        4 => {
            let (digits, rest) = iso(text).ok_or(Unread::Time)?;
            (digits, rest, true)
        }
        _ => return Err(Unread::Time),
    };
    let part = |from: usize, to: usize| digits.get(from..to).map_or(0, number);
    let (year, month, day) = (part(0, 4), part(4, 6), part(6, 8));
    let (hour, minute, second) = (part(8, 10), part(10, 12), part(12, 14));
    let is_midnight = hour == 24 && minute == 0 && second == 0;
    let is_time = (hour < 24 || is_midnight) && minute < 60 && second < 60;
    if !YEARS.contains(&year) || !(1..=12).contains(&month) || !is_time {
        return Err(Unread::Time);
    }
    if day < 1 || day > days_in(year, month) {
        return Err(Unread::Time);
    }
    let clock = days(year, month, day) * DAY + hour * HOUR + minute * MINUTE + second;
    let zone = rest.trim_ascii();
    let offset = if zone.is_empty() {
        None
    } else {
        let unread = Unread::Zone(Stamp {
            clock,
            offset: None,
        });
        Some(offset(zone).ok_or(unread)?)
    };
    let is_spaced = zone.is_empty() || rest.starts_with(' ') && rest.len() == zone.len() + 1;
    let is_standard = !is_iso && !is_midnight && is_spaced && !zone.contains(':') && zone != "Z";
    Ok(Read {
        stamp: Stamp { clock, offset },
        is_standard,
    })
}

/// Takes `2026-12-25T20:30:00` apart into its digits and what follows.
fn iso(text: &str) -> Option<(String, &str)> {
    let bytes = text.as_bytes();
    let has = |at: usize, separators: &[u8]| bytes.get(at).is_some_and(|b| separators.contains(b));
    if !(has(4, b"-") && has(7, b"-") && has(10, b"T ") && has(13, b":")) {
        return None;
    }
    let is_digits = |at: usize| {
        let digits = bytes.get(at..at + 2);
        digits.is_some_and(|digits| digits.iter().all(u8::is_ascii_digit))
    };
    let mut end = 16;
    let mut digits = String::with_capacity(14);
    for at in [0, 2, 5, 8, 11, 14] {
        if !is_digits(at) {
            return None;
        }
        digits.push_str(&text[at..at + 2]);
    }
    if has(16, b":") && is_digits(17) {
        digits.push_str(&text[17..19]);
        end = 19;
        if has(19, b".") {
            let fraction = bytes[20..].iter().take_while(|byte| byte.is_ascii_digit());
            end = 20 + fraction.count();
        }
    }
    Some((digits, &text[end..]))
}

fn number(digits: &str) -> i64 {
    digits
        .bytes()
        .fold(0, |sum, digit| sum * 10 + i64::from(digit - b'0'))
}

/// Seconds ahead of UTC. Letters count when they mean one zone only: CST and IST
/// are three different ones each, so whoever knows says it in the rules.
fn offset(zone: &str) -> Option<i32> {
    const LETTERS: [(&str, i32); 27] = [
        ("Z", 0),
        ("UTC", 0),
        ("GMT", 0),
        ("UT", 0),
        ("WET", 0),
        ("WEST", 60),
        ("BST", 60),
        ("CET", 60),
        ("MEZ", 60),
        ("CEST", 120),
        ("MESZ", 120),
        ("EET", 120),
        ("EEST", 180),
        ("MSK", 180),
        ("NST", -210),
        ("NDT", -150),
        ("EST", -300),
        ("EDT", -240),
        ("CDT", -300),
        ("MDT", -360),
        ("PST", -480),
        ("PDT", -420),
        ("AEST", 600),
        ("AEDT", 660),
        ("NZST", 720),
        ("NZDT", 780),
        ("JST", 540),
    ];
    let letters = LETTERS.iter().find(|(name, _)| *name == zone);
    if let Some((_, minutes)) = letters {
        return Some(minutes * 60);
    }
    let sign = match zone.as_bytes()[0] {
        b'+' => 1,
        b'-' => -1,
        _ => return None,
    };
    let digits = &zone[1..];
    let digits = match digits.split_once(':') {
        Some((hours, minutes)) if hours.len() == 2 => format!("{hours}{minutes}"),
        _ => digits.to_owned(),
    };
    if digits.len() != 4 || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    let value: i32 = digits.parse().ok()?;
    let (hours, minutes) = (value / 100, value % 100);
    (hours <= 15 && minutes < 60).then_some(sign * (hours * 3600 + minutes * 60))
}

/// Days since 1970-01-01. Years start in March here, so that the leap day is last.
fn days(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let of_era = year.rem_euclid(400);
    let of_year = (153 * ((month + 9) % 12) + 2) / 5 + day - 1;
    era * 146_097 + of_era * 365 + of_era / 4 - of_era / 100 + of_year - 719_468
}

fn date(days: i64) -> (i64, i64, i64) {
    let days = days + 719_468;
    let era = days.div_euclid(146_097);
    let of_era = days.rem_euclid(146_097);
    let year = (of_era - of_era / 1460 + of_era / 36_524 - of_era / 146_096) / 365;
    let of_year = of_era - (365 * year + year / 4 - year / 100);
    let month = (5 * of_year + 2) / 153;
    let day = of_year - (153 * month + 2) / 5 + 1;
    let month = if month < 10 { month + 3 } else { month - 9 };
    (year + era * 400 + i64::from(month <= 2), month, day)
}

fn days_in(year: i64, month: i64) -> i64 {
    let (next_year, next) = if month == 12 {
        (year + 1, 1)
    } else {
        (year, month + 1)
    };
    days(next_year, next, 1) - days(year, month, 1)
}

/// The day of an instant in UTC, for people.
pub fn day(instant: i64) -> String {
    let (year, month, day) = date(instant.div_euclid(DAY));
    format!("{year:04}-{month:02}-{day:02}")
}

/// A place whose clock the times of a guide follow.
#[derive(Debug, Clone)]
pub struct Zone {
    pub name: String,
    zone: TimeZone,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reading {
    Clear,
    /// The clock showed it twice, and nothing tells which one is meant.
    Twice,
    /// The clock skipped it.
    Never,
}

impl Zone {
    pub fn named(name: &str) -> Result<Self, String> {
        let zone = TimeZone::get(name).map_err(|_| {
            format!("there is no time zone {name:?}. They are named like Europe/Amsterdam")
        })?;
        let name = zone.iana_name().unwrap_or(name).to_owned();
        Ok(Self { name, zone })
    }

    /// The zone of this machine, unless it is UTC, in which guides are written anyway.
    pub fn here() -> Option<Self> {
        let zone = TimeZone::try_system().ok()?;
        let name = zone.iana_name()?.to_owned();
        let is_utc = matches!(name.as_str(), "UTC" | "GMT" | "Etc/Unknown")
            || name.starts_with("Etc/")
            || name.ends_with("/UTC");
        (!is_utc).then_some(Self { name, zone })
    }

    /// What `clock` is in this zone. When the clock is set back the same time comes
    /// twice: then it is the first that is not before `after`, the time that came
    /// before it in the guide.
    pub fn read(&self, clock: i64, after: Option<i64>) -> (Stamp, Reading) {
        let (year, month, day) = date(clock.div_euclid(DAY));
        let time = clock.rem_euclid(DAY);
        let part = |value: i64| i8::try_from(value).expect("parts of a date are small");
        let civil = DateTime::new(
            i16::try_from(year).expect("years are checked when they are read"),
            part(month),
            part(day),
            part(time / HOUR),
            part(time % HOUR / MINUTE),
            part(time % MINUTE),
            0,
        )
        .expect("a date that was made from days is one");
        let stamp = |offset: jiff::tz::Offset| Stamp {
            clock,
            offset: Some(offset.seconds()),
        };
        match self.zone.to_ambiguous_timestamp(civil).offset() {
            AmbiguousOffset::Unambiguous { offset } => (stamp(offset), Reading::Clear),
            AmbiguousOffset::Fold {
                before,
                after: later,
            } => {
                let (first, second) = (stamp(before), stamp(later));
                match after.filter(|after| (first.instant() - after).abs() < SAME_NIGHT) {
                    Some(after) if first.instant() < after => (second, Reading::Clear),
                    _ => (first, Reading::Twice),
                }
            }
            AmbiguousOffset::Gap {
                before,
                after: later,
            } => {
                let instant = stamp(before).instant();
                let clock = instant + i64::from(later.seconds());
                let offset = Some(later.seconds());
                (Stamp { clock, offset }, Reading::Never)
            }
        }
    }
}

/// Reads a shift such as `-1h`, `90m` or `+1h30m`, in seconds.
pub fn read_shift(text: &str) -> Result<i64, String> {
    let wrong = || format!("{text:?} is not a shift such as \"-1h\", \"90m\" or \"+1h30m\"");
    let (sign, rest) = match text.as_bytes().first() {
        Some(b'-') => (-1, &text[1..]),
        Some(b'+') => (1, &text[1..]),
        _ => (1, text),
    };
    let (hours, minutes) = match rest.split_once('h') {
        Some((hours, minutes)) => (hours, minutes),
        None => ("0", rest),
    };
    let minutes = match minutes {
        "" if rest.ends_with('h') => "0",
        _ => minutes.strip_suffix('m').ok_or_else(wrong)?,
    };
    let is_number = |part: &str| {
        (1..=4).contains(&part.len()) && part.bytes().all(|byte| byte.is_ascii_digit())
    };
    if !is_number(hours) || !is_number(minutes) {
        return Err(wrong());
    }
    let seconds = number(hours) * HOUR + number(minutes) * MINUTE;
    if seconds > MOST_SHIFT {
        return Err(format!("the shift {text:?} is longer than two days"));
    }
    Ok(sign * seconds)
}

/// Writes a shift so that [`read_shift`] reads it.
pub fn write_shift(seconds: i64) -> String {
    let sign = if seconds < 0 { '-' } else { '+' };
    let minutes = seconds.abs() / MINUTE;
    match (minutes / 60, minutes % 60) {
        (0, minutes) => format!("{sign}{minutes}m"),
        (hours, 0) => format!("{sign}{hours}h"),
        (hours, minutes) => format!("{sign}{hours}h{minutes}m"),
    }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    fn instant(text: &str) -> i64 {
        read(text).unwrap().stamp.instant()
    }

    #[test]
    fn reads_the_notations_that_guides_use() {
        let expected = 1_798_309_800;
        for text in [
            "20261226183000 +0000",
            "202612261830",
            "20261226183000",
            "20261226193000 +0100",
            "20261226193000+0100",
            "20261226193000 +01:00",
            "202612261930 CET",
            "20261226133000 -0500",
            "20261226183000 GMT",
            "2026-12-26T18:30:00Z",
            "2026-12-26T18:30:00.000Z",
            "2026-12-26 19:30 +01:00",
            " 20261226183000 ",
        ] {
            assert_eq!(instant(text), expected, "{text}");
        }
        assert_eq!(instant("200007281733 BST"), instant("200007281633"));
        assert_eq!(instant("2026122618"), expected - 1800);
        assert_eq!(instant("20261225240000"), instant("20261226000000"));
        assert_eq!(instant("20240229000000"), 1_709_164_800);
    }

    #[test]
    fn says_what_is_no_time() {
        for text in [
            "",
            "x",
            "2026",
            "20261226",
            "202612261",
            "20261326183000",
            "20260229183000",
            "20261226250000",
            "20261226186000",
            "20261226183060",
            "18991226183000",
            "2026-12-26",
            "2026-12-26T1x:30",
            "2026122618300000",
            "\u{e9}\u{e9}",
            "20260100000000",
        ] {
            assert_eq!(read(text), Err(Unread::Time), "{text}");
        }
        for zone in [
            "CST",
            "IST",
            "Europe/Amsterdam",
            "+1",
            "+0160",
            "+9900",
            "+01:000",
            "+0\u{e9}",
        ] {
            let read = read(&format!("20261226183000 {zone}"));
            assert!(matches!(read, Err(Unread::Zone(_))), "{zone}");
        }
    }

    #[test]
    fn tells_what_can_stay_as_it_is() {
        for (text, is_standard) in [
            ("20261226183000 +0000", true),
            ("202612261830", true),
            ("200007281733 BST", true),
            ("20261226183000+0000", false),
            ("20261226183000 +00:00", false),
            ("20261225240000 +0000", false),
            ("2026-12-26T18:30:00Z", false),
        ] {
            assert_eq!(read(text).unwrap().is_standard, is_standard, "{text}");
        }
    }

    #[test]
    fn a_zone_follows_the_change_of_the_clock() {
        let zone = Zone::named("Europe/Amsterdam").unwrap();
        let read_in = |text: &str, after: Option<&str>| {
            let (stamp, reading) = zone.read(read(text).unwrap().stamp.clock, after.map(instant));
            (stamp.to_string(), reading)
        };
        let clear = |text: &str| (text.to_owned(), Reading::Clear);
        assert_eq!(
            read_in("20260701200000", None),
            clear("20260701200000 +0200")
        );
        assert_eq!(
            read_in("20261226200000", None),
            clear("20261226200000 +0100")
        );
        assert_eq!(
            read_in("20261025015959", None),
            clear("20261025015959 +0200")
        );
        assert_eq!(
            read_in("20261025030000", None),
            clear("20261025030000 +0100")
        );
        assert_eq!(
            read_in("20261025023000", Some("20261025014500 +0200")),
            ("20261025023000 +0200".to_owned(), Reading::Twice)
        );
        assert_eq!(
            read_in("20261025021500", Some("20261025023000 +0200")),
            clear("20261025021500 +0100")
        );
        assert_eq!(
            read_in("20261025021500", Some("20261026023000 +0100")),
            ("20261025021500 +0200".to_owned(), Reading::Twice)
        );
        assert_eq!(
            read_in("20270328023000", None),
            ("20270328033000 +0200".to_owned(), Reading::Never)
        );
        assert!(
            Zone::named("Europe/Atlantis")
                .unwrap_err()
                .contains("Atlantis")
        );
    }

    #[test]
    fn shifts_are_read_back() {
        for (text, seconds) in [("-1h", -3600), ("90m", 5400), ("+1h30m", 5400), ("0m", 0)] {
            assert_eq!(read_shift(text), Ok(seconds));
            assert_eq!(read_shift(&write_shift(seconds)), Ok(seconds));
        }
        for text in [
            "", "1", "h", "m", "-", "1h30", "1d", "+-1h", "1h1h", "99999h", "49h", "1.5h",
        ] {
            assert!(read_shift(text).is_err(), "{text}");
        }
    }

    proptest! {
        #[test]
        fn dates_are_those_of_the_calendar(clock in -600_000_000_i64..7_200_000_000) {
            let stamp = Stamp { clock, offset: Some(0) };
            let known = jiff::Timestamp::from_second(clock).unwrap().to_zoned_datetime(TimeZone::UTC);
            prop_assert_eq!(stamp.to_string(), known.strftime("%Y%m%d%H%M%S +0000").to_string());
            let again = read(&stamp.to_string()).unwrap();
            prop_assert_eq!(again.stamp, stamp);
        }

        #[test]
        fn any_text_is_read_or_refused(text in ".{0,30}") {
            _ = read(&text);
            _ = read_shift(&text);
        }

        #[test]
        fn offsets_are_read_back(clock in 0_i64..4_000_000_000, minutes in -900_i32..=900) {
            let stamp = Stamp { clock, offset: Some(minutes * 60) };
            prop_assert_eq!(read(&stamp.to_string()).unwrap().stamp, stamp);
        }
    }
}
