//! Puts results into words.

use crate::collect::Source;
use crate::guide::Places;
use crate::text::{name as shown, quote};

/// How many names a line gives before it only counts the others.
const NAMES: usize = 5;

/// A number with commas and what it counts.
pub fn count(number: impl TryInto<u64>, what: &str) -> String {
    let number = number.try_into().unwrap_or(u64::MAX);
    let plural = if number == 1 { "" } else { "s" };
    format!("{} {what}{plural}", grouped(number))
}

pub fn grouped(number: u64) -> String {
    let digits = number.to_string();
    let mut out = String::new();
    for (at, digit) in digits.chars().enumerate() {
        if at > 0 && (digits.len() - at).is_multiple_of(3) {
            out.push(',');
        }
        out.push(digit);
    }
    out
}

/// The names, or the first few and how many more there are.
pub fn some(names: &[String], is_verbose: bool) -> String {
    let most = if is_verbose { names.len() } else { NAMES };
    if names.len() <= most + 1 {
        return names.join(", ");
    }
    let more = names.len() - most;
    format!(
        "{} and {} more",
        names[..most].join(", "),
        grouped(more as u64)
    )
}

fn lines(places: &Places) -> String {
    let numbers: Vec<String> = places.lines.iter().map(ToString::to_string).collect();
    let word = if places.count == 1 { "line" } else { "lines" };
    let more = if places.count > places.lines.len() as u64 {
        ", ..."
    } else {
        ""
    };
    format!("{word} {}{more}", numbers.join(", "))
}

/// What of a guide could not be used. Each one means that something is missing.
pub fn losses(source: &Source) -> Vec<String> {
    let faults = &source.faults;
    let mut losses = Vec::new();
    if let Some((line, reason)) = &faults.cut {
        losses.push(format!(
            "breaks off at line {line}: {}. Everything before that was read",
            crate::text::show(reason)
        ));
    }
    if source.programmes == 0 {
        losses.push("has no programme that can be used".to_owned());
    }
    if faults.incomplete.count > 0 {
        losses.push(format!(
            "left out {} {} not complete, {}",
            grouped(faults.incomplete.count),
            if faults.incomplete.count == 1 {
                "channel or programme that is"
            } else {
                "channels or programmes that are"
            },
            lines(&faults.incomplete)
        ));
    }
    if source.unplaced.count > 0 {
        losses.push(format!(
            "left out {} with a start that is no time, such as {}, {}",
            count(source.unplaced.count, "programme"),
            quote(&source.unplaced_example),
            lines(&source.unplaced)
        ));
    }
    if faults.has_entities && faults.repairs.unknown > 0 {
        losses.push(format!(
            "defines entities, which are not resolved: {} of them {} there by name",
            grouped(faults.repairs.unknown),
            if faults.repairs.unknown == 1 {
                "is"
            } else {
                "are"
            }
        ));
    }
    if faults.unreadable > 0 {
        let characters = count(faults.unreadable, "character");
        losses.push(format!("lost {characters} that its encoding does not have"));
    }
    losses
}

/// Words about a guide, with its name in front.
pub fn with_guide(words: fn(&Source) -> Vec<String>) -> impl Fn(&Source) -> Vec<String> {
    move |source| {
        let name = guide(source);
        words(source)
            .into_iter()
            .map(|words| format!("{name}: {words}"))
            .collect()
    }
}

/// What is good to know about a guide, and neither repaired nor missing.
pub fn remarks(source: &Source) -> Vec<String> {
    let mut remarks = Vec::new();
    if source.untitled > 0 {
        let has = if source.untitled == 1 { "has" } else { "have" };
        let number = count(source.untitled, "programme");
        remarks.push(format!("{number} {has} no title, which XMLTV asks for"));
    }
    let hidden = source.faults.hidden;
    if hidden > 0 {
        let is = if hidden == 1 { "is" } else { "are" };
        remarks.push(format!(
            "{} {is} inside a comment",
            count(hidden, "programme")
        ));
    }
    remarks
}

