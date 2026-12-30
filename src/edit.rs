use crate::{
    database::StagedDatabase,
    device::{content_id, Kobo},
    epub::{self, Metadata},
    files::{copy_verified, replace_verified, same_contents, save_originals},
};
use anyhow::{ensure, Context, Result};
use rusqlite::{params, Transaction};
use std::{
    fs,
    path::{Path, PathBuf},
};

/// Everything needed to change one book, built and verified on the computer.
/// Nothing on the device changes until `apply`.
pub struct PreparedEdit {
    kobo: Kobo,
    book: PathBuf,
    workspace: tempfile::TempDir,
    pub before: Metadata,
    database: StagedDatabase,
    /// False for a book the device has not imported yet.
    in_database: bool,
}

impl PreparedEdit {
    pub fn new(kobo: &Kobo, relative: &Path, metadata: &Metadata) -> Result<Self> {
        let id = content_id(relative)?;
        let book = kobo.root.join(relative);
        let workspace = tempfile::tempdir()?;
        let original = workspace.path().join("original.epub");
        let edited = workspace.path().join("edited.epub");
        copy_verified(&book, &original)?;
        epub::write_metadata(&original, &edited, metadata)?;
        let size = fs::metadata(&edited)?.len();
        let (database, in_database) =
            StagedDatabase::new(kobo, |database| update_book(database, &id, metadata, size))?;
        Ok(Self {
            kobo: kobo.clone(),
            before: epub::read_metadata(&original)?,
            book,
            workspace,
            database,
            in_database,
        })
    }

    /// Saves both originals in `backups`, then replaces them on the device.
    pub fn apply(self, backups: &Path) -> Result<PathBuf> {
        let original = self.workspace.path().join("original.epub");
        self.database.ensure_device_unchanged(&self.kobo)?;
        ensure!(
            same_contents(&original, &self.book)?,
            "The device changed in the meantime: try again"
        );
        let name = self.book.file_name().and_then(|name| name.to_str());
        let backup = save_originals(
            backups,
            &[
                (name.context("Invalid book path")?, &original),
                ("KoboReader.sqlite", &self.database.original()),
            ],
        )?;

        replace_verified(&self.workspace.path().join("edited.epub"), &self.book)?;
        if !self.in_database {
            return Ok(backup);
        }
        if let Err(error) = self.database.install() {
            replace_verified(&original, &self.book)
                .with_context(|| format!("Rollback failed, restore from {}", backup.display()))?;
            return Err(error);
        }
        Ok(backup)
    }
}

/// Returns false when the device does not know the book yet.
///
/// The stored size must match the new file, or the device may import the book
/// again and lose the reading position.
fn update_book(database: &Transaction, id: &str, metadata: &Metadata, size: u64) -> Result<bool> {
    let changed = database.execute(
        "UPDATE content SET Title = ?2, Attribution = ?3, Language = ?4, ___FileSize = ?5
         WHERE ContentID = ?1 AND ContentType = 6",
        params![
            id,
            metadata.title,
            metadata.authors.join(", "),
            metadata.language,
            i64::try_from(size)?
        ],
    )?;
    ensure!(changed <= 1, "The book appears twice in the Kobo database");
    database.execute(
        "UPDATE content SET BookTitle = ?2 WHERE BookID = ?1",
        params![id, metadata.title],
    )?;
    Ok(changed == 1)
}
