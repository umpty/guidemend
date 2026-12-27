use std::io::Read;

use crate::run::{Place, guide};

fn two() -> Place {
    let a = guide(
        &[("One.nl", "One")],
        &[
            ("One.nl", "1000", "1100", "Tea"),
            ("One.nl", "1200", "1300", "Soup"),
        ],
    );
    let b = guide(
        &[("One.nl", "One HD"), ("Two.nl", "Two")],
        &[
            ("One.nl", "1030", "1100", "Milk"),
            ("One.nl", "1100", "1200", "Bread"),
            ("Two.nl", "1000", "1100", "Fish"),
        ],
    );
    Place::new(&[("a.xml", &a), ("b.xml", &b)])
}

#[test]
fn fills_holes_and_says_what_it_used() {
    let place = two();
    let answer = place.run(&["merge", "a.xml", "b.xml", "--output", "out.xml"]);
    assert_eq!((answer.code, answer.out.as_str()), (Some(0), ""));
    assert_eq!(
        answer.err,
        "out.xml  2 channels, 4 programmes\n\
         a.xml    2 programmes used\n\
         b.xml    2 programmes used, 1 at a time that another guide has\n"
    );
    let expected = "\
<?xml version=\"1.0\" encoding=\"UTF-8\"?>
<!DOCTYPE tv SYSTEM \"xmltv.dtd\">
<tv>
  <channel id=\"One.nl\">
    <display-name>One</display-name>
    <display-name>One HD</display-name>
  </channel>
  <channel id=\"Two.nl\">
    <display-name>Two</display-name>
  </channel>
  <programme start=\"20261225100000 +0000\" stop=\"20261225110000 +0000\" channel=\"One.nl\">
    <title>Tea</title>
  </programme>
  <programme start=\"20261225110000 +0000\" stop=\"20261225120000 +0000\" channel=\"One.nl\">
    <title>Bread</title>
  </programme>
  <programme start=\"20261225120000 +0000\" stop=\"20261225130000 +0000\" channel=\"One.nl\">
    <title>Soup</title>
  </programme>
  <programme start=\"20261225100000 +0000\" stop=\"20261225110000 +0000\" channel=\"Two.nl\">
    <title>Fish</title>
  </programme>
</tv>
";
    assert_eq!(place.read("out.xml"), expected);
    let answer = place.run(&["merge", "a.xml", "b.xml", "--quiet"]);
    assert_eq!((answer.out.as_str(), answer.err.as_str()), (expected, ""));
    let first = std::fs::read(place.path("a.xml")).unwrap();
    let answer = place.run_with(&["merge", "-", "b.xml", "-o", "-"], &first);
    assert_eq!(answer.out, expected);
}

#[test]
fn a_dry_run_says_the_same_and_writes_nothing() {
    let place = two();
    let dry = place.run(&["merge", "a.xml", "b.xml", "-o", "out.xml", "--dry-run"]);
    assert_eq!(place.names(), ["a.xml", "b.xml"]);
    let real = place.run(&["merge", "a.xml", "b.xml", "-o", "out.xml"]);
    let tail = |text: &str| text.split_once('\n').unwrap().1.replace(' ', "");
    assert_eq!(tail(&dry.err), tail(&real.err));
    assert!(dry.err.starts_with("not written"));
    let dry = place.run(&["merge", "a.xml", "-o", "no/out.xml", "--dry-run"]);
    assert_eq!(dry.code, Some(1));
    assert!(
        dry.err.contains("no/out.xml cannot be written"),
        "{}",
        dry.err
    );
}

