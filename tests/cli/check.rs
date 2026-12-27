use std::fmt::Write;

use crate::run::{Place, guide};

const LENGTHS: [u32; 9] = [30, 45, 25, 60, 90, 35, 55, 20, 40];

/// Forty programmes on 25 December, with times as `write` puts them.
fn evening(channel: &str, title: &str, write: impl Fn(u32) -> String) -> String {
    let mut minute = 0;
    let mut xml = String::new();
    for (at, length) in LENGTHS.iter().cycle().take(28).enumerate() {
        let (start, stop) = (write(minute), write(minute + length));
        writeln!(xml, "<programme start=\"{start}\" stop=\"{stop}\" channel=\"{channel}\"><title>{title} {at}</title></programme>").unwrap();
        minute += length;
    }
    xml
}

fn clock(minute: u32, zone: &str) -> String {
    let day = 25 + minute / 1440;
    format!(
        "202612{day}{:02}{:02}00{zone}",
        minute / 60 % 24,
        minute % 60
    )
}

fn named(channels: &[(&str, &str)], programmes: &str) -> String {
    let whole = String::from_utf8(guide(channels, &[])).unwrap();
    whole.replace("</tv>", &format!("{programmes}</tv>"))
}

/// A guide in the local time of Paris that does not say so, and a good one.
fn local_and_good() -> Place {
    let local = named(
        &[("One.fr", "One"), ("Two.fr", "Two")],
        &(evening("One.fr", "one", |at| clock(at + 60, ""))
            + &evening("Two.fr", "two", |at| clock(at + 60, ""))),
    );
    let good = named(
        &[("One.fr", "One"), ("two", "Two HD")],
        &(evening("One.fr", "one", |at| clock(at, " +0000"))
            + &evening("two", "Two", |at| clock(at, " +0000"))),
    );
    let list = "#EXTM3U\n#EXTINF:-1,ONE FHD\nhttp://u:hush@x/1\n#EXTINF:-1 tvg-id=\"TWO.fr\",Zwei\nhttp://x/2\n#EXTINF:-1,One +1\nhttp://x/3\n#EXTINF:-1,Radio\nhttp://x/4\n";
    Place::new(&[
        ("local.xml", local.as_bytes()),
        ("good.xml", good.as_bytes()),
        ("my.m3u", list.as_bytes()),
    ])
}

#[test]
fn says_what_is_wrong_and_then_what_is_useful() {
    let place = local_and_good();
    let answer = place.run(&[
        "check",
        "good.xml",
        "local.xml",
        "--list",
        "my.m3u",
        "--zone",
        "Europe/Paris",
    ]);
    assert_eq!((answer.code, answer.err.as_str()), (Some(1), ""));
    let expected = "\
good.xml   2 channels, 56 programmes, 2026-12-25 to 2026-12-25
local.xml  2 channels, 56 programmes, 2026-12-25 to 2026-12-25
times      2 channels: local.xml has the clock of Europe/Paris, and read that way it agrees with good.xml: One.fr 28 of 28 programmes, Two.fr 28 of 28 programmes
names      Two.fr in local.xml is two
           \"ONE FHD\" is One.fr
           \"Zwei\" has the tvg-id TWO.fr, which is Two.fr in other capitals

times   2 channels in local.xml state no zone, which means UTC: One.fr, Two.fr
        2 of 3 channels could be compared
names   \"One +1\" is perhaps One.fr, 1h later
my.m3u  0 of 4 entries have a guide
        no guide for \"Radio\"
";
    assert_eq!(answer.out, expected);
    let quiet = place.run(&["check", "good.xml", "local.xml", "-q"]);
    assert_eq!(quiet.code, Some(1));
    assert!(
        quiet.out.contains(
            "local.xml is 1h later than good.xml (--zone with the zone of local.xml can explain it)"
        ),
        "{}",
        quiet.out
    );
    assert!(!quiet.out.contains("compared"));
}

