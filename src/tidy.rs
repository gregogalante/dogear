//! Conservative fixes for common metadata problems. Always proposed to the
//! user, never applied silently.
use crate::epub::Metadata;
use std::path::Path;

pub fn suggest(metadata: &Metadata, path: &Path) -> Metadata {
    let (file_title, file_author) = from_file_name(path);
    let mut title = strip_edition(&metadata.title);
    if title.is_empty() {
        title = file_title;
    }
    let mut authors: Vec<String> = metadata
        .authors
        .iter()
        .flat_map(|a| tidy_author(a))
        .collect();
    if authors.is_empty() {
        authors = file_author.iter().flat_map(|a| tidy_author(a)).collect();
    }
    let language = match metadata.language.len() {
        2 => metadata.language.to_lowercase(),
        _ => metadata.language.clone(),
    };
    Metadata {
        title,
        authors,
        language,
    }
}

/// "Title (Italian Edition)" → "Title"
fn strip_edition(title: &str) -> String {
    let title = title.trim();
    match title.rfind('(') {
        Some(start) if start > 0 && title.to_lowercase().ends_with(" edition)") => {
            title[..start].trim_end().to_owned()
        }
        _ => title.to_owned(),
    }
}

/// "Rossi, Ada" → "Ada Rossi"; "Ada Rossi, Bea Verdi" → two authors.
/// Anything less clear is left alone.
fn tidy_author(author: &str) -> Vec<String> {
    let author = author.trim_matches([' ', '-', ',']);
    if author.is_empty() {
        return Vec::new();
    }
    let parts: Vec<&str> = author.split(',').map(str::trim).collect();
    let words = |part: &&str| part.split_whitespace().count();
    match parts[..] {
        [last, first] if words(&last) == 1 && words(&first) == 1 => {
            vec![format!("{first} {last}")]
        }
        _ if parts.len() > 1 && parts.iter().all(|part| words(part) > 1) => {
            parts.into_iter().map(str::to_owned).collect()
        }
        _ => vec![author.to_owned()],
    }
}

/// Reads "Title (Author) (site).epub", the usual name of downloaded books.
fn from_file_name(path: &Path) -> (String, Option<String>) {
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    let mut groups = stem.split(" (");
    let title = groups.next().unwrap_or_default().trim().to_owned();
    let author = groups
        .map(|group| group.trim_end_matches(')').trim())
        .filter(|group| !group.contains("lib.") && !group.contains("library"))
        .last()
        .map(str::to_owned);
    (title, author)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tidied(title: &str, author: &str, language: &str) -> (String, String, String) {
        let metadata = Metadata {
            title: title.into(),
            authors: vec![author.into()],
            language: language.into(),
        };
        let result = suggest(
            &metadata,
            Path::new("From File (Ada Uno) (z-library.sk, 1lib.sk).epub"),
        );
        (result.title, result.authors.join("; "), result.language)
    }

    #[test]
    fn fixes_common_problems() {
        assert_eq!(
            tidied("A (x) (Italian Edition)", "Mencarelli, Daniele", "IT"),
            ("A (x)".into(), "Daniele Mencarelli".into(), "it".into())
        );
        assert_eq!(
            tidied("A", "Enrico Uno, Liliana Due", "it").1,
            "Enrico Uno; Liliana Due"
        );
        assert_eq!(tidied("A", "Christiane F -", "UND").1, "Christiane F");
        let missing = tidied("", "", "");
        assert_eq!(
            (missing.0.as_str(), missing.1.as_str()),
            ("From File", "Ada Uno")
        );
    }

    #[test]
    fn leaves_clean_or_unclear_values_alone() {
        for author in ["V. S. Alexander", "Levi, Primo Michele", "Plato"] {
            assert_eq!(
                tidied("Noi, i ragazzi (1981)", author, "it-IT"),
                (
                    "Noi, i ragazzi (1981)".into(),
                    author.into(),
                    "it-IT".into()
                )
            );
        }
    }
}
