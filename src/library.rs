use crate::{
    device::Kobo,
    epub::{self, Metadata},
    tidy,
};
use anyhow::Result;
use serde::Serialize;
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
};
use unicode_normalization::UnicodeNormalization;

#[derive(Debug, Serialize)]
pub struct LibraryBook {
    /// Path relative to the device root, spelled as in the device database.
    pub path: PathBuf,
    /// As written in the EPUB.
    pub metadata: Metadata,
    /// Present when the metadata, or what the device shows, can be improved.
    pub suggestion: Option<Metadata>,
    pub percent_read: i64,
    pub finished: bool,
    /// Copied to the device, which has not imported it yet.
    pub pending_import: bool,
    /// Why the EPUB cannot be read.
    pub error: Option<String>,
}

pub fn books(kobo: &Kobo) -> Result<Vec<LibraryBook>> {
    let mut known: HashMap<String, _> = kobo
        .books()?
        .into_iter()
        .map(|book| (comparable(&book.path), book))
        .collect();
    let mut books: Vec<_> = kobo
        .epub_files()
        .into_iter()
        .map(|path| {
            let device = known.remove(&comparable(&path));
            let path = device.as_ref().map_or(path, |book| book.path.clone());
            let (metadata, error) = match epub::read_metadata(&kobo.root.join(&path)) {
                Ok(metadata) => (metadata, None),
                Err(error) => (Metadata::default(), Some(format!("{error:#}"))),
            };
            let suggested = tidy::suggest(&metadata, &path);
            let shown_correctly = device.as_ref().is_none_or(|book| {
                book.title == metadata.title && book.attribution == metadata.byline()
            });
            let improvable = error.is_none() && (suggested != metadata || !shown_correctly);
            LibraryBook {
                metadata,
                suggestion: improvable.then_some(suggested),
                percent_read: device.as_ref().map_or(0, |book| book.percent_read),
                finished: device.as_ref().is_some_and(|book| book.read_status == 2),
                pending_import: device.is_none(),
                path,
                error,
            }
        })
        .collect();
    books.sort_by_key(|book| book.metadata.title.to_lowercase());
    Ok(books)
}

/// macOS lists accented names decomposed (`e` + accent), the device stores them
/// composed (`è`). Both open the same file, but they are different strings.
fn comparable(path: &Path) -> String {
    path.to_string_lossy().nfc().collect()
}