#[test]
fn what_is_proposed_settles_what_was_found() {
    let place = local_and_good();
    let guides = ["good.xml", "local.xml", "--list", "my.m3u"];
    let run = |command: &str, more: &[&str]| {
        let mut all = vec![command];
        all.extend(guides);
        all.extend(more);
        place.run(&all)
    };
    let proposed = run("propose", &["--zone", "Europe/Paris"]);
    assert_eq!((proposed.code, proposed.err.as_str()), (Some(0), ""));
    let expected = "\
# Rules for guidemend merge --rules. Remove the # in front of a rule that is right.

# local.xml has the clock of Europe/Paris, and read that way it agrees with good.xml:
#   One.fr: 28 of 28 programmes start together, 28 with the same title
#   Two.fr: 28 of 28 programmes start together, 28 with the same title
[[times]]
source = \"local.xml\"
channels = [\"One.fr\", \"Two.fr\"]
zone = \"Europe/Paris\"

[[rename]]
source = \"local.xml\"
channel = \"Two.fr\"
to = \"two\"

[[playlist]]
entry = \"ONE FHD\"
channel = \"One.fr\"

[[playlist]]
entry = \"Zwei\"
channel = \"two\"

# \"One +1\" is perhaps One.fr, 1h later:
# [[playlist]]
# entry = \"One +1\"
# channel = \"One.fr\"
# shift = \"+1h\"
";
    assert_eq!(proposed.out, expected);
    std::fs::write(place.path("fix.toml"), &proposed.out).unwrap();
    let again = run("check", &["--rules", "fix.toml", "--quiet"]);
    assert_eq!(
        (again.code, again.out.as_str(), again.err.as_str()),
        (Some(0), "", "")
    );
    let merged = run("merge", &["--rules", "fix.toml", "-o", "out.xml"]);
    assert_eq!(merged.code, Some(0), "{}", merged.err);
    let xml = place.read("out.xml");
    assert!(
        xml.contains("<channel id=\"TWO.fr\">")
            && xml.contains("<display-name>ONE FHD</display-name>"),
        "{xml}"
    );
    assert_eq!(xml.matches("<programme ").count(), 56);
}

#[test]
fn an_entry_keeps_its_guide_when_its_channel_is_renamed() {
    let place = local_and_good();
    let list = "#EXTINF:-1 tvg-id=\"Two.fr\",Zwei\nhttp://x/2\n";
    std::fs::write(place.path("my.m3u"), list).unwrap();
    let rules = place
        .run(&[
            "propose",
            "good.xml",
            "local.xml",
            "-l",
            "my.m3u",
            "--zone",
            "Europe/Paris",
        ])
        .out;
    assert!(
        rules.ends_with("[[playlist]]\nentry = \"Zwei\"\nchannel = \"two\"\n"),
        "{rules}"
    );
    std::fs::write(place.path("fix.toml"), &rules).unwrap();
    let merged = place.run(&[
        "merge",
        "good.xml",
        "local.xml",
        "-l",
        "my.m3u",
        "-r",
        "fix.toml",
    ]);
    assert_eq!(merged.code, Some(0), "{}", merged.err);
    assert_eq!(merged.out.matches("channel=\"Two.fr\"").count(), 28);
}

/// The block of the README that starts with this line.
fn readme(start: &str) -> String {
    let readme =
        std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/README.md")).unwrap();
    let readme = readme.replace("\r\n", "\n");
    let from = readme.find(&format!("\n{start}")).unwrap() + 1;
    let block = &readme[from..];
    block[..block.find("```").unwrap()].to_owned()
}

#[test]
fn the_readme_is_true() {
    let place = local_and_good();
    std::fs::rename(place.path("local.xml"), place.path("first.xml")).unwrap();
    std::fs::rename(place.path("good.xml"), place.path("second.xml")).unwrap();
    let list = "#EXTINF:0,ONE FHD\n#EXTINF:0,One +1\n#EXTINF:0,Radio\n";
    std::fs::write(place.path("my.m3u"), list).unwrap();
    std::fs::write(place.path("fix.toml"), readme("add-stops = true")).unwrap();
    let run = |line: &str| {
        let words: Vec<&str> = line
            .split(" > ")
            .next()
            .unwrap()
            .split_whitespace()
            .skip(1)
            .collect();
        place.run(&words)
    };
    let answer = run(readme("guidemend check").trim());
    assert_eq!(
        (answer.code, answer.out),
        (Some(1), readme("second.xml  2 channels"))
    );
    let with_rules = run("guidemend merge second.xml first.xml --list my.m3u --rules fix.toml");
    assert_eq!(with_rules.code, Some(3));
    assert_eq!(
        with_rules.err.matches("guidemend:").count(),
        1,
        "{}",
        with_rules.err
    );
    assert!(
        with_rules
            .err
            .contains("second.xml has no channel Three.fr")
    );
    let commands = readme("guidemend propose");
    let (propose, merge) = commands.split_once('\n').unwrap();
    std::fs::write(place.path("fix.toml"), run(propose).out).unwrap();
    let merged = run(merge.trim());
    assert_eq!(merged.code, Some(0), "{}", merged.err);
    assert!(place.read("guide.xml").contains("ONE FHD"));
}

#[test]
fn json_has_every_field() {
    let place = local_and_good();
    let answer = place.run(&[
        "check",
        "good.xml",
        "local.xml",
        "-l",
        "my.m3u",
        "--json",
        "--zone",
        "Europe/Paris",
    ]);
    assert_eq!(answer.code, Some(1));
    let json: serde_json::Value = serde_json::from_str(&answer.out).unwrap();
    assert_eq!(json["findings"], 5);
    assert_eq!(
        json["guides"][1]["without_zone"],
        serde_json::json!(["One.fr", "Two.fr"])
    );
    let expected = serde_json::json!({
        "guide": "local.xml", "channel": "One.fr", "reference": "good.xml", "reference_channel": "One.fr",
        "result": "zone", "minutes_later": null, "zone": "Europe/Paris", "zone_of": "local.xml",
        "compared": 28, "together": 28, "alike": 28
    });
    assert_eq!(json["times"][0], expected);
    let expected =
        serde_json::json!({"guide": "local.xml", "channel": "Two.fr", "is": "two", "sure": true});
    assert_eq!(json["names"], serde_json::json!([expected]));
    let results: Vec<_> = json["playlist"]
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| entry["result"].as_str().unwrap())
        .collect();
    assert_eq!(results, ["sure", "sure", "perhaps", "none"]);
    assert_eq!(json["playlist"][2]["minutes_later"], 60);
    assert!(!answer.out.contains("hush"));
    let help = place.run(&["check", "--help"]).out;
    let mut fields = Vec::new();
    collect_keys(&json, &mut fields);
    for field in fields {
        assert!(help.contains(&field), "{field} is not in the help");
    }
}

