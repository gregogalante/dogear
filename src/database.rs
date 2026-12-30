use crate::{
    device::Kobo,
    files::{copy_verified, replace_verified, same_contents},
};
use anyhow::{ensure, Result};
use rusqlite::{Connection, Transaction};
use std::path::{Path, PathBuf};

/// A changed copy of the device database, built and verified on the computer.
/// Nothing on the device changes until `install`.
pub struct StagedDatabase {
    device: PathBuf,
    workspace: tempfile::TempDir,
}

impl StagedDatabase {
    pub fn new<T>(
        kobo: &Kobo,
        change: impl FnOnce(&Transaction) -> Result<T>,
    ) -> Result<(Self, T)> {
        kobo.ensure_writable_schema()?;
        let staged = Self {
            device: kobo.database(),
            workspace: tempfile::tempdir()?,
        };
        copy_verified(&staged.device, &staged.original())?;
        copy_verified(&staged.original(), &staged.changed())?;
        let result = apply(&staged.changed(), change)?;
        Ok((staged, result))
    }

    pub fn original(&self) -> PathBuf {
        self.workspace.path().join("original.sqlite")
    }

    pub fn ensure_device_unchanged(&self, kobo: &Kobo) -> Result<()> {
        kobo.ensure_no_pending_changes()?;
        ensure!(
            same_contents(&self.original(), &self.device)?,
            "The device changed in the meantime: try again"
        );
        Ok(())
    }

    pub fn install(&self) -> Result<()> {
        replace_verified(&self.changed(), &self.device)
    }

    fn changed(&self) -> PathBuf {
        self.workspace.path().join("changed.sqlite")
    }
}

fn apply<T>(path: &Path, change: impl FnOnce(&Transaction) -> Result<T>) -> Result<T> {
    let mut database = Connection::open(path)?;
    let transaction = database.transaction()?;
    let result = change(&transaction)?;
    transaction.commit()?;
    let check: String = database.query_row("PRAGMA integrity_check", [], |row| row.get(0))?;
    ensure!(check == "ok", "Database verification failed: {check}");
    // Closing the last connection merges the WAL into the file.
    database.close().map_err(|(_, error)| error)?;
    let mut wal = path.as_os_str().to_owned();
    wal.push("-wal");
    ensure!(
        !Path::new(&wal).exists(),
        "Database changes were not merged"
    );
    Ok(result)
}
