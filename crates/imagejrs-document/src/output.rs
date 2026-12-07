use std::{
    fs::{self, File},
    io,
    path::Path,
};

use same_file::Handle;
use tempfile::NamedTempFile;

use crate::{absolute_path, invalid_path, io_error, DocumentError};

pub(super) fn replace(
    destination: &Path,
    source: &Path,
    write: impl FnOnce(&mut File) -> io::Result<()>,
) -> Result<(), DocumentError> {
    replace_protecting(destination, [source], write)
}

pub(super) fn replace_protecting<'a>(
    destination: &Path,
    sources: impl IntoIterator<Item = &'a Path>,
    write: impl FnOnce(&mut File) -> io::Result<()>,
) -> Result<(), DocumentError> {
    stage_and_persist(
        destination,
        |resolved_destination| {
            for source in sources {
                protect_source(source, resolved_destination)?;
            }
            Ok(())
        },
        write,
    )
}

/// Atomically write and persist to `destination`, intentionally overwriting an existing regular file.
pub(super) fn write_atomic_overwrite(
    destination: &Path,
    write: impl FnOnce(&mut File) -> io::Result<()>,
) -> Result<(), DocumentError> {
    stage_and_persist(destination, ensure_regular_or_missing, write)
}

fn stage_and_persist(
    destination: &Path,
    check_destination: impl FnOnce(&Path) -> Result<(), DocumentError>,
    write: impl FnOnce(&mut File) -> io::Result<()>,
) -> Result<(), DocumentError> {
    let destination = absolute_path(destination)?;
    let parent = destination
        .parent()
        .filter(|_| destination.file_name().is_some())
        .ok_or_else(|| invalid_path(&destination, "expected an output filename"))?;
    let mut staged = NamedTempFile::new_in(parent)
        .map_err(|error| io_error("create temporary output for", &destination, error))?;
    write(staged.as_file_mut())
        .and_then(|()| staged.as_file().sync_all())
        .map_err(|error| io_error("write temporary output for", &destination, error))?;
    check_destination(&destination)?;
    staged
        .persist(&destination)
        .map_err(|error| io_error("replace", &destination, error.error))?;
    Ok(())
}

fn ensure_regular_or_missing(destination: &Path) -> Result<(), DocumentError> {
    match fs::metadata(destination) {
        Ok(metadata) if !metadata.is_file() => {
            Err(invalid_path(destination, "expected a regular output file"))
        }
        Ok(_) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(io_error("check output path", destination, error)),
    }
}

fn protect_source(source: &Path, destination: &Path) -> Result<(), DocumentError> {
    let source_handle =
        Handle::from_path(source).map_err(|error| io_error("check source TIFF", source, error))?;
    ensure_regular_or_missing(destination)?;
    match Handle::from_path(destination) {
        Ok(destination_handle) if destination_handle == source_handle => {
            Err(DocumentError::SourceDestination(destination.to_owned()))
        }
        Ok(_) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(io_error("check output path", destination, error)),
    }
}

#[cfg(test)]
mod tests {
    use super::replace;
    use crate::DocumentError;
    use std::{fs, io, io::Write};

    #[test]
    fn interrupted_write_keeps_existing_output_and_source() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("source.tif");
        let destination = dir.path().join("output.csv");
        fs::write(&source, b"source data").unwrap();
        fs::write(&destination, b"complete previous output").unwrap();
        let error = replace(&destination, &source, |file| {
            file.write_all(b"new partial output")?;
            Err(io::Error::new(
                io::ErrorKind::Interrupted,
                "injected write interruption",
            ))
        })
        .unwrap_err();

        assert!(matches!(error, DocumentError::Io { error, .. }
            if error.kind() == io::ErrorKind::Interrupted));
        assert_eq!(fs::read(&destination).unwrap(), b"complete previous output");
        assert_eq!(fs::read(&source).unwrap(), b"source data");
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 2);
    }

    #[cfg(windows)]
    #[test]
    fn refused_atomic_replace_keeps_existing_output_and_source() {
        use std::os::windows::fs::OpenOptionsExt;

        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("source.tif");
        let destination = dir.path().join("session.json");
        fs::write(&source, b"source data").unwrap();
        fs::write(&destination, b"complete previous session").unwrap();
        const FILE_SHARE_READ: u32 = 1;
        let lock = fs::OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ)
            .open(&destination)
            .unwrap();

        let error = replace(&destination, &source, |file| {
            file.write_all(b"staged session")
        })
        .unwrap_err();
        assert!(
            matches!(
                error,
                DocumentError::Io {
                    action: "replace",
                    ..
                }
            ),
            "{error}"
        );
        assert_eq!(
            fs::read(&destination).unwrap(),
            b"complete previous session"
        );
        assert_eq!(fs::read(&source).unwrap(), b"source data");
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 2);

        drop(lock);
        replace(&destination, &source, |file| {
            file.write_all(b"staged session")
        })
        .unwrap();
        assert_eq!(fs::read(&destination).unwrap(), b"staged session");
    }
}
