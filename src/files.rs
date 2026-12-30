use anyhow::{ensure, Context, Result};
use std::{
    fs::{self, File},
    io::{self, Read},
    path::{Path, PathBuf},
};
use zip::{write::SimpleFileOptions, ZipArchive, ZipWriter};

/// Copies contents only: `fs::copy` would also carry extended attributes, which
/// macOS stores as `._*` files on FAT volumes.
pub fn copy_verified(source: &Path, destination: &Path) -> Result<()> {
    let mut reader =
        File::open(source).with_context(|| format!("Cannot read {}", source.display()))?;
    let mut writer = File::create(destination)
        .with_context(|| format!("Cannot create {}", destination.display()))?;
    io::copy(&mut reader, &mut writer)
        .with_context(|| format!("Cannot write {}", destination.display()))?;
    writer.sync_all()?;
    ensure!(
        same_contents(source, destination)?,
        "Copy verification failed for {}",
        destination.display()
    );
    Ok(())
}

/// Writes next to `destination`, then renames over it, so an interrupted copy
/// never leaves a truncated file in place.
pub fn replace_verified(source: &Path, destination: &Path) -> Result<()> {
    let mut staged = destination.as_os_str().to_owned();
    staged.push(".dogear-tmp");
    let staged = Path::new(&staged);
    let result = copy_verified(source, staged)
        .and_then(|()| fs::rename(staged, destination).map_err(Into::into));
    if result.is_err() {
        let _ = fs::remove_file(staged);
    }
    result.with_context(|| format!("Cannot replace {}", destination.display()))
}

pub fn same_contents(a: &Path, b: &Path) -> Result<bool> {
    if fs::metadata(a)?.len() != fs::metadata(b)?.len() {
        return Ok(false);
    }
    let (mut a, mut b) = (File::open(a)?, File::open(b)?);
    let (mut left, mut right) = (vec![0; 1 << 16], vec![0; 1 << 16]);
    loop {
        let read = a.read(&mut left)?;
        if read == 0 {
            return Ok(true);
        }
        b.read_exact(&mut right[..read])?;
        if left[..read] != right[..read] {
            return Ok(false);
        }
    }
}

/// Packs files into a new ZIP and reads them back, which checks every CRC.
fn archive_verified(destination: &Path, files: &[(&str, &Path)]) -> Result<()> {
    let mut writer = ZipWriter::new(File::create_new(destination)?);
    for (name, path) in files {
        writer.start_file(*name, SimpleFileOptions::default())?;
        io::copy(&mut File::open(path)?, &mut writer)?;
    }
    writer.finish()?.sync_all()?;
    let mut archive = ZipArchive::new(File::open(destination)?)?;
    for (name, path) in files {
        let size = io::copy(&mut archive.by_name(name)?, &mut io::sink())?;
        ensure!(size == fs::metadata(path)?.len(), "Incomplete backup");
    }
    Ok(())
}

/// Saves files about to be replaced in a new dated archive.
pub fn save_originals(backups: &Path, files: &[(&str, &Path)]) -> Result<PathBuf> {
    fs::create_dir_all(backups)?;
    let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S%.6f");
    let backup = backups.join(format!("{stamp}.zip"));
    archive_verified(&backup, files)?;
    Ok(backup)
}

/// Visible EPUB files under `root`, as relative paths.
pub fn epub_files(root: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut folders = vec![PathBuf::new()];
    while let Some(folder) = folders.pop() {
        let entries = fs::read_dir(root.join(&folder));
        for entry in entries.into_iter().flatten().flatten() {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            let path = folder.join(name.as_ref());
            // Hidden entries are device internals or macOS `._*` files.
            if name.starts_with('.') {
                continue;
            }
            match entry.file_type() {
                Ok(kind) if kind.is_dir() => folders.push(path),
                Ok(kind) if kind.is_file() && is_epub(&path) => found.push(path),
                _ => {}
            }
        }
    }
    found
}

/// Store downloads (`.kepub.epub`) are included: they are EPUB files too.
fn is_epub(path: &Path) -> bool {
    path.extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("epub"))
}
