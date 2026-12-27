use crate::run::Place;

#[test]
fn every_page_names_the_exit_codes_or_the_fields() {
    let place = Place::new(&[]);
    for (arguments, words) in [
        (
            &["--help"][..],
            &["Exit codes:", "guidemend merge first.xml"][..],
        ),
        (&["-h"], &["Usage: guidemend <COMMAND>"]),
        (
            &["merge", "--help"],
            &["[[times]]", "without_guide", "--max-size <SIZE>"],
        ),
        (&["man"], &["guidemend", "SUBCOMMANDS"]),
        (&["man", "merge"], &["trim\\-overlaps"]),
        (&["completions", "bash"], &["complete -F _guidemend"]),
        (
            &["--version"],
            &[concat!("guidemend ", env!("CARGO_PKG_VERSION"), "\n")],
        ),
    ] {
        let answer = place.run(arguments);
        assert_eq!(
            (answer.code, answer.err.as_str()),
            (Some(0), ""),
            "{arguments:?}"
        );
        for word in words {
            assert!(
                answer.out.contains(word),
                "{arguments:?}: {word}\n{}",
                answer.out
            );
        }
    }
}

#[test]
fn wrong_usage_says_what_was_wrong() {
    let place = Place::new(&[("a.xml", b"<tv/>")]);
    for (arguments, words) in [
        (&[][..], "Usage: guidemend <COMMAND>"),
        (&["merge"], "<GUIDE>..."),
        (&["mrege"], "'merge'"),
        (&["merge", "a.xml", "--ouput", "b"], "'--output"),
        (
            &["merge", "a.xml", "--max-size", "big"],
            "is not a size such as",
        ),
        (&["merge", "a.xml", "a.xml"], "a.xml is given twice"),
        (
            &["merge", "-", "--rules", "-"],
            "standard input can be read only once",
        ),
        (&["merge", "a.xml", "--json"], "--output has to name a file"),
        (
            &["merge", "a.xml", "--quiet", "--verbose"],
            "cannot be used with",
        ),
    ] {
        let answer = place.run(arguments);
        assert_eq!(
            (answer.code, answer.out.as_str()),
            (Some(2), ""),
            "{arguments:?}"
        );
        assert!(answer.err.contains(words), "{arguments:?}: {}", answer.err);
    }
}
