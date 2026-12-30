use crate::files::epub_files;
use anyhow::{ensure, Context, Result};
use rusqlite::{Connection, OpenFlags};
use std::{
    fs,
    path::{Component, Path, PathBuf},
    process::Command,
};

const ONBOARD: &str = "file:///mnt/onboard/";
/// Database layouts checked by hand. Anything else is read-only.
const WRITABLE_SCHEMAS: [i64; 1] = [222];

#[derive(Debug, Clone)]
pub struct Kobo {
    pub root: PathBuf,
    pub firmware: String,
}

#[derive(Debug, Clone)]
pub struct Book {
    /// Path relative to the device root.
    pub path: PathBuf,
    pub title: String,
    pub attribution: String,
    pub language: String,
    pub percent_read: i64,
    pub read_status: i64,
}

impl Kobo {
    pub fn open(root: &Path) -> Result<Self> {
        let version = fs::read_to_string(root.join(".kobo/version"))
            .with_context(|| format!("{} is not a Kobo", root.display()))?;
        // The first field is the serial number: never expose it.
        let firmware = version.split(',').nth(2).unwrap_or("unknown").trim();
        Ok(Self {
            root: root.canonicalize()?,
            firmware: firmware.to_owned(),
        })
    }

    pub fn detect() -> Option<Self> {
        let volumes = fs::read_dir("/Volumes").into_iter().flatten().flatten();
        volumes
            .into_iter()
            .find_map(|entry| Self::open(&entry.path()).ok())
    }

    pub fn book_path(&self, relative: &Path) -> Result<PathBuf> {
        content_id(relative)?;
        Ok(self.root.join(relative))
    }

    pub fn eject(&self) -> Result<()> {
        let output = Command::new("/usr/sbin/diskutil")
            .arg("eject")
            .arg(&self.root)
            .output()?;
        ensure!(
            output.status.success(),
            "Cannot eject the Kobo: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        );
        Ok(())
    }

    pub fn database(&self) -> PathBuf {
        self.root.join(".kobo/KoboReader.sqlite")
    }

    /// Sideloaded EPUB books, as the device shows them.
    pub fn books(&self) -> Result<Vec<Book>> {
        let database = self.read_database()?;
        let mut statement = database.prepare(
            "SELECT ContentID, Title, Attribution, Language, ___PercentRead, ReadStatus
             FROM content
             WHERE ContentType = 6 AND MimeType = 'application/epub+zip'
             ORDER BY Title COLLATE NOCASE",
        )?;
        let text = |value: Option<String>| value.unwrap_or_default();
        let rows = statement.query_map([], |row| {
            Ok(Book {
                path: PathBuf::from(
                    row.get::<_, String>(0)?
                        .strip_prefix(ONBOARD)
                        .unwrap_or_default(),
                ),
                title: text(row.get(1)?),
                attribution: text(row.get(2)?),
                language: text(row.get(3)?),
                percent_read: row.get::<_, Option<i64>>(4)?.unwrap_or_default(),
                read_status: row.get::<_, Option<i64>>(5)?.unwrap_or_default(),
            })
        })?;
        let mut books = rows.collect::<rusqlite::Result<Vec<_>>>()?;
        books.retain(|book| !book.path.as_os_str().is_empty());
        Ok(books)
    }

    /// Visible EPUB files, relative to the device root.
    pub fn epub_files(&self) -> Vec<PathBuf> {
        epub_files(&self.root)
    }

    pub fn ensure_writable_schema(&self) -> Result<()> {
        let version: i64 =
            self.read_database()?
                .query_row("SELECT version FROM DbVersion", [], |row| row.get(0))?;
        ensure!(
            WRITABLE_SCHEMAS.contains(&version),
            "Unknown Kobo database version {version}: editing is disabled"
        );
        Ok(())
    }

    /// `immutable` keeps SQLite from creating lock and WAL files on the device.
    /// It also ignores an existing WAL, hence the check.
    pub(crate) fn read_database(&self) -> Result<Connection> {
        self.ensure_no_pending_changes()?;
        let path = self.database();
        let path = path.to_str().context("Unsupported device path")?;
        let escaped = path
            .replace('%', "%25")
            .replace('?', "%3f")
            .replace('#', "%23");
        Connection::open_with_flags(
            format!("file:{escaped}?immutable=1"),
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_URI,
        )
        .context("Cannot open the Kobo database")
    }

    pub fn ensure_no_pending_changes(&self) -> Result<()> {
        for suffix in ["-wal", "-journal"] {
            let mut path = self.database().into_os_string();
            path.push(suffix);
            let pending = fs::metadata(&path).is_ok_and(|file| file.len() > 0);
            ensure!(
                !pending,
                "The Kobo database has pending changes: eject the device, wait for its home screen, then reconnect it"
            );
        }
        Ok(())
    }
}

pub fn content_id(relative: &Path) -> Result<String> {
    ensure!(
        relative
            .components()
            .all(|c| matches!(c, Component::Normal(_)))
            && relative.file_name().is_some(),
        "Invalid book path"
    );
    let path = relative.to_str().context("Unsupported book path")?;
    Ok(format!("{ONBOARD}{path}"))
}

/// Inverse of `content_id`. None for store books, which have no visible file.
pub fn relative_path(content_id: &str) -> Option<PathBuf> {
    content_id.strip_prefix(ONBOARD).map(PathBuf::from)
}
