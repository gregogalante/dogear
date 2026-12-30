//! Kobo collections: `Shelf` holds the names, `ShelfContent` the books.
use crate::{
    database::StagedDatabase,
    device::{content_id, relative_path, Kobo},
    files::save_originals,
};
use anyhow::{ensure, Context, Result};
use rusqlite::{params, types::Value, Connection, OptionalExtension, Transaction};
use serde::Serialize;
use std::{
    collections::HashSet,
    path::{Path, PathBuf},
};

/// Firmware families store booleans as `'true'` or as `1`: accept both.
const TRUE: &str = "('true', '1')";
const USER_SHELF: &str =
    "InternalName NOT IN ('Shortlist', 'Wishlist') AND (Type IS NULL OR Type <> 'SystemTag')";

#[derive(Debug, Serialize, PartialEq, Eq)]
pub struct Collection {
    pub name: String,
    /// Only books Dogear manages. Store books are kept but not listed.
    pub books: Vec<PathBuf>,
}

#[derive(Debug, Serialize)]
pub struct Collections {
    pub items: Vec<Collection>,
    /// Creating needs a collection made on the device as a model, see `Flags`.
    pub can_create: bool,
}

pub fn list(kobo: &Kobo) -> Result<Collections> {
    let database = kobo.read_database()?;
    let mut items = Vec::new();
    for name in names(&database)? {
        let mut statement = database.prepare(&format!(
            "SELECT ContentId FROM ShelfContent
             WHERE ShelfName = ?1 AND lower(_IsDeleted) NOT IN {TRUE}"
        ))?;
        let ids = statement.query_map([&name], |row| row.get::<_, String>(0))?;
        let ids = ids.collect::<rusqlite::Result<Vec<_>>>()?;
        items.push(Collection {
            books: ids.iter().filter_map(|id| relative_path(id)).collect(),
            name,
        });
    }
    Ok(Collections {
        items,
        can_create: Flags::read(&database)?.is_some(),
    })
}

/// Creates a collection, or changes the one called `current`. A book belongs to
/// one collection: the chosen ones leave any other.
pub fn save(
    kobo: &Kobo,
    current: Option<&str>,
    name: &str,
    books: &[PathBuf],
    backups: &Path,
) -> Result<()> {
    let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
    ensure!(!name.is_empty(), "The collection needs a name");
    let wanted: HashSet<String> = books
        .iter()
        .map(|book| content_id(book))
        .collect::<Result<_>>()?;
    change(kobo, backups, |database| {
        let taken = names(database)?.into_iter().any(|other| {
            Some(other.as_str()) != current && other.to_lowercase() == name.to_lowercase()
        });
        ensure!(!taken, "A collection named {name} already exists");
        let flags = Flags::read(database)?
            .context("Create the first collection on the Kobo, then reconnect it")?;
        match current {
            Some(current) if current != name => rename(database, current, &name)?,
            Some(_) => {}
            None => create(database, &name, &flags)?,
        }
        set_books(database, &name, &wanted, &flags)?;
        leave_other_collections(database, &name, &wanted)
    })
}

/// Deletes the collection only: its books stay on the device.
pub fn delete(kobo: &Kobo, name: &str, backups: &Path) -> Result<()> {
    change(kobo, backups, |database| {
        ensure!(
            names(database)?.iter().any(|existing| existing == name),
            "Collection not found: {name}"
        );
        let flags = Flags::read(database)?.context("Collection not found")?;
        database.execute("DELETE FROM ShelfContent WHERE ShelfName = ?1", [name])?;
        // A synced collection must stay as deleted, or the account restores it.
        database.execute(
            &format!(
                "DELETE FROM Shelf WHERE Name = ?1 AND {USER_SHELF}
                 AND lower(_IsSynced) NOT IN {TRUE}"
            ),
            [name],
        )?;
        database.execute(
            &format!("UPDATE Shelf SET _IsDeleted = ?2 WHERE Name = ?1 AND {USER_SHELF}"),
            params![name, flags.on],
        )?;
        forget_activity(database, name)
    })
}

fn change(
    kobo: &Kobo,
    backups: &Path,
    action: impl FnOnce(&Transaction) -> Result<()>,
) -> Result<()> {
    let (staged, ()) = StagedDatabase::new(kobo, action)?;
    staged.ensure_device_unchanged(kobo)?;
    save_originals(backups, &[("KoboReader.sqlite", &staged.original())])?;
    staged.install()
}

fn names(database: &Connection) -> Result<Vec<String>> {
    let mut statement = database.prepare(&format!(
        "SELECT Name FROM Shelf
         WHERE Name IS NOT NULL AND lower(_IsDeleted) NOT IN {TRUE} AND {USER_SHELF}
         ORDER BY Name COLLATE NOCASE"
    ))?;
    let names = statement.query_map([], |row| row.get(0))?;
    Ok(names.collect::<rusqlite::Result<_>>()?)
}

/// How this device writes booleans, copied from a collection it made itself.
struct Flags {
    on: Value,
    off: Value,
}