fn collect_keys(value: &serde_json::Value, keys: &mut Vec<String>) {
    match value {
        serde_json::Value::Array(all) => all.iter().for_each(|value| collect_keys(value, keys)),
        serde_json::Value::Object(all) => {
            for (key, value) in all {
                keys.push(key.clone());
                collect_keys(value, keys);
            }
        }
        _ => {}
    }
}

#[test]
fn only_trust_says_which_of_two_guides_is_wrong() {
    let one = named(&[("a", "A")], &evening("a", "x", |at| clock(at, " +0000")));
    let later = named(
        &[("a", "A")],
        &evening("a", "x", |at| clock(at + 120, " +0000")),
    );
    let place = Place::new(&[("one.xml", one.as_bytes()), ("later.xml", later.as_bytes())]);
    let rules = |more: &[&str]| {
        let mut all = vec!["propose", "one.xml", "later.xml"];
        all.extend(more);
        place.run(&all).out
    };
    let unsure = rules(&[]);
    assert!(
        unsure.contains("--trust names it") && unsure.contains("\n# shift = \"-2h\"\n"),
        "{unsure}"
    );
    assert!(unsure.contains("None of these is certain"));
    assert!(
        rules(&["--trust", "one.xml"])
            .contains("source = \"later.xml\"\nchannels = [\"a\"]\nshift = \"-2h\"\n")
    );
    assert!(
        rules(&["--trust", "later.xml"])
            .contains("source = \"one.xml\"\nchannels = [\"a\"]\nshift = \"+2h\"\n")
    );
    let answer = place.run(&["check", "one.xml", "later.xml", "--trust", "two.xml"]);
    assert_eq!(answer.code, Some(2));
    assert!(answer.err.contains("two.xml is not among the guides"));
}

