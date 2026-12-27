#![no_main]

use guidemend::rules::SourceName;
use guidemend::{names, playlist, rules, text, time};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|bytes: &[u8]| {
    if let Ok(list) = playlist::read("a.m3u", bytes) {
        let known = [names::Known {
            id: "One.nl",
            names: vec!["One"],
        }];
        let index = names::Index::new(&known);
        for entry in &list.entries {
            _ = index.find(entry);
        }
    }
    let input = String::from_utf8_lossy(bytes);
    _ = rules::read(&input, &[SourceName::new("a.xml")]);
    if let Ok(read) = time::read(&input) {
        assert_eq!(
            time::read(&read.stamp.to_string()).map(|read| read.stamp),
            Ok(read.stamp)
        );
    }
    let shown = text::show(&input);
    assert!(shown.chars().all(text::is_visible));
});
