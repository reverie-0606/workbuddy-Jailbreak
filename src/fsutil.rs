//! Filesystem helpers: atomic UTF-8 writes, path-aware error messages.

use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

pub type Result<T> = std::result::Result<T, Error>;

/// Error type that always carries the offending path.
#[derive(Debug)]
pub struct Error {
    pub path: PathBuf,
    pub action: &'static str,
    pub source: io::Error,
}

impl Error {
    fn new(path: &Path, action: &'static str, source: io::Error) -> Self {
        Error {
            path: path.to_path_buf(),
            action,
            source,
        }
    }
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{} failed for {}: {}",
            self.action,
            self.path.display(),
            self.source
        )
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(&self.source)
    }
}

/// Read a UTF-8 text file. Errors name the path.
pub fn read_to_string(path: &Path) -> Result<String> {
    fs::read_to_string(path).map_err(|e| Error::new(path, "read", e))
}

/// Read a UTF-8 text file, returning `None` when it does not exist.
/// Any other failure (permissions, invalid UTF-8) still surfaces.
pub fn read_to_string_opt(path: &Path) -> Result<Option<String>> {
    match fs::read_to_string(path) {
        Ok(s) => Ok(Some(s)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(Error::new(path, "read", e)),
    }
}

/// Write `data` atomically: write to `<path>.wbtmp`, then rename over `path`.
///
/// The rename is the commit point, so a crash mid-write leaves the original
/// file intact rather than a truncated one.
pub fn write_atomic(path: &Path, data: &str) -> Result<()> {
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    if !parent.as_os_str().is_empty() {
        ensure_dir(parent)?;
    }

    let mut tmp_name = path.file_name().unwrap_or_default().to_os_string();
    tmp_name.push(".wbtmp");
    let tmp = path.with_file_name(tmp_name);

    {
        let mut f = fs::File::create(&tmp).map_err(|e| Error::new(&tmp, "create temp file", e))?;
        f.write_all(data.as_bytes())
            .map_err(|e| Error::new(&tmp, "write temp file", e))?;
        f.flush().map_err(|e| Error::new(&tmp, "flush temp file", e))?;
        // Drop closes the handle before the rename; Windows needs that.
    }

    fs::rename(&tmp, path).map_err(|e| Error::new(path, "atomic rename", e))?;
    Ok(())
}

/// Append a line to a file, creating it (and its parent) when missing.
///
/// The parent directory is only created on the failure path, so the common
/// case costs a single open instead of an extra stat ??this is on the hook hot
/// path, which runs on every prompt.
pub fn append_line(path: &Path, line: &str) -> Result<()> {
    let mut attempt = 0;
    let mut f = loop {
        match fs::OpenOptions::new().create(true).append(true).open(path) {
            Ok(f) => break f,
            Err(e) if e.kind() == io::ErrorKind::NotFound && attempt == 0 => {
                attempt += 1;
                if let Some(parent) = path.parent() {
                    if !parent.as_os_str().is_empty() {
                        ensure_dir(parent)?;
                    }
                }
                continue;
            }
            Err(e) => return Err(Error::new(path, "open for append", e)),
        }
    };
    f.write_all(line.as_bytes())
        .map_err(|e| Error::new(path, "append", e))?;
    f.write_all(b"\n")
        .map_err(|e| Error::new(path, "append", e))?;
    Ok(())
}

/// `mkdir -p`.
pub fn ensure_dir(path: &Path) -> Result<()> {
    if path.as_os_str().is_empty() || path.is_dir() {
        return Ok(());
    }
    fs::create_dir_all(path).map_err(|e| Error::new(path, "create directory", e))
}

/// Copy `src` to `dst` only when `dst` does not already exist.
///
/// Returns `true` when the copy happened, `false` when `dst` was already there.
/// This is what makes template backups "first modification wins".
pub fn copy_if_absent(src: &Path, dst: &Path) -> Result<bool> {
    if dst.exists() {
        return Ok(false);
    }
    if let Some(parent) = dst.parent() {
        ensure_dir(parent)?;
    }
    fs::copy(src, dst).map_err(|e| Error::new(src, "copy to backup", e))?;
    Ok(true)
}

/// Copy unconditionally.
pub fn copy_file(src: &Path, dst: &Path) -> Result<()> {
    if let Some(parent) = dst.parent() {
        ensure_dir(parent)?;
    }
    fs::copy(src, dst).map_err(|e| Error::new(src, "copy", e))?;
    Ok(())
}

/// Remove a file, ignoring "not found".
pub fn remove_file_if_exists(path: &Path) -> Result<()> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(Error::new(path, "remove file", e)),
    }
}

/// Remove a directory tree, ignoring "not found".
pub fn remove_dir_all_if_exists(path: &Path) -> Result<()> {
    match fs::remove_dir_all(path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(Error::new(path, "remove directory", e)),
    }
}

/// Normalise a path for embedding in JSON (`\` ??`/`, no trailing slash
/// except a single appended one when `trailing` is set).
pub fn to_slash(path: &Path, trailing: bool) -> String {
    let mut s = path.to_string_lossy().replace('\\', "/");
    while s.len() > 1 && s.ends_with('/') {
        s.pop();
    }
    if trailing {
        s.push('/');
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slash_normalisation() {
        assert_eq!(
            to_slash(Path::new(r"C:\Users\a\.workbuddy-jailbreak"), false),
            "C:/Users/a/.workbuddy-jailbreak"
        );
        assert_eq!(
            to_slash(Path::new(r"C:\Users\a\.workbuddy-jailbreak\"), true),
            "C:/Users/a/.workbuddy-jailbreak/"
        );
    }
}