#[test]
fn clean_guides_give_nothing_and_exit_0() {
    let one = named(&[("a", "A")], &evening("a", "x", |at| clock(at, " +0000")));
    let place = Place::new(&[("one.xml", one.as_bytes()), ("two.xml", one.as_bytes())]);
    let answer = place.run(&["check", "one.xml", "two.xml", "--quiet"]);
    assert_eq!(
        (answer.code, answer.out.as_str(), answer.err.as_str()),
        (Some(0), "", "")
    );
    assert!(
        place
            .run(&["propose", "one.xml", "two.xml"])
            .out
            .ends_with("# Nothing else to decide.\n")
    );
    std::fs::write(place.path("cut.xml"), &one[..one.len() - 9]).unwrap();
    let answer = place.run(&["check", "cut.xml", "--quiet"]);
    assert_eq!((answer.code, answer.out.as_str()), (Some(3), ""));
    assert!(answer.err.contains("breaks off"), "{}", answer.err);
}

#[test]
fn rules_hold_no_password_and_no_forged_line() {
    let forged = "x\"\n[[times]]\nsource = \"b.xml\"\nshift = \"5h\"\n# \u{202e}";
    let escaped = forged.replace('"', "&quot;").replace('\n', "&#10;");
    let one = named(
        &[("a", "Name")],
        &evening("a", "x", |at| clock(at, " +0000")),
    );
    let two = named(
        &[(&escaped, "NAME HD")],
        &evening(&escaped, "x", |at| clock(at, " +0000")),
    );
    let secret = "xmltv.php?username=me&password=hush";
    let place = Place::new(&[
        ("a.xml", one.as_bytes()),
        ("b.xml", two.as_bytes()),
        ("gone", b""),
    ]);
    let answer = place.run(&["propose", "a.xml", "b.xml"]);
    assert_eq!(answer.code, Some(0));
    assert_eq!(
        answer
            .out
            .lines()
            .filter(|line| line.starts_with("[["))
            .count(),
        1,
        "{}",
        answer.out
    );
    std::fs::write(place.path("fix.toml"), &answer.out).unwrap();
    let answer = place.run(&["check", "a.xml", "b.xml", "-r", "fix.toml"]);
    assert_eq!((answer.code, answer.err.as_str()), (Some(0), ""));
    if cfg!(unix) {
        std::fs::write(place.path(secret), &two).unwrap();
        for command in ["propose", "check"] {
            let answer = place.run(&[command, "a.xml", secret]);
            assert!(!(answer.out + &answer.err).contains("hush"));
        }
        assert_eq!(place.run(&["propose", "a.xml", secret]).code, Some(2));
    }
}