#[test]
fn applies_the_rules_and_the_playlist() {
    let place = two();
    let rules = "[[times]]\nsource = 'a.xml'\nshift = '-1h'\n\
        [[playlist]]\nentry = 'ONE FHD'\nchannel = 'One.nl'\n\
        [[playlist]]\nentry = 'One +1'\nchannel = 'One.nl'\nshift = '1h'\n";
    let list = "#EXTM3U\n#EXTINF:-1 tvg-id=\"one\",ONE FHD\nhttp://me:hush@tv.example/1\n#EXTINF:-1,One +1\nhttp://x\n#EXTINF:-1,Radio\nhttp://x\n";
    std::fs::write(place.path("fix.toml"), rules).unwrap();
    std::fs::write(place.path("my.m3u"), list).unwrap();
    let answer = place.run(&[
        "merge", "a.xml", "b.xml", "-l", "my.m3u", "-r", "fix.toml", "-o", "a.xml", "--json",
    ]);
    assert_eq!((answer.code, answer.err.as_str()), (Some(0), ""));
    let json: serde_json::Value = serde_json::from_str(&answer.out).unwrap();
    assert_eq!(json["output"], "a.xml");
    assert_eq!(
        (json["channels"].as_u64(), json["programmes"].as_u64()),
        (Some(2), Some(6))
    );
    assert_eq!(json["guides"][1]["unlisted"], 1);
    assert_eq!(json["without_guide"], serde_json::json!(["Radio"]));
    let xml = place.read("a.xml");
    for part in [
        "<channel id=\"one\">\n    <display-name>One</display-name>\n    <display-name>One HD</display-name>\n    <display-name>ONE FHD</display-name>",
        "<programme start=\"20261225090000 +0000\" stop=\"20261225100000 +0000\" channel=\"one\">\n    <title>Tea",
        "<programme start=\"20261225100000 +0000\" stop=\"20261225110000 +0000\" channel=\"One +1\">\n    <title>Tea",
    ] {
        assert!(xml.contains(part), "{part}\n{xml}");
    }
    assert!(!xml.contains("Two") && !xml.contains("hush"));
}

#[test]
fn names_what_is_missing_also_when_quiet() {
    let whole = String::from_utf8(guide(
        &[],
        &[
            ("One", "1000", "1100", "Tea"),
            ("One", "1100", "1200", "Soup"),
        ],
    ))
    .unwrap();
    let cut = &whole[..whole.len() - 40];
    let odd = whole.replace("202612251100", "soon\u{1b}[2J\n");
    let place = Place::new(&[
        ("cut.xml", cut.as_bytes()),
        ("odd.xml", odd.as_bytes()),
        (
            "fix.toml",
            b"[[rename]]\nsource = 'cut.xml'\nchannel = '9'\nto = '1'\n",
        ),
    ]);
    let answer = place.run(&[
        "merge", "cut.xml", "odd.xml", "-r", "fix.toml", "-o", "o.xml", "-q",
    ]);
    assert_eq!(answer.code, Some(3));
    assert_eq!(
        answer.err,
        "guidemend: cut.xml: breaks off at line 8: it ends there. Everything before that was read\n\
         guidemend: cut.xml: left out 1 channel or programme that is not complete, line 7\n\
         guidemend: odd.xml: left out 1 programme with a start that is no time, such as \"soon[2J 00 +0000\", line 8\n\
         guidemend: fix.toml: [[rename]]: cut.xml has no channel 9\n"
    );
    assert!(place.read("o.xml").contains("Tea"));
}

#[test]
fn a_guide_without_programmes_is_named() {
    let place = two();
    std::fs::write(place.path("empty.xml"), "<tv></tv>").unwrap();
    for command in ["merge", "check", "propose"] {
        let mut arguments = vec![command, "empty.xml", "a.xml"];
        if command != "propose" {
            arguments.push("--quiet");
        }
        let answer = place.run(&arguments);
        assert_eq!(answer.code, Some(3), "{command}");
        assert_eq!(
            answer.err,
            "guidemend: empty.xml: has no programme that can be used\n"
        );
    }
}

#[test]
fn rules_that_do_nothing_are_named() {
    let place = two();
    std::fs::write(place.path("my.m3u"), "#EXTINF:0,One\n").unwrap();
    for (rules, reason, code) in [
        (
            "[[playlist]]\nentry = 'Six'\nchannel = 'One.nl'",
            "the playlist has no \"Six\"",
            3,
        ),
        (
            "[[prefer]]\nsource = 'a.xml'\nchannels = ['Two.nl']",
            "a.xml has no channel Two.nl",
            3,
        ),
        (
            "[[playlist]]\nentry = 'One'\nchannel = 'Nine.nl'",
            "no guide has a channel Nine.nl",
            1,
        ),
    ] {
        std::fs::write(place.path("fix.toml"), rules).unwrap();
        let answer = place.run(&[
            "merge", "a.xml", "b.xml", "-l", "my.m3u", "-r", "fix.toml", "-q",
        ]);
        assert_eq!(answer.code, Some(code), "{}", answer.err);
        assert!(answer.err.contains(reason), "{}", answer.err);
    }
}

