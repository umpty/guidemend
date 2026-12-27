#![no_main]

use guidemend::collect::{Keep, collect};
use guidemend::merge::{select, targets, write};
use guidemend::rules::{Rules, SourceName};
use libfuzzer_sys::fuzz_target;

/// What is written for a guide, and whether something in it was repaired.
fn merge(bytes: &[u8]) -> Option<(Vec<u8>, bool)> {
    let directory = std::env::temp_dir();
    let rules = Rules::default();
    let names = [SourceName::new("a.xml")];
    let mut guides = collect(&names, &rules, Keep::Text(&directory), |_| Ok(bytes)).ok()?;
    let faults = &guides.sources[0].faults;
    let is_repaired = faults.repairs != Default::default()
        || faults.foreign + faults.stray + faults.unreadable + faults.incomplete.count > 0
        || faults.cut.is_some();
    let targets = targets(&guides, &rules, None).expect("there is no playlist");
    let selection = select(&guides, &rules, &targets.all);
    let mut out = Vec::new();
    write(
        &mut guides,
        &selection,
        &targets.all,
        &rules,
        &mut out,
        "out",
    )
    .expect("it is memory");
    Some((out, is_repaired))
}

// Whatever comes in, what goes out is read by a strict parser, and is the same when
// it is merged once more.
fuzz_target!(|bytes: &[u8]| {
    let Some((once, _)) = merge(bytes) else {
        return;
    };
    let text = std::str::from_utf8(&once).expect("it is UTF-8");
    let mut reader = quick_xml::Reader::from_str(text);
    let mut depth = 0;
    loop {
        match reader
            .read_event()
            .unwrap_or_else(|error| panic!("{error}\n{text}"))
        {
            quick_xml::events::Event::Start(tag) => {
                tag.attributes()
                    .for_each(|attribute| _ = attribute.expect("attributes are right"));
                depth += 1;
            }
            quick_xml::events::Event::Empty(tag) => {
                tag.attributes()
                    .for_each(|attribute| _ = attribute.expect("attributes are right"));
            }
            quick_xml::events::Event::End(_) => depth -= 1,
            quick_xml::events::Event::Eof => break,
            _ => {}
        }
    }
    assert_eq!(depth, 0);
    let (twice, is_repaired) = merge(&once).expect("it is a guide");
    assert!(!is_repaired, "{text}");
    assert_eq!(text, String::from_utf8_lossy(&twice));
});
