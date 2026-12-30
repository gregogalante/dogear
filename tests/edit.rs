use dogear_core::{
    add::{add, inspect},
    collections,
    device::Kobo,
    edit::PreparedEdit,
    epub::{read_metadata, Metadata},
    library::books,
    mirror,
};
use rusqlite::Connection;
use std::{
    fs::{self, File},
    io::Write,
    path::{Path, PathBuf},
};
use zip::{write::SimpleFileOptions, CompressionMethod, ZipWriter};

const BOOK: &str = "Libro è.epub";

fn fake_kobo(schema: i64) -> tempfile::TempDir {
    let root = tempfile::tempdir().unwrap();
    fs::create_dir(root.path().join(".kobo")).unwrap();
    fs::write(root.path().join(".kobo/version"), "SERIAL,4.9,6.1,4.9").unwrap();
    write_epub(&root.path().join(BOOK));
    let database = Connection::open(root.path().join(".kobo/KoboReader.sqlite")).unwrap();
    database
        .execute_batch(&format!(
            "PRAGMA journal_mode = WAL;
             CREATE TABLE DbVersion (version INTEGER);
             INSERT INTO DbVersion VALUES ({schema});
             CREATE TABLE content (ContentID TEXT, ContentType INTEGER, MimeType TEXT, BookID TEXT,
               BookTitle TEXT, Title TEXT, Attribution TEXT, Language TEXT, ___FileSize INTEGER,
               ___PercentRead INTEGER, ReadStatus INTEGER);
             INSERT INTO content VALUES ('file:///mnt/onboard/{BOOK}', 6, 'application/epub+zip',
               NULL, NULL, 'Old', NULL, 'en', 1, 42, 1);
             INSERT INTO content VALUES ('c1', 9, 'application/epub+zip',
               'file:///mnt/onboard/{BOOK}', 'Old', 'Chapter', NULL, NULL, 0, 0, 0);
             CREATE TABLE Activity (Id TEXT, Type TEXT);
             CREATE TABLE Shelf (CreationDate TEXT, Id TEXT, InternalName TEXT, LastModified TEXT,
               Name TEXT, Type TEXT, _IsDeleted BOOL, _IsVisible BOOL, _IsSynced BOOL,
               PRIMARY KEY (Id));
             CREATE TABLE ShelfContent (ShelfName TEXT, ContentId TEXT, DateModified TEXT,
               _IsDeleted BOOL, _IsSynced BOOL, PRIMARY KEY (ShelfName, ContentId));"
        ))
        .unwrap();
    database.close().unwrap();
    root
}

fn write_epub(path: &Path) {
    let mut zip = ZipWriter::new(File::create(path).unwrap());
    let stored = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
    zip.start_file("mimetype", stored).unwrap();
    zip.write_all(b"application/epub+zip").unwrap();
    for (name, text) in [
        (
            "META-INF/container.xml",
            r#"<container><rootfiles><rootfile full-path="o.opf"/></rootfiles></container>"#,
        ),
        (
            "o.opf",
            r#"<package xmlns:dc="http://purl.org/dc/elements/1.1/"><metadata> <dc:title>Old</dc:title></metadata></package>"#,
        ),
        ("a.xhtml", "<p>text</p>"),
    ] {
        zip.start_file(name, SimpleFileOptions::default()).unwrap();
        zip.write_all(text.as_bytes()).unwrap();
    }
    zip.finish().unwrap();
}

/// Authors come back as one element, see `Metadata::byline`.
fn stored(metadata: Metadata) -> Metadata {
    Metadata {
        authors: vec![metadata.byline()],
        ..metadata
    }
}

fn wanted() -> Metadata {
    Metadata {
        title: "Nuovo".into(),
        authors: vec!["Ada Uno".into(), "Bea Due".into()],
        language: "it".into(),
    }
}