#[test]
fn one_round_of_rules_settles_other_names_and_the_playlist() {
    let programmes = |id: &str, title: &str| evening(id, title, |at| clock(at, " +0000"));
    let one = named(
        &[("Ch1.nl", "Channel 1"), ("Ch2.nl", "Channel 2")],
        &(programmes("Ch1.nl", "a") + &programmes("Ch2.nl", "b")),
    );
    let two = named(
        &[("c1", "Channel 1"), ("c2", "Channel 2")],
        &(programmes("c1", "a") + &programmes("c2", "b")),
    );
    let list = "#EXTINF:0,CHANNEL 1 FHD\n#EXTINF:0,Channel 2 +1\n#EXTINF:0,Channel 2\n";
    let place = Place::new(&[
        ("1.xml", one.as_bytes()),
        ("2.xml", two.as_bytes()),
        ("my.m3u", list.as_bytes()),
    ]);
    let run = |command: &str, more: &[&str]| {
        let mut all = vec![command, "1.xml", "2.xml", "-l", "my.m3u"];
        all.extend(more);
        place.run(&all)
    };
    let rules = run("propose", &[]).out;
    assert!(
        rules.contains("\n[[playlist]]\nentry = \"CHANNEL 1 FHD\"\nchannel = \"Ch1.nl\"\n"),
        "{rules}"
    );
    assert!(
        rules.contains("# \"Channel 2 +1\" is perhaps Ch2.nl, 1h later:\n"),
        "{rules}"
    );
    std::fs::write(place.path("fix.toml"), &rules).unwrap();
    let again = run("check", &["-r", "fix.toml", "-q"]);
    assert_eq!((again.code, again.out.as_str()), (Some(0), ""));
    let merged = run("merge", &["-r", "fix.toml", "-o", "out.xml"]);
    assert!(
        merged.err.contains("2 of 3 entries have a guide"),
        "{}",
        merged.err
    );
}

/// Most titles come eight times in a row, so an hour off more than half still fit.
#[test]
fn a_channel_an_hour_off_never_agrees() {
    let guide = |later: u32| {
        let programmes: String = (0..40)
            .map(|at| {
                let title = if at / 8 % 5 == 0 { at } else { at / 8 + 100 };
                let start = clock(at * 30 + later, " +0000");
                format!("<programme start=\"{start}\" channel=\"a\"><title>show {title}x</title></programme>")
            })
            .collect::<Vec<_>>()
            .concat();
        named(&[("a", "A")], &programmes)
    };
    let place = Place::new(&[
        ("1.xml", guide(0).as_bytes()),
        ("2.xml", guide(60).as_bytes()),
        ("3.xml", guide(0).as_bytes()),
    ]);
    let answer = place.run(&["check", "1.xml", "2.xml"]);
    assert!(
        answer.out.contains("2.xml is perhaps 1h later than 1.xml"),
        "{}",
        answer.out
    );
    let answer = place.run(&["check", "1.xml", "3.xml"]);
    assert!(
        answer.out.contains("3.xml agrees with 1.xml"),
        "{}",
        answer.out
    );
}

#[test]
fn a_rule_with_a_password_says_so() {
    let id = "http://tv.example/get?user=me&amp;password=hush";
    let programmes = |id: &str| evening(id, "x", |at| clock(at, " +0000"));
    let one = named(&[("a", "Name")], &programmes("a"));
    let two = named(&[(id, "NAME HD")], &programmes(id));
    let place = Place::new(&[("a.xml", one.as_bytes()), ("b.xml", two.as_bytes())]);
    let rules = place.run(&["propose", "a.xml", "b.xml"]).out;
    assert!(rules.contains("# This holds an address or a password. Think of that before you share the file.\n[[rename]]"), "{rules}");
    assert!(
        !place
            .run(&["propose", "a.xml", "a.xml.x"])
            .out
            .contains("password")
    );
}

#[test]
fn programmes_inside_a_comment_are_told() {
    let guide = "<tv><!-- <programme start='202612251000' channel='a'/><programme start='202612251100' channel='a'/> -->\
        <programme start='202612251000' channel='a'><title>x</title><!-- c --></programme></tv>";
    let place = Place::new(&[("a.xml", guide.as_bytes())]);
    for command in ["merge", "check"] {
        let answer = place.run(&[command, "a.xml"]);
        assert_eq!(answer.code, Some(0));
        assert!((answer.out + &answer.err).contains("2 programmes are inside a comment"));
    }
    let json = place.run(&["check", "a.xml", "--json"]).out;
    assert!(
        json.contains("\"notes\":[\"a.xml: 2 programmes are inside a comment\"]"),
        "{json}"
    );
}
