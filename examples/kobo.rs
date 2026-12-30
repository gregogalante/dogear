//! Command-line access to the engine:
//!   kobo list ROOT
//!   kobo edit ROOT BOOK TITLE AUTHORS LANGUAGE [BACKUP_DIR]
//! AUTHORS is separated by `;`. Without BACKUP_DIR, `edit` is a dry run.
use anyhow::{bail, Result};
use dogear_core::{device::Kobo, edit::PreparedEdit, epub::Metadata, library};
use std::path::Path;

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["list", root] => list(root),
        ["edit", root, book, title, authors, language] => {
            edit(root, book, title, authors, language, None)
        }
        ["edit", root, book, title, authors, language, backups] => {
            edit(root, book, title, authors, language, Some(backups))
        }
        _ => {
            bail!("Usage: kobo list ROOT | kobo edit ROOT BOOK TITLE AUTHORS LANGUAGE [BACKUP_DIR]")
        }
    }
}

fn list(root: &str) -> Result<()> {
    let kobo = Kobo::open(Path::new(root))?;
    println!("Firmware {}", kobo.firmware);
    for book in library::books(&kobo)? {
        println!(
            "{} {:>3}% {} | {} | {}",
            if book.pending_import { "new" } else { "ok " },
            book.percent_read,
            book.metadata.title,
            book.metadata.byline(),
            book.metadata.language
        );
    }
    Ok(())
}

fn edit(
    root: &str,
    book: &str,
    title: &str,
    authors: &str,
    language: &str,
    backups: Option<&str>,
) -> Result<()> {
    let metadata = Metadata {
        title: title.into(),
        authors: authors
            .split(';')
            .map(|author| author.trim().to_owned())
            .filter(|author| !author.is_empty())
            .collect(),
        language: language.into(),
    };
    let prepared = PreparedEdit::new(&Kobo::open(Path::new(root))?, Path::new(book), &metadata)?;
    println!("Before: {:?}\nAfter:  {metadata:?}", prepared.before);
    match backups {
        Some(backups) => println!(
            "Written. Backup: {}",
            prepared.apply(Path::new(backups))?.display()
        ),
        None => println!("Dry run: device unchanged."),
    }
    Ok(())
}
