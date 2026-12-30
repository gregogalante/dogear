use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::{Path, PathBuf},
};

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Where every book is also copied on the computer.
    pub copy_folder: Option<PathBuf>,
}

pub fn load(path: &Path) -> Result<Settings> {
    if !path.exists() {
        return Ok(Settings::default());
    }
    serde_json::from_slice(&fs::read(path)?)
        .with_context(|| format!("Invalid settings: {}", path.display()))
}

pub fn save(path: &Path, settings: &Settings) -> Result<()> {
    let parent = path.parent().context("Invalid settings path")?;
    fs::create_dir_all(parent)?;
    let mut staged = tempfile::NamedTempFile::new_in(parent)?;
    serde_json::to_writer_pretty(&mut staged, settings)?;
    staged.as_file().sync_all()?;
    staged.persist(path)?;
    Ok(())
}