#[test]
fn what_has_no_end_takes_no_programme_along() {
    for (mark, end) in [
        ("<!--", " x -->"),
        ("<![CDATA[", " x ]]>"),
        ("<?", " x ?>"),
        ("<!--", ""),
        ("<![CDATA[", ""),
        ("<?php", ""),
    ] {
        for between in [false, true] {
            let mut lines: Vec<String> = (0..3)
                .map(|at| format!("<programme start=\"2026122510{at}000 +0000\" channel=\"a\"><title>T{at}</title></programme>"))
                .collect();
            if between {
                lines.insert(1, format!("note {mark} here"));
            } else {
                lines[0] = lines[0].replace("T0", &format!("T0 {mark} here"));
            }
            let last = lines.len() - 1;
            lines[last] = lines[last].replace("T2", &format!("T2{end}"));
            let place = Place::new(&[(
                "a.xml",
                format!("<tv>\n{}\n</tv>", lines.join("\n")).as_bytes(),
            )]);
            let answer = place.run(&["merge", "a.xml"]);
            let count = answer.out.matches("<programme ").count();
            assert_eq!(
                count, 3,
                "{mark} {end} {between}\n{}{}",
                answer.out, answer.err
            );
        }
    }
}

#[test]
fn a_programme_without_a_title_is_told() {
    let place = Place::new(&[(
        "a.xml",
        b"<tv><programme start='202612251000 +0000' channel='a'/></tv>",
    )]);
    for command in ["merge", "check"] {
        let answer = place.run(&[command, "a.xml"]);
        assert!(
            (answer.out + &answer.err).contains("1 programme has no title, which XMLTV asks for")
        );
    }
}

#[test]
fn characters_that_cannot_be_read_are_counted() {
    let guide = b"<?xml version='1.0' encoding='Shift_JIS'?><tv><programme start='202612251000' channel='a'><title>a\xff</title></programme></tv>";
    let place = Place::new(&[("a.xml", guide)]);
    let answer = place.run(&["merge", "a.xml"]);
    assert_eq!(answer.code, Some(3));
    assert!(
        answer
            .err
            .contains("lost 1 character that its encoding does not have"),
        "{}",
        answer.err
    );
}

#[test]
fn entities_are_never_resolved_and_that_is_said() {
    let guide = |start: &str| {
        format!(
            "{start}<tv><programme start='202612251000' channel='a'><title>&b;</title></programme></tv>"
        )
    };
    for (start, code) in [
        ("<!DOCTYPE tv [<!ENTITY a 'ha'><!ENTITY b '&a;&a;'>]>", 3),
        ("<!DOCTYPE tv [<!ENTITY b SYSTEM 'a.xml'>]>", 3),
        ("", 0),
    ] {
        let place = Place::new(&[("a.xml", guide(start).as_bytes())]);
        let answer = place.run(&["merge", "a.xml"]);
        assert_eq!(answer.code, Some(code), "{}", answer.err);
        assert!(answer.out.contains("<title>&amp;b;</title>"));
        assert_eq!(
            answer
                .err
                .contains("defines entities, which are not resolved: 1 of them is there by name"),
            code == 3
        );
    }
}

#[test]
fn failing_leaves_the_old_guide() {
    let place = two();
    for (name, content) in [
        ("page.xml", &b"<html>404</html>"[..]),
        ("empty.xml", b"<tv></tv>"),
        ("packed.xml.xz", b"\xfd7zXZ\0"),
        ("bad.toml", b"[[times]]\nsource = 'a.xml'\nshfit = '1h'\n"),
        ("list.toml", b"[[playlist]]\nentry = 'a'\nchannel = 'b'\n"),
        ("no.m3u", b"#EXTM3U\n"),
        ("other.m3u", b"#EXTINF:0,Nine\nhttp://x\n"),
        ("out.xml", b"old"),
    ] {
        std::fs::write(place.path(name), content).unwrap();
    }
    for (arguments, code, reason) in [
        (
            &["a.xml", "page.xml"][..],
            1,
            "page.xml: it has no <tv> element",
        ),
        (&["a.xml", "gone.xml"], 1, "gone.xml cannot be read: "),
        (
            &["a.xml", "--rules", "out.xml"],
            2,
            "--output would replace the file of --rules",
        ),
        (
            &["a.xml", "--list", "./out.xml"],
            2,
            "--output would replace the file of --list",
        ),
        (&["packed.xml.xz"], 1, "packed.xml.xz is packed with xz"),
        (
            &["a.xml", "--max-size", "50"],
            1,
            "a.xml: it is larger than 50 bytes when it is unpacked. --max-size allows more",
        ),
        (
            &["a.xml", "--rules", "bad.toml"],
            2,
            "bad.toml: line 3: unknown field `shfit`",
        ),
        (
            &["a.xml", "--rules", "list.toml"],
            2,
            "--list has to name the playlist",
        ),
        (&["a.xml", "--list", "no.m3u"], 1, "no.m3u has no channels"),
        (&["a.xml", "--list", "other.m3u"], 1, "nothing was written"),
    ] {
        let mut all = vec!["merge", "--output", "out.xml"];
        all.extend(arguments);
        let answer = place.run(&all);
        assert_eq!(answer.code, Some(code), "{arguments:?}: {}", answer.err);
        assert!(answer.err.contains(reason), "{arguments:?}: {}", answer.err);
        assert_eq!(place.read("out.xml"), "old");
    }
    assert!(!place.names().iter().any(|name| name.starts_with('.')));
}

