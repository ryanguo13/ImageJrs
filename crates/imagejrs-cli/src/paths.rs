use std::{
    collections::HashMap,
    ffi::OsString,
    fs, io,
    path::{Component, Path, PathBuf},
};

use same_file::Handle;

use crate::{job_io, Diagnostic, Input};

pub(crate) struct InputPlan {
    pub source: Result<PathBuf, Diagnostic>,
    pub csv: Result<Option<PathBuf>, Diagnostic>,
}

struct Location {
    path: PathBuf,
    file: Option<Handle>,
    directory_or_special_file: bool,
}

impl Location {
    fn inspect(path: &Path) -> io::Result<Self> {
        let mut candidate = path.to_owned();
        for _ in 0..40 {
            let missing = match fs::canonicalize(&candidate) {
                Ok(path) => {
                    let is_file = fs::metadata(&path)?.is_file();
                    return Ok(Self {
                        file: if is_file {
                            Some(Handle::from_path(&path)?)
                        } else {
                            None
                        },
                        path,
                        directory_or_special_file: !is_file,
                    });
                }
                Err(error) if error.kind() == io::ErrorKind::NotFound => error,
                Err(error) => return Err(error),
            };

            // Canonicalization follows existing aliases. Resolve dangling leaf
            // symlinks too, so creating a CSV cannot populate a missing input.
            match fs::symlink_metadata(&candidate) {
                Ok(metadata) if metadata.is_symlink() => {
                    let target = fs::read_link(&candidate)?;
                    candidate = candidate
                        .parent()
                        .ok_or_else(|| invalid_path("expected a parent directory"))?
                        .join(target);
                }
                Ok(_) => return Err(missing),
                Err(error) if error.kind() == io::ErrorKind::NotFound => {
                    let name = candidate
                        .file_name()
                        .ok_or_else(|| invalid_path("expected a filename"))?;
                    let parent = fs::canonicalize(
                        candidate
                            .parent()
                            .ok_or_else(|| invalid_path("expected a parent directory"))?,
                    )?;
                    return Ok(Self {
                        path: parent.join(name),
                        file: None,
                        directory_or_special_file: false,
                    });
                }
                Err(error) => return Err(error),
            }
        }
        Err(invalid_path("too many symbolic links"))
    }

    fn path_key(&self) -> OsString {
        #[cfg(any(windows, target_os = "macos"))]
        {
            // Treat case-only differences conservatively on platforms with
            // case-insensitive volumes, even before either entry exists.
            self.path.to_string_lossy().to_uppercase().into()
        }
        #[cfg(not(any(windows, target_os = "macos")))]
        self.path.as_os_str().to_owned()
    }
}

