//! Puts a file in place in one step, so that a reader sees the old or the new one.

use std::fs::{self, File, OpenOptions};
use std::io::{self, BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};

use flate2::Compression;
use flate2::write::GzEncoder;
use tempfile::NamedTempFile;

use crate::failure::Failure;
use crate::text::name as shown;

/// The unfinished file, for a signal to remove.
static UNFINISHED: Mutex<Option<PathBuf>> = Mutex::new(None);

/// Ends the program without the half of a file that it was writing. The lock is held
/// until the end, so that the file cannot be put in place anymore.
pub fn stop(code: i32) -> ! {
    let mut unfinished = lock();
    if let Some(path) = unfinished.take() {
        _ = fs::remove_file(path);
    }
    std::process::exit(code)
}

fn lock() -> MutexGuard<'static, Option<PathBuf>> {
    UNFINISHED.lock().unwrap_or_else(PoisonError::into_inner)
}

const UNNAMED: &str = ".guidemend-text-";

/// A file that has no name, so that nothing of it is left however the program ends.
/// Where the system can only take the name away afterwards, a signal waits for that.
pub fn unnamed(directory: &Path) -> io::Result<File> {
    if cfg!(unix) {
        let _held = lock();
        let mut builder = tempfile::Builder::new();
        let named = builder
            .prefix(UNNAMED)
            .suffix(".tmp")
            .tempfile_in(directory)?;
        let (file, path) = named.into_parts();
        // The next run may have taken it for a leftover already.
        _ = path.close();
        return Ok(file);
    }
    tempfile::tempfile_in(directory)
}

enum Target {
    /// Written next to the file, and then renamed over it.
    File(NamedTempFile, PathBuf),
    /// Standard output, or a pipe or device.
    Stream(Box<dyn Write>),
}

/// Where the merged guide goes.
pub struct Output {
    name: String,
    directory: PathBuf,
    target: Target,
    is_packed: bool,
}

impl Output {
    /// Opens the output, or standard output for none and for `-`.
    pub fn open(path: Option<&Path>) -> Result<Self, Failure> {
        let Some(path) = path.filter(|path| *path != Path::new("-")) else {
            return Ok(Self {
                name: "the output".to_owned(),
                directory: std::env::temp_dir(),
                target: Target::Stream(Box::new(io::stdout().lock())),
                is_packed: false,
            });
        };
        let name = shown(&path.to_string_lossy());
        let failed = |error: io::Error| Failure::writing(&name, &error);
        let is_packed = path
            .extension()
            .is_some_and(|end| end.eq_ignore_ascii_case("gz"));
        // A link stays a link: what it points to is replaced.
        let path = fs::canonicalize(path).unwrap_or_else(|_| target_of(path));
        let about = fs::metadata(&path).ok();
        if about.as_ref().is_some_and(fs::Metadata::is_dir) {
            return Err(Failure::Failed(format!("{name} is a directory")));
        }
        if about.as_ref().is_some_and(|about| !about.is_file()) {
            let stream = OpenOptions::new().write(true).open(&path).map_err(failed)?;
            return Ok(Self {
                name,
                directory: std::env::temp_dir(),
                target: Target::Stream(Box::new(stream)),
                is_packed,
            });
        }
        let parent = path
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty());
        let directory = parent.unwrap_or(Path::new(".")).to_owned();
        let prefix = prefix(&path);
        remove_leftovers(&directory, &prefix);
        remove_leftovers(&directory, UNNAMED);
        let mut builder = tempfile::Builder::new();
        builder.prefix(&prefix).suffix(".tmp");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            // What a new file gets, less what the umask of the user takes away.
            builder.permissions(fs::Permissions::from_mode(0o666));
        }
        let file = builder.tempfile_in(&directory).map_err(failed)?;
        _ = file.as_file().try_lock();
        *lock() = Some(file.path().to_owned());
        if let Some(about) = &about {
            file.as_file()
                .set_permissions(about.permissions())
                .map_err(failed)?;
            keep_owner(file.path(), about);
        }
        Ok(Self {
            name,
            directory,
            target: Target::File(file, path),
            is_packed,
        })
    }

    /// Where there is room for as much as is going to be written.
    pub fn directory(&self) -> &Path {
        &self.directory
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    /// Lets `fill` write, and puts the file in place when all of it is on the disk.
    pub fn write<T>(
        self,
        fill: impl FnOnce(&mut dyn Write, &str) -> Result<T, Failure>,
    ) -> Result<T, Failure> {
        let name = self.name;
        let failed = |error: io::Error| Failure::writing(&name, &error);
        match self.target {
            Target::Stream(stream) => {
                pass(stream, self.is_packed, &name, fill).map(|(_, done)| done)
            }
            Target::File(unfinished, path) => {
                let (unfinished, done) = pass(unfinished, self.is_packed, &name, fill)?;
                unfinished.as_file().sync_all().map_err(failed)?;
                let mut still_unfinished = lock();
                unfinished
                    .persist(&path)
                    .map_err(|error| failed(error.error))?;
                *still_unfinished = None;
                drop(still_unfinished);
                sync_directory(&self.directory);
                Ok(done)
            }
        }
    }
}

