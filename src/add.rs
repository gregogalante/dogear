use crate::{
    device::Kobo,
    epub::{self, Metadata},
    files::replace_verified,
    tidy,
};
use anyhow::{ensure, Context, Result};
use serde::Serialize;
use std::{
    fs,
    path::{Path, PathBuf},
};

/// FAT32 allows 255 characters; the staging suffix must fit too.
const MAX_NAME_CHARS: usize = 150;

#[derive(Debug, Serialize)]
pub struct Candidate {
    pub source: PathBuf,
    /// Already tidied: the user confirms or changes it before the copy.
    pub metadata: Metadata,
    pub duplicate_of: Option<String>,
}

pub fn inspect(kobo: &Kobo, source: &Path) -> Result<Candidate> {
    let metadata = tidy::suggest(&epub::read_metadata(source)?, source);
    let title = comparable(&metadata.title);
    let duplicate_of = kobo
        .books()?
        .into_iter()
        .map(|book| book.title)
        .chain(kobo.epub_files().iter().filter_map(|path| {
            path.file_stem()
                .map(|name| name.to_string_lossy().into_owned())
        }))
        .find(|existing| {
            !title.is_empty()
                && (comparable(existing) == title || *existing == file_stem(&metadata))
        });
    Ok(Candidate {
        source: source.to_owned(),
        metadata,
        duplicate_of,
    })
}

/// The device imports the new file by itself when it is ejected. A book coming
/// back from `copies` keeps its path there, so it is not copied twice.
pub fn add(
    kobo: &Kobo,
    source: &Path,
    metadata: &Metadata,
    copies: Option<&Path>,
) -> Result<PathBuf> {
    let relative = copies
        .and_then(|folder| source.strip_prefix(folder).ok())
        .filter(|path| is_valid_on_fat(path))
        .map(Path::to_owned)
        .unwrap_or_else(|| PathBuf::from(format!("{}.epub", file_stem(metadata))));
    let destination = kobo.book_path(&relative)?;
    ensure!(
        !destination.exists(),
        "A file named {} is already on the Kobo",
        relative.display()
    );
    let workspace = tempfile::tempdir()?;
    let prepared = workspace.path().join("book.epub");
    epub::write_metadata(source, &prepared, metadata)?;
    let free = fs2::available_space(&kobo.root).context("Cannot read the free space")?;
    ensure!(
        fs::metadata(&prepared)?.len() < free,
        "Not enough space on the Kobo"
    );
    fs::create_dir_all(destination.parent().context("Invalid book path")?)?;
    replace_verified(&prepared, &destination)?;
    Ok(relative)
}

fn is_valid_on_fat(path: &Path) -> bool {
    path.iter().all(|name| {
        name.to_str().is_some_and(|name| {
            name.chars().count() <= 240
                && !name.starts_with('.')
                && !name.ends_with(['.', ' '])
                && !name.contains(['\\', ':', '|', '"', '*', '?', '<', '>'])
                && !name.contains(char::is_control)
        })
    })
}

fn comparable(title: &str) -> String {
    title
        .chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

fn file_stem(metadata: &Metadata) -> String {
    let mut name = metadata.title.clone();
    if !metadata.authors.is_empty() {
        name = format!("{name} - {}", metadata.authors.join(", "));
    }
    let name: String = name
        .chars()
        .map(|c| match c {
            '/' | '\\' | ':' | '|' => '-',
            '"' | '*' | '?' | '<' | '>' => ' ',
            c if c.is_control() => ' ',
            c => c,
        })
        .collect();
    let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
    let name: String = name.chars().take(MAX_NAME_CHARS).collect();
    // A leading dot would hide the book, a trailing one is invalid on FAT.
    let name = name.trim_matches(['.', ' ']);
    if name.is_empty() { "Untitled" } else { name }.to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_names_are_valid_on_fat() {
        let name = |title: &str| {
            file_stem(&Metadata {
                title: title.into(),
                ..Default::default()
            })
        };
        assert_eq!(name("..A/B: \"c\"?  d."), "A-B- c d");
        assert_eq!(name("???"), "Untitled");
        assert_eq!(name(&"è".repeat(400)).chars().count(), MAX_NAME_CHARS);
    }
}