/// What was put right in a guide without losing anything.
pub fn repairs(source: &Source) -> Vec<String> {
    let faults = &source.faults;
    let repairs = &faults.repairs;
    let all = [
        (
            faults.foreign,
            "byte",
            "read as Windows-1252, not being UTF-8",
        ),
        (repairs.escaped, "raw & or <", "escaped"),
        (repairs.named, "name of HTML", "written as its character"),
        (repairs.unknown, "unknown entity", "kept as text"),
        (
            repairs.removed,
            "character",
            "removed that XML does not allow",
        ),
        (repairs.tags, "tag or attribute", "completed or left out"),
        (
            faults.stray,
            "piece of text",
            "left out from between the programmes",
        ),
        (source.rewritten, "time", "written in the notation of XMLTV"),
        (source.unread_stops, "end", "left out that is no time"),
        (
            source.twice,
            "time",
            "read as the first of two at the change of the clock",
        ),
        (
            source.never,
            "time",
            "moved that the change of the clock skips",
        ),
    ];
    let words = |(number, what, done): (u64, &str, &str)| {
        let what = match (number, what) {
            (1, what) => what.to_owned(),
            (_, "raw & or <") => what.to_owned(),
            (_, "name of HTML") => "names of HTML".to_owned(),
            (_, "unknown entity") => "unknown entities".to_owned(),
            (_, "tag or attribute") => "tags or attributes".to_owned(),
            (_, "piece of text") => "pieces of text".to_owned(),
            (_, what) => format!("{what}s"),
        };
        format!("{} {what} {done}", grouped(number))
    };
    all.into_iter()
        .filter(|(number, ..)| *number > 0)
        .map(words)
        .collect()
}

/// Lines with names in front, of which all have the same width.
pub struct Table {
    rows: Vec<(String, String)>,
}

impl Table {
    pub fn new() -> Self {
        Self { rows: Vec::new() }
    }

    pub fn row(&mut self, name: &str, text: impl Into<String>) {
        self.rows.push((name.to_owned(), text.into()));
    }

    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }
}

impl Default for Table {
    fn default() -> Self {
        Self::new()
    }
}

impl std::fmt::Display for Table {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        const WIDEST: usize = 32;
        let width = |name: &String| name.chars().count();
        let widest = self
            .rows
            .iter()
            .map(|(name, _)| width(name))
            .max()
            .unwrap_or(0);
        let widest = widest.min(WIDEST);
        let mut last = None;
        for (name, text) in &self.rows {
            let name = if last == Some(name) { "" } else { name };
            writeln!(f, "{name:widest$}  {text}")?;
            if !name.is_empty() {
                last = self
                    .rows
                    .iter()
                    .map(|(name, _)| name)
                    .find(|known| *known == name);
            }
        }
        Ok(())
    }
}

/// The name of a guide for messages.
pub fn guide(source: &Source) -> String {
    shown(&source.name.given)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_in_words() {
        assert_eq!(count(1_u64, "programme"), "1 programme");
        assert_eq!(count(1_234_567_u64, "programme"), "1,234,567 programmes");
        assert_eq!(grouped(0), "0");
        assert_eq!(grouped(100), "100");
    }

    #[test]
    fn never_cuts_a_list_off_in_silence() {
        let names: Vec<String> = (1..=9).map(|name| name.to_string()).collect();
        assert_eq!(some(&names[..6], false), "1, 2, 3, 4, 5, 6");
        assert_eq!(some(&names, false), "1, 2, 3, 4, 5 and 4 more");
        assert_eq!(some(&names, true), "1, 2, 3, 4, 5, 6, 7, 8, 9");
    }

    #[test]
    fn lines_up() {
        let mut table = Table::new();
        table.row("a", "1");
        table.row("a", "2");
        table.row("longer", "3");
        assert_eq!(table.to_string(), "a       1\n        2\nlonger  3\n");
    }
}