fn pass<W: Write, T>(
    inner: W,
    is_packed: bool,
    name: &str,
    fill: impl FnOnce(&mut dyn Write, &str) -> Result<T, Failure>,
) -> Result<(W, T), Failure> {
    let failed = |error: io::Error| Failure::writing(name, &error);
    if is_packed {
        let mut packed = BufWriter::new(GzEncoder::new(inner, Compression::default()));
        let done = fill(&mut packed, name)?;
        let packed = packed
            .into_inner()
            .map_err(|error| failed(error.into_error()))?;
        return Ok((packed.finish().map_err(failed)?, done));
    }
    let mut plain = BufWriter::with_capacity(256 * 1024, inner);
    let done = fill(&mut plain, name)?;
    plain.flush().map_err(failed)?;
    let inner = plain
        .into_inner()
        .map_err(|error| failed(error.into_error()))?;
    Ok((inner, done))
}

/// What a link points to when that does not exist yet.
fn target_of(path: &Path) -> PathBuf {
    const MOST_LINKS: usize = 40;
    let mut path = path.to_owned();
    for _ in 0..MOST_LINKS {
        let Ok(target) = fs::read_link(&path) else {
            break;
        };
        path = path.parent().unwrap_or(Path::new("")).join(target);
    }
    path
}

fn prefix(path: &Path) -> String {
    let name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned());
    format!(".{}.guidemend-", name.unwrap_or_default())
}

/// Removes what a run that was killed left behind. A run that is still busy holds
/// a lock on its file.
fn remove_leftovers(directory: &Path, prefix: &str) {
    let Ok(entries) = fs::read_dir(directory) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        let is_leftover = name.starts_with(prefix) && name.ends_with(".tmp");
        if !is_leftover || !entry.file_type().is_ok_and(|kind| kind.is_file()) {
            continue;
        }
        let is_free = File::open(entry.path()).is_ok_and(|file| file.try_lock().is_ok());
        if is_free {
            _ = fs::remove_file(entry.path());
        }
    }
}

#[cfg(unix)]
fn keep_owner(path: &Path, about: &fs::Metadata) {
    use std::os::unix::fs::{MetadataExt, chown};
    let own = fs::metadata(path);
    if own.is_ok_and(|own| (own.uid(), own.gid()) != (about.uid(), about.gid())) {
        _ = chown(path, Some(about.uid()), Some(about.gid()));
        // A change of owner takes special bits away, and never gives more rights.
        _ = fs::set_permissions(path, about.permissions());
    }
}

#[cfg(not(unix))]
fn keep_owner(_: &Path, _: &fs::Metadata) {}

fn sync_directory(directory: &Path) {
    if cfg!(unix) {
        _ = File::open(directory).and_then(|directory| directory.sync_all());
    }
}

#[cfg(test)]
mod tests {
    use std::io::Read;

    use super::*;

    fn write(path: &Path, text: &str) -> Result<(), Failure> {
        Output::open(Some(path))?.write(|out, name| {
            out.write_all(text.as_bytes())
                .map_err(|error| Failure::writing(name, &error))
        })
    }

