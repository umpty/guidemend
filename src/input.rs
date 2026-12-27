//! Opens guides and playlists, packed or not, and stops at a limit.

use std::fs::File;
use std::io::{self, BufReader, Cursor, Read};
use std::path::Path;

use flate2::bufread::MultiGzDecoder;

use crate::failure::{Failure, reason};
use crate::text::name;

const PACKED: [(&[u8], &str); 4] = [
    (b"\xfd7zXZ\0", "xz"),
    (b"BZh", "bzip2"),
    (b"PK\x03\x04", "zip"),
    (b"\x28\xb5\x2f\xfd", "zstd"),
];

#[derive(Debug, thiserror::Error)]
#[error("it is larger than {0} bytes when it is unpacked")]
struct TooLarge(u64);

/// Opens a file, or standard input for `-`. Reading fails once it gives more than
/// `most` bytes.
pub fn open(path: &Path, most: u64) -> Result<Box<dyn Read>, Failure> {
    let shown = name(&path.to_string_lossy());
    let failed =
        |error: &io::Error| Failure::Failed(format!("{shown} cannot be read: {}", reason(error)));
    let mut source: Box<dyn Read> = if path == Path::new("-") {
        Box::new(io::stdin().lock())
    } else {
        let file = File::open(path).map_err(|error| failed(&error))?;
        if file.metadata().is_ok_and(|about| about.is_dir()) {
            return Err(Failure::Failed(format!("{shown} is a directory")));
        }
        Box::new(file)
    };
    let mut start = Vec::new();
    source
        .by_ref()
        .take(6)
        .read_to_end(&mut start)
        .map_err(|error| failed(&error))?;
    if let Some((_, kind)) = PACKED.iter().find(|(mark, _)| start.starts_with(mark)) {
        return Err(Failure::Failed(format!(
            "{shown} is packed with {kind}, which is not read here. Unpack it first"
        )));
    }
    let is_gzip = start.starts_with(b"\x1f\x8b");
    let whole = Cursor::new(start).chain(source);
    let source: Box<dyn Read> = if is_gzip {
        Box::new(MultiGzDecoder::new(BufReader::with_capacity(
            64 * 1024,
            whole,
        )))
    } else {
        Box::new(whole)
    };
    Ok(Box::new(Limited {
        source,
        left: most,
        most,
    }))
}

struct Limited {
    source: Box<dyn Read>,
    left: u64,
    most: u64,
}

impl Read for Limited {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        let read = self.source.read(out)?;
        self.left = self
            .left
            .checked_sub(read as u64)
            .ok_or_else(|| io::Error::other(TooLarge(self.most)))?;
        Ok(read)
    }
}

/// Whether reading ended because what is in the file is damaged, so that what came
/// before it still counts. Any other fault is one of the disk, or the limit.
pub fn is_damage(error: &io::Error) -> bool {
    !is_too_large(error) && error.raw_os_error().is_none()
}

pub fn is_too_large(error: &io::Error) -> bool {
    error
        .get_ref()
        .is_some_and(|inner| inner.downcast_ref::<TooLarge>().is_some())
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use flate2::Compression;
    use flate2::write::GzEncoder;

    use super::*;

    fn pack(text: &[u8]) -> Vec<u8> {
        let mut packed = GzEncoder::new(Vec::new(), Compression::fast());
        packed.write_all(text).unwrap();
        packed.finish().unwrap()
    }

    fn read(bytes: &[u8], most: u64) -> io::Result<Vec<u8>> {
        let mut file = tempfile::NamedTempFile::new()?;
        file.write_all(bytes)?;
        let mut out = Vec::new();
        let mut source = open(file.path(), most).map_err(io::Error::other)?;
        source.read_to_end(&mut out)?;
        Ok(out)
    }

    #[test]
    fn unpacks_what_is_packed() {
        assert_eq!(read(b"<tv/>", 9).unwrap(), b"<tv/>");
        assert_eq!(read(b"", 9).unwrap(), b"");
        let twice = [pack(b"<tv>"), pack(b"</tv>")].concat();
        assert_eq!(read(&twice, 9).unwrap(), b"<tv></tv>");
    }

    #[test]
    fn stops_at_the_limit() {
        let error = read(&pack(&vec![0; 1 << 20]), 1 << 19).unwrap_err();
        assert!(is_too_large(&error) && !is_damage(&error));
        let error = read(b"0123456789", 9).unwrap_err();
        assert!(is_too_large(&error));
    }

    #[test]
    fn tells_damage_from_other_faults() {
        let packed = pack(&(0..=255).cycle().take(9000).collect::<Vec<u8>>());
        let error = read(&packed[..packed.len() / 2], 1 << 20).unwrap_err();
        assert!(is_damage(&error));
        assert!(!is_damage(&io::Error::from_raw_os_error(5)));
    }

    #[test]
    fn names_what_it_does_not_read() {
        let mut file = tempfile::NamedTempFile::new().unwrap();
        file.write_all(b"\xfd7zXZ\0rest").unwrap();
        for (path, reason) in [
            (file.path(), "is packed with xz"),
            (Path::new("/"), "/ "),
            (Path::new("no/such.xml"), "no/such.xml cannot be read: "),
        ] {
            let error = open(path, 9).err().unwrap().to_string();
            assert!(error.contains(reason), "{error}");
        }
    }
}
