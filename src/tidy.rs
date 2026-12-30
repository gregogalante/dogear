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
        .filter_map(|a| tidy_author(a))
        .collect();
    if authors.is_empty() {
        authors = file_author.iter().filter_map(|a| tidy_author(a)).collect();
    }
    if authors.len() > 1 {
        // The device drops every author but the first when they are separate.
        authors = vec![authors.join(", ")];
    }
    let language = tidy_language(&metadata.language);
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

/// "it-IT", "IT", "ita" and "Italian" → "it". Unknown values are left alone.
fn tidy_language(language: &str) -> String {
    const ALIASES: [(&str, &[&str]); 12] = [
        ("it", &["ita", "italian", "italiano"]),
        ("en", &["eng", "english", "inglese"]),
        ("fr", &["fra", "fre", "french", "français", "francese"]),
        ("de", &["deu", "ger", "german", "deutsch", "tedesco"]),
        ("es", &["spa", "spanish", "español", "spagnolo"]),
        ("pt", &["por", "portuguese", "português", "portoghese"]),
        ("nl", &["nld", "dut", "dutch", "nederlands", "olandese"]),
        ("ru", &["rus", "russian", "russo"]),
        ("ja", &["jpn", "japanese", "giapponese"]),
        ("zh", &["zho", "chi", "chinese", "cinese"]),
        ("el", &["ell", "gre", "greek", "greco"]),
        ("la", &["lat", "latin", "latino"]),
    ];
    let lower = language.trim().to_lowercase();
    let base = lower.split(['-', '_']).next().unwrap_or_default();
    if base == "zh" && base != lower {
        // The region tells simplified from traditional characters.
        return language.to_owned();
    }
    if base.len() == 2 && base.chars().all(|c| c.is_ascii_lowercase()) {
        return base.to_owned();
    }
    ALIASES
        .iter()
        .find(|(_, names)| names.contains(&base))
        .map_or_else(|| language.to_owned(), |(code, _)| (*code).to_owned())
}

/// "Rossi, Ada" → "Ada Rossi". Anything less clear is left alone.
fn tidy_author(author: &str) -> Option<String> {
    let author = author.trim_matches([' ', '-', ',']);
    if author.is_empty() {
        return None;
    }
    let is_word = |part: &str| part.split_whitespace().count() == 1;
    Some(match author.split_once(',') {
        Some((last, first)) if is_word(last) && is_word(first) && !first.contains(',') => {
            format!("{} {}", first.trim(), last.trim())
        }
        _ => author.to_owned(),
    })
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
        assert_eq!(tidied("A", "Christiane F -", "UND").1, "Christiane F");
        let missing = tidied("", "", "");
        assert_eq!(
            (missing.0.as_str(), missing.1.as_str()),
            ("From File", "Ada Uno")
        );
    }

    #[test]
    fn languages_use_two_letters() {
        for language in ["it", "IT", "it-IT", "it_IT", "ita", "Italiano"] {
            assert_eq!(tidy_language(language), "it");
        }
        assert_eq!(tidy_language("en-US"), "en");
        for language in ["", "UND", "zh-TW", "tlh"] {
            assert_eq!(tidy_language(language), language);
        }
    }

    #[test]
    fn merges_separate_authors() {
        let metadata = Metadata {
            title: "A".into(),
            authors: vec!["Ada Uno".into(), "Due, Bea".into()],
            language: "it".into(),
        };
        let result = suggest(&metadata, Path::new("a.epub"));
        assert_eq!(result.authors, ["Ada Uno, Bea Due"]);
    }

    #[test]
    fn leaves_clean_or_unclear_values_alone() {
        for author in [
            "V. S. Alexander",
            "Enrico Uno, Liliana Due",
            "Levi, Primo Michele",
            "Plato",
        ] {
            assert_eq!(
                tidied("Noi, i ragazzi (1981)", author, "it"),
                ("Noi, i ragazzi (1981)".into(), author.into(), "it".into())
            );
        }
    }
}