#[test]
fn packed_guides_go_in_and_out() {
    let place = two();
    let answer = place.run(&["merge", "a.xml", "-o", "a.xml.gz"]);
    assert_eq!(answer.code, Some(0), "{}", answer.err);
    let mut text = String::new();
    let file = std::fs::File::open(place.path("a.xml.gz")).unwrap();
    flate2::read::GzDecoder::new(file)
        .read_to_string(&mut text)
        .unwrap();
    assert!(text.ends_with("</tv>\n"));
    assert_eq!(place.run(&["merge", "a.xml.gz"]).out, text);
    let packed = std::fs::read(place.path("a.xml.gz")).unwrap();
    std::fs::write(place.path("cut.gz"), &packed[..packed.len() - 8]).unwrap();
    let answer = place.run(&["merge", "cut.gz"]);
    assert_eq!((answer.code, answer.out), (Some(3), text));
    assert!(
        answer.err.contains("the packed file is damaged"),
        "{}",
        answer.err
    );
}

#[cfg(unix)]
mod unix {
    use std::io::Write;
    use std::os::unix::process::ExitStatusExt;
    use std::process::{Child, Stdio};
    use std::time::{Duration, Instant};

    use super::*;

    /// A run that waits for the rest of its input, with its unfinished file there.
    fn waiting(place: &Place) -> Child {
        let mut command = place.command();
        command
            .args(["merge", "-", "-o", "out.xml"])
            .stdin(Stdio::piped())
            .stderr(Stdio::null());
        let mut child = command.spawn().unwrap();
        child.stdin.as_mut().unwrap().write_all(b"<tv>").unwrap();
        let start = Instant::now();
        while !place
            .names()
            .iter()
            .any(|name| name.starts_with(".out.xml.guidemend-"))
        {
            assert!(start.elapsed() < Duration::from_secs(100));
            std::thread::sleep(Duration::from_millis(5));
        }
        child
    }

    fn signal(child: &Child, name: &str) {
        let mut kill = std::process::Command::new("kill");
        assert!(
            kill.args([name, &child.id().to_string()])
                .status()
                .unwrap()
                .success()
        );
    }

    #[test]
    fn a_signal_leaves_nothing_behind() {
        for (name, number) in [("-INT", 2), ("-TERM", 15), ("-HUP", 1)] {
            let place = Place::new(&[("out.xml", b"old")]);
            let mut child = waiting(&place);
            // Waiting closes the input, and then the program would end by itself.
            let input = child.stdin.take();
            signal(&child, name);
            assert_eq!(child.wait().unwrap().code(), Some(128 + number));
            drop(input);
            assert_eq!(place.names(), ["out.xml"]);
            assert_eq!(place.read("out.xml"), "old");
        }
    }

    #[test]
    fn the_next_run_cleans_up_after_a_killed_one() {
        let place = two();
        let mut child = waiting(&place);
        child.kill().unwrap();
        assert_eq!(child.wait().unwrap().signal(), Some(9));
        // The file for the text can be there too, when its name was not taken away yet.
        assert!(place.names().len() >= 3, "{:?}", place.names());
        assert_eq!(
            place.run(&["merge", "a.xml", "-o", "out.xml"]).code,
            Some(0)
        );
        assert_eq!(place.names(), ["a.xml", "b.xml", "out.xml"]);
    }

    #[test]
    fn a_closed_pipe_is_the_end() {
        let place = two();
        let mut command = place.command();
        let mut child = command
            .args(["merge", "a.xml", "-q"])
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        drop(child.stdout.take());
        let output = child.wait_with_output().unwrap();
        assert_eq!((output.status.code(), output.stderr), (Some(0), Vec::new()));
    }
}
