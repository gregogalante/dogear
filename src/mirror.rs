//! A second copy of every book in a folder on the computer. It only grows:
//! books removed from the device stay in the folder.
use crate::{
    device::Kobo,
    epub,
    files::{copy_verified, epub_files, save_originals},
};
use anyhow::{ensure, Context, Result};
use serde::Serialize;
use std::{
    fs,
    path::{Path, PathBuf},
    time::Duration,
};

/// FAT stores times with a two-second resolution.
const TIME_TOLERANCE: Duration = Duration::from_secs(2);

#[derive(Debug, Default, Serialize)]
pub struct Report {
    pub copied: usize,
    pub failed: Vec<Failure>,
    /// Absolute paths of books that are not on the device.
    pub only_here: Vec<PathBuf>,
}

#[derive(Debug, Serialize)]
pub struct Failure {
    pub path: PathBuf,
    pub error: String,
}

pub fn validate(kobo: &Kobo, folder: &Path) -> Result<PathBuf> {
    ensure!(folder.is_dir(), "Folder not found: {}", folder.display());
    let folder = folder.canonicalize()?;
    ensure!(
        !folder.starts_with(&kobo.root) && !kobo.root.starts_with(&folder),
        "Choose a folder on this Mac, not on the Kobo"
    );
    Ok(folder)
}

pub fn sync(kobo: &Kobo, folder: &Path, backups: &Path) -> Result<Report> {
    // Checked every time: the folder may be on a disk that is not connected.
    let folder = validate(kobo, folder)?;
    let mut report = Report::default();
    for path in kobo.epub_files() {
        match copy_if_changed(&kobo.root.join(&path), &folder.join(&path), backups) {
            Ok(copied) => report.copied += usize::from(copied),
            Err(error) => report.failed.push(Failure {
                path,
                error: format!("{error:#}"),
            }),
        }
    }
    report.only_here = epub_files(&folder)
        .into_iter()
        .filter(|path| !kobo.root.join(path).is_file())
        .map(|path| folder.join(path))
        .collect();
    report.only_here.sort();
    Ok(report)
}

fn copy_if_changed(source: &Path, destination: &Path, backups: &Path) -> Result<bool> {
    if destination.exists() && looks_same(source, destination)? {
        return Ok(false);
    }
    let parent = destination.parent().context("Invalid book path")?;
    fs::create_dir_all(parent)?;
    let staged = tempfile::NamedTempFile::new_in(parent)?;
    copy_verified(source, staged.path())?;
    // A damaged book on the device must never replace a good copy.
    epub::check(staged.path())?;
    if destination.exists() {
        let name = destination.file_name().and_then(|name| name.to_str());
        save_originals(
            backups,
            &[(name.context("Unsupported file name")?, destination)],
        )?;
    }
    staged
        .as_file()
        .set_modified(fs::metadata(source)?.modified()?)?;
    staged.persist(destination)?;
    Ok(true)
}

fn looks_same(a: &Path, b: &Path) -> Result<bool> {
    let (a, b) = (fs::metadata(a)?, fs::metadata(b)?);
    let (first, second) = (a.modified()?, b.modified()?);
    let difference = first
        .duration_since(second)
        .unwrap_or_else(|error| error.duration());
    Ok(a.len() == b.len() && difference <= TIME_TOLERANCE)
}
