use std::fmt::Write as _;
use std::fs;
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};

use tempfile::TempDir;

/// A directory with files in which the program runs.
pub(crate) struct Place {
    directory: TempDir,
}

#[derive(Debug)]
pub(crate) struct Answer {
    pub(crate) code: Option<i32>,
    pub(crate) out: String,
    pub(crate) err: String,
}

impl Place {
    pub(crate) fn new(files: &[(&str, &[u8])]) -> Self {
        let place = Self {
            directory: tempfile::tempdir().unwrap(),
        };
        for (name, content) in files {
            fs::write(place.path(name), content).unwrap();
        }
        place
    }

    pub(crate) fn path(&self, name: &str) -> PathBuf {
        self.directory.path().join(name)
    }

    pub(crate) fn read(&self, name: &str) -> String {
        fs::read_to_string(self.path(name)).unwrap()
    }

    pub(crate) fn names(&self) -> Vec<String> {
        let entries = fs::read_dir(self.directory.path()).unwrap();
        let mut names: Vec<String> = entries
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }

    pub(crate) fn command(&self) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_guidemend"));
        command
            .current_dir(self.directory.path())
            .env("TZ", "UTC")
            .stdin(Stdio::null());
        command
    }

    pub(crate) fn run(&self, arguments: &[&str]) -> Answer {
        self.run_with(arguments, b"")
    }

    pub(crate) fn run_with(&self, arguments: &[&str], input: &[u8]) -> Answer {
        let mut command = self.command();
        command
            .args(arguments)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = command.spawn().unwrap();
        // The program may refuse before it reads anything.
        _ = child.stdin.take().unwrap().write_all(input);
        let output = child.wait_with_output().unwrap();
        Answer {
            code: output.status.code(),
            out: String::from_utf8(output.stdout).unwrap(),
            err: String::from_utf8(output.stderr).unwrap(),
        }
    }
}

/// A guide with these channels, and programmes as channel, start, stop and title.
/// Times are on 2026-12-25 in UTC, as hours and minutes.
pub(crate) fn guide(channels: &[(&str, &str)], programmes: &[(&str, &str, &str, &str)]) -> Vec<u8> {
    let mut xml = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE tv SYSTEM \"xmltv.dtd\">\n<tv>\n",
    );
    for (id, name) in channels {
        writeln!(
            xml,
            "  <channel id=\"{id}\">\n    <display-name>{name}</display-name>\n  </channel>"
        )
        .unwrap();
    }
    for (channel, start, stop, title) in programmes {
        writeln!(xml, "  <programme start=\"20261225{start}00 +0000\" stop=\"20261225{stop}00 +0000\" channel=\"{channel}\">\n    <title>{title}</title>\n  </programme>").unwrap();
    }
    xml.push_str("</tv>\n");
    xml.into_bytes()
}