    fn names(directory: &Path) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(directory)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }

    #[test]
    fn replaces_in_one_step_or_not_at_all() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("guide.xml");
        write(&path, "old").unwrap();
        let failed: Result<(), Failure> = Output::open(Some(&path)).unwrap().write(|out, _| {
            out.write_all(b"half").unwrap();
            Err(Failure::Failed("no".to_owned()))
        });
        assert!(failed.is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), "old");
        assert_eq!(names(directory.path()), ["guide.xml"]);
        write(&path, "new").unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "new");
    }

    #[test]
    fn packs_what_is_called_gz() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("guide.xml.GZ");
        write(&path, "text").unwrap();
        let mut text = String::new();
        flate2::read::GzDecoder::new(File::open(&path).unwrap())
            .read_to_string(&mut text)
            .unwrap();
        assert_eq!(text, "text");
    }

    #[test]
    fn removes_what_a_killed_run_left() {
        let directory = tempfile::tempdir().unwrap();
        let inside = |name: &str| directory.path().join(name);
        fs::write(inside(".guide.xml.guidemend-abc.tmp"), "half").unwrap();
        fs::write(inside(".guidemend-text-abc.tmp"), "half").unwrap();
        fs::write(inside(".other.xml.guidemend-abc.tmp"), "half").unwrap();
        let busy = Output::open(Some(&inside("guide.xml"))).unwrap();
        write(&inside("guide.xml"), "x").unwrap();
        assert_eq!(
            names(directory.path()).len(),
            3,
            "{:?}",
            names(directory.path())
        );
        busy.write(|_, _| Ok(())).unwrap();
        assert_eq!(
            names(directory.path()),
            [".other.xml.guidemend-abc.tmp", "guide.xml"]
        );
        assert_eq!(fs::read_to_string(inside("guide.xml")).unwrap(), "");
    }

    #[cfg(unix)]
    #[test]
    fn keeps_permissions_and_links() {
        use std::os::unix::fs::{PermissionsExt, symlink};
        let directory = tempfile::tempdir().unwrap();
        let (file, link) = (
            directory.path().join("real.xml"),
            directory.path().join("link.xml"),
        );
        fs::write(&file, "old").unwrap();
        fs::set_permissions(&file, fs::Permissions::from_mode(0o640)).unwrap();
        symlink("real.xml", &link).unwrap();
        write(&link, "new").unwrap();
        assert!(fs::symlink_metadata(&link).unwrap().is_symlink());
        assert_eq!(fs::read_to_string(&file).unwrap(), "new");
        assert_eq!(
            fs::metadata(&file).unwrap().permissions().mode() & 0o777,
            0o640
        );
        fs::remove_file(&file).unwrap();
        write(&link, "again").unwrap();
        assert!(fs::symlink_metadata(&link).unwrap().is_symlink());
        assert_eq!(fs::read_to_string(&file).unwrap(), "again");
        let error = write(directory.path(), "x").unwrap_err().to_string();
        assert!(error.ends_with("is a directory"));
        assert!(write(&directory.path().join("no/guide.xml"), "x").is_err());
        write(Path::new("/dev/null"), "x").unwrap();
    }

    /// Needs a user with a second group, as those of the workers are.
    #[cfg(unix)]
    #[test]
    fn keeps_the_group() {
        use std::os::unix::fs::{MetadataExt, chown};
        let groups = std::process::Command::new("id").arg("-G").output().unwrap();
        let groups = String::from_utf8(groups.stdout).unwrap();
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("guide.xml");
        fs::write(&path, "old").unwrap();
        let first = fs::metadata(&path).unwrap().gid();
        let mut groups = groups
            .split_whitespace()
            .map(|group| group.parse::<u32>().unwrap());
        if let Some(other) = groups.find(|group| *group != first) {
            chown(&path, None, Some(other)).unwrap();
            write(&path, "new").unwrap();
            assert_eq!(fs::metadata(&path).unwrap().gid(), other);
        }
    }
}