impl Flags {
    fn read(database: &Connection) -> Result<Option<Self>> {
        let kind: Option<String> = database
            .query_row(
                "SELECT typeof(_IsDeleted) FROM Shelf WHERE _IsDeleted IS NOT NULL
                 ORDER BY CreationDate LIMIT 1",
                [],
                |row| row.get(0),
            )
            .optional()?;
        Ok(kind.map(|kind| {
            if kind == "text" {
                Self {
                    on: Value::Text("true".into()),
                    off: Value::Text("false".into()),
                }
            } else {
                Self {
                    on: Value::Integer(1),
                    off: Value::Integer(0),
                }
            }
        }))
    }
}

fn now() -> String {
    chrono::Utc::now()
        .format("%Y-%m-%dT%H:%M:%S%.3fZ")
        .to_string()
}

/// Same values as a collection created on the device (firmware 6.1): no type,
/// already marked as synced.
fn create(database: &Transaction, name: &str, flags: &Flags) -> Result<()> {
    drop_deleted(database, name)?;
    database.execute(
        "INSERT INTO Shelf (Id, Name, InternalName, CreationDate, LastModified,
                            _IsDeleted, _IsVisible, _IsSynced)
         VALUES (?1, ?2, ?2, ?3, ?3, ?4, ?5, ?5)",
        params![
            uuid::Uuid::new_v4().to_string(),
            name,
            now(),
            flags.off,
            flags.on
        ],
    )?;
    Ok(())
}

fn rename(database: &Transaction, current: &str, name: &str) -> Result<()> {
    drop_deleted(database, name)?;
    let renamed = database.execute(
        &format!(
            "UPDATE Shelf SET Name = ?2, InternalName = ?2
             WHERE Name = ?1 AND lower(_IsDeleted) NOT IN {TRUE} AND {USER_SHELF}"
        ),
        [current, name],
    )?;
    ensure!(renamed == 1, "Collection not found: {current}");
    database.execute(
        "UPDATE ShelfContent SET ShelfName = ?2 WHERE ShelfName = ?1",
        [current, name],
    )?;
    forget_activity(database, current)
}

/// Clears leftovers of a deleted collection, which would clash with a new one.
fn drop_deleted(database: &Transaction, name: &str) -> Result<()> {
    let removed = database.execute(
        &format!("DELETE FROM Shelf WHERE Name = ?1 AND lower(_IsDeleted) IN {TRUE}"),
        [name],
    )?;
    if removed > 0 {
        database.execute("DELETE FROM ShelfContent WHERE ShelfName = ?1", [name])?;
    }
    Ok(())
}

/// Leaves alone the books Dogear does not manage, such as store purchases.
fn set_books(
    database: &Transaction,
    name: &str,
    wanted: &HashSet<String>,
    flags: &Flags,
) -> Result<()> {
    let mut statement =
        database.prepare("SELECT ContentId FROM ShelfContent WHERE ShelfName = ?1")?;
    let present = statement.query_map([name], |row| row.get::<_, String>(0))?;
    for id in present.collect::<rusqlite::Result<Vec<_>>>()? {
        if relative_path(&id).is_some() && !wanted.contains(&id) {
            database.execute(
                "DELETE FROM ShelfContent WHERE ShelfName = ?1 AND ContentId = ?2",
                [name, &id],
            )?;
        }
    }
    for id in wanted {
        let known: bool = database.query_row(
            "SELECT EXISTS (SELECT 1 FROM content WHERE ContentID = ?1 AND ContentType = 6)",
            [id],
            |row| row.get(0),
        )?;
        ensure!(known, "The Kobo has not imported {id} yet");
        database.execute(
            "INSERT INTO ShelfContent (ShelfName, ContentId, DateModified, _IsDeleted, _IsSynced)
             VALUES (?1, ?2, ?3, ?4, ?4)
             ON CONFLICT (ShelfName, ContentId) DO UPDATE SET _IsDeleted = ?4",
            params![name, id, now(), flags.off],
        )?;
    }
    database.execute(
        "UPDATE Shelf SET LastModified = ?2 WHERE Name = ?1",
        params![name, now()],
    )?;
    Ok(())
}

fn leave_other_collections(
    database: &Transaction,
    name: &str,
    books: &HashSet<String>,
) -> Result<()> {
    for other in names(database)?.iter().filter(|other| *other != name) {
        let mut removed = 0;
        for id in books {
            removed += database.execute(
                "DELETE FROM ShelfContent WHERE ShelfName = ?1 AND ContentId = ?2",
                [other, id],
            )?;
        }
        if removed > 0 {
            database.execute(
                "UPDATE Shelf SET LastModified = ?2 WHERE Name = ?1",
                params![other, now()],
            )?;
        }
    }
    Ok(())
}

/// The home screen may still point to the old name.
fn forget_activity(database: &Transaction, name: &str) -> Result<()> {
    database.execute(
        "DELETE FROM Activity WHERE Type = 'Shelf' AND Id = ?1",
        [name],
    )?;
    Ok(())
}