pub(crate) fn plan(job: &Path, inputs: &[Input]) -> Result<Vec<InputPlan>, Diagnostic> {
    let base = job
        .parent()
        .ok_or_else(|| job_io(job, invalid_path("expected a parent directory")))?;
    let (mut plans, locations): (Vec<_>, Vec<_>) = inputs
        .iter()
        .map(|input| {
            let source = job_path(base, &input.path, "input_path");
            let mut location = None;
            let csv = input
                .csv
                .as_deref()
                .map(|label| {
                    let path = job_path(base, label, "csv_path")?;
                    let checked = Location::inspect(&path)
                        .map_err(|error| path_error("csv_path", label, error))?;
                    if checked.directory_or_special_file {
                        return Err(path_error(
                            "csv_path",
                            label,
                            invalid_path("expected a regular output file"),
                        ));
                    }
                    location = Some(checked);
                    Ok(path)
                })
                .transpose();
            (InputPlan { source, csv }, location)
        })
        .unzip();

    if locations.iter().all(Option::is_none) {
        return Ok(plans);
    }

    let mut output_paths = HashMap::new();
    let mut output_files = HashMap::new();
    for (index, location) in locations.iter().enumerate() {
        if let Some(location) = location {
            output_paths
                .entry(location.path_key())
                .or_insert_with(Vec::new)
                .push(index);
            if let Some(file) = &location.file {
                output_files
                    .entry(file)
                    .or_insert_with(Vec::new)
                    .push(index);
            }
        }
    }

    for indexes in output_paths.values().chain(output_files.values()) {
        if indexes.len() > 1 {
            for &index in indexes {
                let label = inputs[index].csv.as_deref().unwrap_or_default();
                plans[index].csv = Err(Diagnostic::new(
                    "csv_conflict",
                    format!("CSV target {label:?} is shared by multiple inputs"),
                ));
            }
        }
    }

    let mut protected_matches = vec![None; inputs.len()];
    let mut protect = |path: &Path, location: Location| {
        let by_path = output_paths.get(&location.path_key());
        let by_file = location
            .file
            .as_ref()
            .and_then(|file| output_files.get(file));
        for &index in by_path.into_iter().chain(by_file).flatten() {
            // Input order controls which named input is cited when one file
            // has multiple aliases. A shared target takes precedence.
            protected_matches[index].get_or_insert_with(|| path.to_owned());
        }
    };

    // Collect matches before mutating the plans and before writing any CSV.
    protect(
        job,
        Location::inspect(job).map_err(|error| job_io(job, error))?,
    );
    for path in plans.iter().filter_map(|plan| plan.source.as_deref().ok()) {
        if let Ok(location) = Location::inspect(path) {
            protect(path, location);
        }
    }
    for (index, protected) in protected_matches.into_iter().enumerate() {
        if let Some(path) = protected {
            if plans[index].csv.is_ok() {
                let label = inputs[index].csv.as_deref().unwrap_or_default();
                plans[index].csv = Err(Diagnostic::new(
                    "csv_protected",
                    format!(
                        "CSV target {label:?} aliases protected file {}",
                        path.display()
                    ),
                ));
            }
        }
    }
    Ok(plans)
}

fn job_path(base: &Path, label: &str, code: &'static str) -> Result<PathBuf, Diagnostic> {
    let path = Path::new(label);
    let error = |error| path_error(code, label, error);
    if label.is_empty() || label.contains('\0') {
        return Err(error(invalid_path("expected a nonempty local path")));
    }
    if !path.is_absolute()
        && (path.has_root() || matches!(path.components().next(), Some(Component::Prefix(_))))
    {
        return Err(error(invalid_path(
            "expected a fully qualified or job-relative path",
        )));
    }
    #[cfg(windows)]
    if !is_windows_file_path(path) {
        return Err(error(invalid_path("expected a regular Windows file path")));
    }
    std::path::absolute(base.join(path)).map_err(error)
}

#[cfg(windows)]
fn is_windows_file_path(path: &Path) -> bool {
    use std::path::Prefix;

    path.components().all(|component| match component {
        Component::Prefix(prefix) => matches!(
            prefix.kind(),
            Prefix::Disk(_)
                | Prefix::VerbatimDisk(_)
                | Prefix::UNC(_, _)
                | Prefix::VerbatimUNC(_, _)
        ),
        Component::Normal(name) => {
            let name = name.to_string_lossy();
            let stem = name
                .split('.')
                .next()
                .unwrap_or_default()
                .trim_end_matches(' ');
            let upper = stem.to_ascii_uppercase();
            let device = matches!(
                upper.as_str(),
                "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
            ) || upper
                .strip_prefix("COM")
                .or_else(|| upper.strip_prefix("LPT"))
                .is_some_and(|suffix| {
                    matches!(
                        suffix,
                        "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
                    )
                });
            !device && !name.contains(':') && !name.ends_with(['.', ' '])
        }
        _ => true,
    })
}

fn path_error(code: &'static str, label: &str, error: io::Error) -> Diagnostic {
    Diagnostic::new(code, format!("{label:?}: {error}"))
}

fn invalid_path(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message)
}
