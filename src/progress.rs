//! Says how far reading is, on a terminal and only when it takes a while.

use std::cell::Cell;
use std::io::{self, IsTerminal, Read, Write};
use std::time::{Duration, Instant};

use crate::text::name as shown;

const FIRST: Duration = Duration::from_millis(700);
const EVERY: Duration = Duration::from_millis(200);

pub struct Progress {
    next: Option<Cell<Instant>>,
    has_line: Cell<bool>,
}

impl Progress {
    pub fn start() -> Self {
        let next = io::stderr()
            .is_terminal()
            .then(|| Cell::new(Instant::now() + FIRST));
        Self {
            next,
            has_line: Cell::new(false),
        }
    }

    pub fn watch<'a>(&'a self, name: &str, source: Box<dyn Read>) -> impl Read + use<'a> {
        Watched {
            progress: self,
            name: shown(name),
            source,
            read: 0,
        }
    }

    fn show(&self, name: &str, read: u64) {
        let Some(next) = &self.next else { return };
        let now = Instant::now();
        if now >= next.get() {
            next.set(now + EVERY);
            self.has_line.set(true);
            _ = write!(
                io::stderr(),
                "\r\u{1b}[Kreading {name}, {} MB",
                read / 1_000_000
            );
        }
    }
}

impl Drop for Progress {
    fn drop(&mut self) {
        if self.has_line.get() {
            _ = write!(io::stderr(), "\r\u{1b}[K");
        }
    }
}

struct Watched<'a> {
    progress: &'a Progress,
    name: String,
    source: Box<dyn Read>,
    read: u64,
}

impl Read for Watched<'_> {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        let read = self.source.read(out)?;
        self.read += read as u64;
        self.progress.show(&self.name, self.read);
        Ok(read)
    }
}
