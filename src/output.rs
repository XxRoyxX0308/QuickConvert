//! Writing results. A file that already exists is never replaced, and nothing is left behind
//! when a job fails or is cancelled.

use crate::Result;
use std::fs::{self, OpenOptions};
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

pub struct Output {
    pub folder: PathBuf,
    /// The folder made for this job, if it needed one.
    made_folder: Option<PathBuf>,
    made: Mutex<Vec<PathBuf>>,
}

impl Output {
    pub fn new(folder: &Path) -> Output {
        Output {
            folder: folder.to_owned(),
            made_folder: None,
            made: Mutex::default(),
        }
    }

    /// Puts everything that follows into a new folder, so that a hundred pages do not end up
    /// between other files.
    pub fn in_new_folder(folder: &Path, name: &str) -> Result<Output> {
        for path in candidates(folder, name, None) {
            match fs::create_dir(&path) {
                Ok(()) => {
                    let made_folder = Some(path.clone());
                    return Ok(Output {
                        folder: path,
                        made_folder,
                        made: Mutex::default(),
                    });
                }
                Err(error) if error.kind() == ErrorKind::AlreadyExists => {}
                Err(error) => return Err(cannot_save(folder, &error)),
            }
        }
        unreachable!("there is always another name")
    }

    /// Saves one file, as "name.ending" or "name (2).ending" and so on.
    pub fn save(&self, name: &str, ending: &str, content: &[u8]) -> Result<()> {
        for path in candidates(&self.folder, name, Some(ending)) {
            let mut file = match OpenOptions::new().write(true).create_new(true).open(&path) {
                Ok(file) => file,
                Err(error) if error.kind() == ErrorKind::AlreadyExists => continue,
                Err(error) => return Err(cannot_save(&self.folder, &error)),
            };
            self.made.lock().unwrap().push(path);
            return file
                .write_all(content)
                .map_err(|error| cannot_save(&self.folder, &error));
        }
        unreachable!("there is always another name")
    }

    /// Everything that was saved, in the order of the names.
    pub fn finish(self) -> Vec<PathBuf> {
        let mut made = self.made.into_inner().unwrap();
        crate::tool::sort_naturally(&mut made);
        made
    }

    /// Removes everything that was saved.
    pub fn undo(self) {
        for path in self.made.into_inner().unwrap() {
            let _ = fs::remove_file(path);
        }
        if let Some(folder) = self.made_folder {
            // Only works while the folder is empty, so files of others are safe.
            let _ = fs::remove_dir(folder);
        }
    }
}

fn candidates<'a>(
    folder: &'a Path,
    name: &'a str,
    ending: Option<&'a str>,
) -> impl Iterator<Item = PathBuf> + 'a {
    let ending = ending.map(|e| format!(".{e}")).unwrap_or_default();
    (1u64..).map(move |n| match n {
        1 => folder.join(format!("{name}{ending}")),
        _ => folder.join(format!("{name} ({n}){ending}")),
    })
}

fn cannot_save(folder: &Path, error: &std::io::Error) -> String {
    let reason = match error.kind() {
        ErrorKind::PermissionDenied => "Windows does not allow it".to_owned(),
        ErrorKind::NotFound => "the folder does not exist".to_owned(),
        ErrorKind::StorageFull => "the disk is full".to_owned(),
        _ => error.to_string(),
    };
    format!(
        "Could not save to {}: {reason}. Try another folder.",
        folder.display()
    )
}

/// "report" for "C:\papers\report.pdf"
pub fn stem(path: &Path) -> String {
    path.file_stem()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}

/// "report.pdf" for "C:\papers\report.pdf"
pub fn file_name(path: &Path) -> String {
    path.file_name()
        .unwrap_or(path.as_os_str())
        .to_string_lossy()
        .into_owned()
}

/// 1536 -> "1.5 KB"
pub fn size_label(bytes: u64) -> String {
    let mut value = bytes as f64;
    for unit in ["bytes", "KB", "MB"] {
        if value < 999.5 {
            return if unit == "bytes" || value >= 99.95 {
                format!("{value:.0} {unit}")
            } else {
                format!("{value:.1} {unit}")
            };
        }
        value /= 1024.0;
    }
    format!("{value:.1} GB")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes() {
        assert_eq!(size_label(0), "0 bytes");
        assert_eq!(size_label(1536), "1.5 KB");
        assert_eq!(size_label(250 * 1024), "250 KB");
        assert_eq!(size_label(1_020_000), "996 KB");
        assert_eq!(size_label(1_047_000), "1.0 MB");
        assert_eq!(size_label(3 << 30), "3.0 GB");
    }

    #[test]
    fn names() {
        let path = Path::new("papers/v1.2 report.pdf");
        assert_eq!(stem(path), "v1.2 report");
        assert_eq!(file_name(path), "v1.2 report.pdf");
    }
}