#[test]
fn edit_updates_book_and_database_and_keeps_progress() {
    let root = fake_kobo(222);
    let original = fs::read(root.path().join(BOOK)).unwrap();
    let kobo = Kobo::open(root.path()).unwrap();
    let backups = tempfile::tempdir().unwrap();

    let prepared = PreparedEdit::new(&kobo, Path::new(BOOK), &wanted()).unwrap();
    assert_eq!(fs::read(root.path().join(BOOK)).unwrap(), original);
    let backup = prepared.apply(backups.path()).unwrap();

    assert_eq!(
        read_metadata(&root.path().join(BOOK)).unwrap(),
        stored(wanted())
    );
    let mut backup = zip::ZipArchive::new(File::open(backup).unwrap()).unwrap();
    let mut saved = Vec::new();
    std::io::copy(&mut backup.by_name(BOOK).unwrap(), &mut saved).unwrap();
    assert_eq!(saved, original);
    assert!(backup.by_name("KoboReader.sqlite").is_ok());
    let book = &kobo.books().unwrap()[0];
    assert_eq!((book.title.as_str(), book.percent_read), ("Nuovo", 42));
    assert_eq!(book.attribution, "Ada Uno, Bea Due");
    let database = Connection::open(kobo.database()).unwrap();
    let (size, chapter): (u64, String) = database
        .query_row(
            "SELECT a.___FileSize, b.BookTitle FROM content a, content b
             WHERE a.ContentType = 6 AND b.ContentType = 9",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    assert_eq!(size, fs::metadata(root.path().join(BOOK)).unwrap().len());
    assert_eq!(chapter, "Nuovo");
}

#[test]
fn refuses_unknown_schema_pending_wal_and_outside_paths() {
    let prepare = |root: &Path, book: &str| {
        PreparedEdit::new(&Kobo::open(root).unwrap(), Path::new(book), &wanted()).err()
    };
    assert!(prepare(fake_kobo(999).path(), BOOK).is_some());
    let root = fake_kobo(222);
    assert!(prepare(root.path(), "../x.epub").is_some());
    fs::write(root.path().join(".kobo/KoboReader.sqlite-wal"), "x").unwrap();
    assert!(prepare(root.path(), BOOK).is_some());
}

#[test]
fn refuses_to_overwrite_a_database_changed_after_preparation() {
    let root = fake_kobo(222);
    let kobo = Kobo::open(root.path()).unwrap();
    let prepared = PreparedEdit::new(&kobo, Path::new(BOOK), &wanted()).unwrap();
    let database = Connection::open(kobo.database()).unwrap();
    database
        .execute("UPDATE content SET ReadStatus = 2", [])
        .unwrap();
    database.close().unwrap();
    assert!(prepared.apply(root.path()).is_err());
}

#[test]
fn added_books_wait_for_import_and_stay_editable() {
    let root = fake_kobo(222);
    let kobo = Kobo::open(root.path()).unwrap();
    let database = fs::read(kobo.database()).unwrap();
    let source = tempfile::tempdir().unwrap();
    let source = source.path().join("new.epub");
    write_epub(&source);

    assert!(inspect(&kobo, &source).unwrap().duplicate_of.is_some());
    let path = add(&kobo, &source, &wanted(), None).unwrap();
    assert_eq!(path, Path::new("Nuovo - Ada Uno, Bea Due.epub"));
    assert!(add(&kobo, &source, &wanted(), None).is_err());

    let listed = books(&kobo).unwrap();
    assert_eq!(listed.len(), 2);
    let added = listed.iter().find(|book| book.path == path).unwrap();
    assert!(added.pending_import && added.suggestion.is_none());

    let renamed = Metadata {
        title: "Altro".into(),
        ..wanted()
    };
    let backups = tempfile::tempdir().unwrap();
    PreparedEdit::new(&kobo, &path, &renamed)
        .unwrap()
        .apply(backups.path())
        .unwrap();
    assert_eq!(
        read_metadata(&root.path().join(&path)).unwrap(),
        stored(renamed)
    );
    assert_eq!(fs::read(kobo.database()).unwrap(), database);
}

fn run_sql(kobo: &Kobo, sql: &str) {
    let database = Connection::open(kobo.database()).unwrap();
    database.execute_batch(sql).unwrap();
    database.close().unwrap();
}

fn collection_names(kobo: &Kobo) -> Vec<(String, usize)> {
    let items = collections::list(kobo).unwrap().items;
    items.into_iter().map(|c| (c.name, c.books.len())).collect()
}

#[test]
fn collections_follow_the_encoding_of_the_device() {
    for (off, on, kind) in [("0", "1", "integer"), ("'false'", "'true'", "text")] {
        let root = fake_kobo(222);
        let kobo = Kobo::open(root.path()).unwrap();
        let backups = tempfile::tempdir().unwrap();
        let books = [PathBuf::from(BOOK)];
        let save = |current: Option<&str>, name: &str, books: &[PathBuf]| {
            collections::save(&kobo, current, name, books, backups.path())
        };

        // Without a model made by the device, the encoding is unknown.
        assert!(!collections::list(&kobo).unwrap().can_create);
        assert!(save(None, "Classici", &books).is_err());
        run_sql(
            &kobo,
            &format!(
                "INSERT INTO Shelf VALUES ('2026', 'a', 'Mia', '2026', 'Mia', 'UserTag', {off}, {on}, {on});
                 INSERT INTO ShelfContent VALUES ('Mia', 'store-book', '2026', {off}, {on});
                 INSERT INTO Shelf VALUES ('2026', 'b', 'Shortlist', '2026', 'x', 'SystemTag', {off}, {on}, {on});"
            ),
        );

        save(None, " Classici ", &books).unwrap();
        assert!(save(None, "classici", &books).is_err());
        assert!(save(None, "Altra", &["missing.epub".into()]).is_err());
        assert_eq!(
            collection_names(&kobo),
            [("Classici".into(), 1), ("Mia".into(), 0)]
        );
        let database = Connection::open(kobo.database()).unwrap();
        let mismatched: i64 = database
            .query_row(
                "SELECT count(*) FROM (SELECT _IsDeleted d, _IsSynced s FROM Shelf
                 UNION ALL SELECT _IsDeleted, _IsSynced FROM ShelfContent)
                 WHERE typeof(d) <> ?1 OR typeof(s) <> ?1",
                [kind],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(mismatched, 0);
        database.close().unwrap();

        // Renaming and emptying keep the store book, which Dogear cannot see.
        save(Some("Mia"), "Nostra", &books).unwrap();
        // A book moves: it is never in two collections.
        assert_eq!(
            collection_names(&kobo),
            [("Classici".into(), 0), ("Nostra".into(), 1)]
        );
        save(Some("Nostra"), "Nostra", &[]).unwrap();
        let database = Connection::open(kobo.database()).unwrap();
        let kept: String = database
            .query_row(
                "SELECT group_concat(ContentId) FROM ShelfContent WHERE ShelfName = 'Nostra'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(kept, "store-book");
        database.close().unwrap();

        // A synced collection stays as deleted, a local one disappears.
        collections::delete(&kobo, "Nostra", backups.path()).unwrap();
        collections::delete(&kobo, "Classici", backups.path()).unwrap();
        assert!(collection_names(&kobo).is_empty());
        save(None, "Nostra", &books).unwrap();
        assert_eq!(collection_names(&kobo), [("Nostra".into(), 1)]);
        assert_eq!(kobo.books().unwrap()[0].percent_read, 42);
    }
}

#[test]
fn mirror_copies_changes_and_never_loses_books() {
    let root = fake_kobo(222);
    let kobo = Kobo::open(root.path()).unwrap();
    let (folder, backups) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let sync = || mirror::sync(&kobo, folder.path(), backups.path()).unwrap();
    let saved = || fs::read_dir(backups.path()).unwrap().count();
    fs::create_dir(root.path().join("Sub")).unwrap();
    write_epub(&root.path().join("Sub/other.epub"));

    assert_eq!(sync().copied, 2);
    assert_eq!(sync().copied, 0);
    assert_eq!(saved(), 0);

    // A changed book replaces the copy, which is saved first.
    PreparedEdit::new(&kobo, Path::new(BOOK), &wanted())
        .unwrap()
        .apply(backups.path())
        .unwrap();
    let before = saved();
    assert_eq!(sync().copied, 1);
    assert_eq!(saved(), before + 1);
    assert_eq!(
        read_metadata(&folder.path().join(BOOK)).unwrap(),
        stored(wanted())
    );

    // A damaged book does not.
    fs::write(root.path().join(BOOK), "damaged").unwrap();
    let report = sync();
    assert_eq!((report.copied, report.failed.len()), (0, 1));
    assert_eq!(
        read_metadata(&folder.path().join(BOOK)).unwrap(),
        stored(wanted())
    );

    // A lost book stays in the folder and returns under the same path.
    fs::remove_file(root.path().join("Sub/other.epub")).unwrap();
    fs::remove_dir(root.path().join("Sub")).unwrap();
    let copies = folder.path().canonicalize().unwrap();
    let missing = sync().only_here;
    assert_eq!(missing, [copies.join("Sub/other.epub")]);
    let restored = add(&kobo, &missing[0], &wanted(), Some(&copies)).unwrap();
    assert_eq!(restored, Path::new("Sub/other.epub"));
    assert!(sync().only_here.is_empty());

    assert!(mirror::sync(&kobo, root.path(), backups.path()).is_err());
    assert!(mirror::sync(&kobo, &folder.path().join("gone"), backups.path()).is_err());
}

#[test]
fn accented_names_match_the_database_in_any_unicode_form() {
    let root = fake_kobo(222);
    let kobo = Kobo::open(root.path()).unwrap();
    let decomposed = BOOK.replace('è', "e\u{300}");
    assert_ne!(decomposed, BOOK);
    fs::rename(root.path().join(BOOK), root.path().join("moved")).unwrap();
    fs::rename(root.path().join("moved"), root.path().join(&decomposed)).unwrap();

    let listed = books(&kobo).unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].path, Path::new(BOOK));
    assert_eq!(
        (listed[0].pending_import, listed[0].percent_read),
        (false, 42)
    );
}
