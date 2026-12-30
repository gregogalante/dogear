use anyhow::{bail, ensure, Context, Result};
use roxmltree::{Document, Node, ParsingOptions};
use std::{
    collections::HashSet,
    fs::File,
    io::{Read, Write},
    ops::Range,
    path::Path,
};
use zip::{write::SimpleFileOptions, ZipArchive, ZipWriter};

const DC: &str = "http://purl.org/dc/elements/1.1/";
const OPF: &str = "http://www.idpf.org/2007/opf";
const MAX_XML_BYTES: u64 = 16 * 1024 * 1024;
const MAX_COVER_BYTES: u64 = 32 * 1024 * 1024;

#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Metadata {
    pub title: String,
    pub authors: Vec<String>,
    pub language: String,
}

impl Metadata {
    /// The authors as the device shows them, and as the EPUB stores them.
    pub fn byline(&self) -> String {
        self.authors.join(", ")
    }
}

type Archive = ZipArchive<File>;

pub fn read_metadata(path: &Path) -> Result<Metadata> {
    let mut archive = open(path)?;
    let opf_name = opf_name(&mut archive)?;
    parse_metadata(&read_text(&mut archive, &opf_name)?)
}

/// Reads the whole book, which makes the zip crate check every CRC.
pub fn check(path: &Path) -> Result<()> {
    let mut archive = open(path)?;
    for index in 0..archive.len() {
        std::io::copy(&mut archive.by_index(index)?, &mut std::io::sink())
            .with_context(|| format!("Damaged EPUB: {}", path.display()))?;
    }
    Ok(())
}

/// Bytes of the cover image, when the book declares one.
pub fn read_cover(path: &Path) -> Result<Option<Vec<u8>>> {
    let mut archive = open(path)?;
    let opf_name = opf_name(&mut archive)?;
    let opf = read_text(&mut archive, &opf_name)?;
    let Some(href) = cover_href(&parse(&opf)?) else {
        return Ok(None);
    };
    let Ok(entry) = archive.by_name(&resolve(&opf_name, &href)) else {
        return Ok(None);
    };
    let mut image = Vec::new();
    entry.take(MAX_COVER_BYTES).read_to_end(&mut image)?;
    Ok(Some(image))
}

fn cover_href(opf: &Document) -> Option<String> {
    let declared = opf
        .descendants()
        .find(|node| node.tag_name().name() == "meta" && node.attribute("name") == Some("cover"))
        .and_then(|node| node.attribute("content"));
    let images: Vec<_> = opf
        .descendants()
        .filter(|node| node.tag_name().name() == "item")
        .filter(|item| {
            item.attribute("media-type")
                .is_some_and(|kind| kind.starts_with("image/"))
        })
        .collect();
    let mentions_cover = |value: Option<&str>| {
        value.is_some_and(|value| {
            let value = value.to_lowercase();
            value.contains("cover") || value.contains("copertina")
        })
    };
    images
        .iter()
        .find(|item| {
            item.attribute("properties")
                .is_some_and(|value| value.split(' ').any(|p| p == "cover-image"))
        })
        .or_else(|| {
            images
                .iter()
                .find(|item| declared.is_some() && item.attribute("id") == declared)
        })
        .or_else(|| {
            images.iter().find(|item| {
                mentions_cover(item.attribute("id")) || mentions_cover(item.attribute("href"))
            })
        })
        .and_then(|item| item.attribute("href"))
        .map(str::to_owned)
}

/// Turns a link inside the package document into a ZIP entry name.
fn resolve(opf_name: &str, href: &str) -> String {
    let href = percent_encoding::percent_decode_str(href).decode_utf8_lossy();
    let mut parts: Vec<&str> = opf_name.split('/').collect();
    parts.pop();
    for part in href.split('/') {
        match part {
            "." | "" => {}
            ".." => {
                parts.pop();
            }
            part => parts.push(part),
        }
    }
    parts.join("/")
}

/// Writes a copy of `source` with new metadata. Every other entry is copied
/// without recompression, in the original order.
pub fn write_metadata(source: &Path, destination: &Path, metadata: &Metadata) -> Result<()> {
    let mut archive = open(source)?;
    ensure!(
        archive.index_for_name("META-INF/rights.xml").is_none(),
        "DRM-protected books cannot be edited"
    );
    let opf_name = opf_name(&mut archive)?;
    let opf = rewrite_opf(&read_text(&mut archive, &opf_name)?, metadata)?;

    let mut writer = ZipWriter::new(File::create(destination)?);
    for index in 0..archive.len() {
        let entry = archive.by_index_raw(index)?;
        if entry.name()? == opf_name {
            writer.start_file(&opf_name, SimpleFileOptions::default())?;
            writer.write_all(opf.as_bytes())?;
        } else {
            writer.raw_copy_file(entry)?;
        }
    }
    writer.finish()?.sync_all()?;
    verify(source, destination, metadata)
}

fn verify(source: &Path, destination: &Path, metadata: &Metadata) -> Result<()> {
    let written = read_metadata(destination)?;
    ensure!(
        written.title == metadata.title
            && written.byline() == metadata.byline()
            && written.language == metadata.language,
        "Metadata verification failed"
    );
    let (mut before, mut after) = (open(source)?, open(destination)?);
    ensure!(before.len() == after.len(), "EPUB entry count changed");
    let opf_name = opf_name(&mut after)?;
    for index in 0..before.len() {
        let expected = before.by_index_raw(index)?;
        let mut actual = after.by_index(index)?;
        let name = expected.name()?.into_owned();
        ensure!(name == actual.name()?, "EPUB entry order changed");
        if name != opf_name {
            ensure!(expected.crc32() == actual.crc32(), "Entry changed: {name}");
        }
        // Reading to the end makes the zip crate check the CRC.
        std::io::copy(&mut actual, &mut std::io::sink())
            .with_context(|| format!("Corrupted entry: {name}"))?;
    }
    Ok(())
}

fn open(path: &Path) -> Result<Archive> {
    let file = File::open(path).with_context(|| format!("Cannot open {}", path.display()))?;
    ZipArchive::new(file).with_context(|| format!("Not a valid EPUB: {}", path.display()))
}

fn read_text(archive: &mut Archive, name: &str) -> Result<String> {
    let entry = archive
        .by_name(name)
        .with_context(|| format!("Missing {name}"))?;
    let mut text = String::new();
    entry
        .take(MAX_XML_BYTES + 1)
        .read_to_string(&mut text)
        .with_context(|| format!("{name} is not valid UTF-8"))?;
    ensure!(text.len() as u64 <= MAX_XML_BYTES, "{name} is too large");
    Ok(text.trim_start_matches('\u{feff}').to_owned())
}

fn opf_name(archive: &mut Archive) -> Result<String> {
    let container = read_text(archive, "META-INF/container.xml")?;
    let document = parse(&container)?;
    let name = document
        .descendants()
        .find(|node| node.tag_name().name() == "rootfile")
        .and_then(|node| node.attribute("full-path"))
        .context("The EPUB container has no package document")?;
    Ok(name.to_owned())
}

fn parse(text: &str) -> Result<Document<'_>> {
    let options = ParsingOptions {
        allow_dtd: true,
        ..Default::default()
    };
    Document::parse_with_options(text, options).context("Invalid XML")
}

fn metadata_node<'a, 'input>(document: &'a Document<'input>) -> Result<Node<'a, 'input>> {
    document
        .root_element()
        .children()
        .find(|node| node.tag_name().name() == "metadata")
        .context("The package document has no metadata")
}

fn dc_elements<'a, 'input: 'a>(
    metadata: Node<'a, 'input>,
    name: &'static str,
) -> impl Iterator<Item = Node<'a, 'input>> {
    // Descendants, not children: EPUB 1 nests these in `dc-metadata`.
    metadata
        .descendants()
        .filter(move |node| node.has_tag_name((DC, name)))
}

fn text_of(node: Node) -> String {
    let text: String = node
        .descendants()
        .filter(Node::is_text)
        .filter_map(|n| n.text())
        .collect();
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn parse_metadata(opf: &str) -> Result<Metadata> {
    let document = parse(opf)?;
    let metadata = metadata_node(&document)?;
    let first = |name| {
        dc_elements(metadata, name)
            .next()
            .map(text_of)
            .unwrap_or_default()
    };
    Ok(Metadata {
        title: first("title"),
        authors: authors(metadata)
            .into_iter()
            .map(text_of)
            .filter(|name| !name.is_empty())
            .collect(),
        language: first("language"),
    })
}

/// Creators without a role count as authors; translators, editors and so on do not.
fn authors<'a, 'input>(metadata: Node<'a, 'input>) -> Vec<Node<'a, 'input>> {
    dc_elements(metadata, "creator")
        .filter(|creator| {
            let role = creator.attribute((OPF, "role")).map(str::to_owned);
            let role = role.or_else(|| refined_role(metadata, creator.attribute("id")?));
            role.is_none_or(|role| role == "aut")
        })
        .collect()
}

fn refined_role(metadata: Node, id: &str) -> Option<String> {
    metadata
        .descendants()
        .find(|node| refines(node, id) && node.attribute("property") == Some("role"))
        .map(text_of)
}

fn refines(node: &Node, id: &str) -> bool {
    node.attribute("refines")
        .and_then(|target| target.strip_prefix('#'))
        == Some(id)
}

/// Splices only the changed elements into the original text, so everything the
/// parser does not model (comments, prefixes, vendor metadata) survives.
fn rewrite_opf(opf: &str, wanted: &Metadata) -> Result<String> {
    ensure!(!wanted.title.trim().is_empty(), "The title cannot be empty");
    let current = parse_metadata(opf)?;
    let document = parse(opf)?;
    let metadata = metadata_node(&document)?;
    let mut edits: Vec<(Range<usize>, String)> = Vec::new();
    let mut additions = String::new();

    for (name, old, new) in [
        ("title", &current.title, &wanted.title),
        ("language", &current.language, &wanted.language),
    ] {
        if old == new {
            continue;
        }
        let existing = dc_elements(metadata, name).next();
        if let Some(node) = existing {
            edits.push((node.range(), String::new()));
        }
        if !new.is_empty() {
            let id = existing.and_then(|node| node.attribute("id"));
            additions.push_str(&dc_element(metadata, name, id, new));
        }
    }

    // One element for all authors: the device shows only the first one.
    let old = authors(metadata);
    if old.len() > 1 || current.byline() != wanted.byline() {
        let ids: HashSet<_> = old.iter().filter_map(|node| node.attribute("id")).collect();
        edits.extend(old.iter().map(|node| (node.range(), String::new())));
        // Roles and sort names of removed authors would dangle.
        edits.extend(
            metadata
                .descendants()
                .filter(|node| ids.iter().any(|id| refines(node, id)))
                .map(|node| (node.range(), String::new())),
        );
        if !wanted.authors.is_empty() {
            additions.push_str(&dc_element(metadata, "creator", None, &wanted.byline()));
        }
    }

    if !additions.is_empty() {
        edits.push(insertion(opf, metadata, additions)?);
    }
    edits.sort_by_key(|(range, _)| range.start);
    let mut result = String::with_capacity(opf.len());
    let mut position = 0;
    for (range, replacement) in edits {
        ensure!(range.start >= position, "Unsupported nested metadata");
        result.push_str(&opf[position..range.start]);
        result.push_str(&replacement);
        position = range.end;
    }
    result.push_str(&opf[position..]);
    // The output is always UTF-8, and so was the input.
    Ok(result)
}

/// Inserts right before the first child, inside `dc-metadata` when present.
fn insertion(opf: &str, metadata: Node, text: String) -> Result<(Range<usize>, String)> {
    let parent = metadata
        .children()
        .find(|node| node.tag_name().name() == "dc-metadata")
        .unwrap_or(metadata);
    let Some(first) = parent.first_child() else {
        bail!("The package metadata is empty");
    };
    let start = first.range().start;
    debug_assert!(opf.is_char_boundary(start));
    Ok((start..start, text))
}

fn dc_element(scope: Node, name: &str, id: Option<&str>, value: &str) -> String {
    let id = id
        .map(|id| format!(" id=\"{}\"", escape(id)))
        .unwrap_or_default();
    let value = escape(value);
    match scope.lookup_prefix(DC) {
        Some(prefix) if !prefix.is_empty() => {
            format!("\n    <{prefix}:{name}{id}>{value}</{prefix}:{name}>")
        }
        _ => format!("\n    <dc:{name} xmlns:dc=\"{DC}\"{id}>{value}</dc:{name}>"),
    }
}

fn escape(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wanted() -> Metadata {
        Metadata {
            title: "Noi & <loro>".into(),
            authors: vec!["Ada Uno".into(), "Bea Due".into()],
            language: "it".into(),
        }
    }

    fn check(opf: &str) -> String {
        let result = rewrite_opf(opf, &wanted()).unwrap();
        let written = parse_metadata(&result).unwrap();
        assert_eq!(written.title, wanted().title);
        assert_eq!(written.authors, ["Ada Uno, Bea Due"]);
        assert_eq!(written.language, wanted().language);
        result
    }

    #[test]
    fn fills_missing_metadata() {
        let result = check(
            r#"<package xmlns="http://www.idpf.org/2007/opf" xmlns:dc="http://purl.org/dc/elements/1.1/"><metadata>
            <dc:identifier id="x"/><meta name="cover" content="c"/></metadata></package>"#,
        );
        assert!(result.contains(r#"<dc:identifier id="x"/><meta name="cover" content="c"/>"#));
    }

    #[test]
    fn replaces_authors_and_keeps_translator_and_ids() {
        let result = check(
            r##"<package xmlns="http://www.idpf.org/2007/opf"><metadata xmlns:dc="http://purl.org/dc/elements/1.1/"><!-- keep -->
            <dc:title id="t">Old</dc:title><meta refines="#t" property="title-type">main</meta>
            <dc:creator id="a">Old Author</dc:creator><meta refines="#a" property="role">aut</meta>
            <dc:creator id="b">Translator</dc:creator><meta refines="#b" property="role">trl</meta>
            <dc:language>en</dc:language></metadata></package>"##,
        );
        assert!(result.contains("<!-- keep -->") && result.contains(r#"<dc:title id="t">Noi"#));
        assert!(result.contains(">Translator<") && !result.contains("Old"));
        assert!(!result.contains("\"#a\"") && result.contains("\"#b\""));
    }

    #[test]
    fn supports_epub1_and_unusual_prefixes() {
        check(
            r#"<package xmlns="http://www.idpf.org/2007/opf"><metadata><dc-metadata xmlns:d="http://purl.org/dc/elements/1.1/">
            <d:title>Old</d:title></dc-metadata><x-metadata/></metadata></package>"#,
        );
    }

    #[test]
    fn unchanged_metadata_leaves_the_text_untouched() {
        let once = check(
            r#"<package xmlns:dc="http://purl.org/dc/elements/1.1/"><metadata> <dc:title>A</dc:title></metadata></package>"#,
        );
        assert_eq!(rewrite_opf(&once, &wanted()).unwrap(), once);
    }

    #[test]
    fn merges_separate_authors_even_when_nothing_else_changes() {
        check(
            r#"<package xmlns:dc="http://purl.org/dc/elements/1.1/"><metadata> <dc:title>Noi &amp; &lt;loro></dc:title>
            <dc:creator>Ada Uno</dc:creator><dc:creator>Bea Due</dc:creator><dc:language>it</dc:language></metadata></package>"#,
        );
    }

    #[test]
    fn finds_covers() {
        let href = |items: &str| {
            cover_href(
                &parse(&format!(
                    r#"<package><meta name="cover" content="c1"/>{items}</package>"#
                ))
                .unwrap(),
            )
        };
        assert_eq!(
            href(r#"<item id="c1" href="a%20b.jpg" media-type="image/jpeg"/>"#).as_deref(),
            Some("a%20b.jpg")
        );
        assert_eq!(
            href(r#"<item id="x" href="Copertina.png" media-type="image/png"/>"#).as_deref(),
            Some("Copertina.png")
        );
        assert_eq!(
            href(r#"<item id="c1" href="c.html" media-type="text/html"/>"#),
            None
        );
        assert_eq!(
            resolve("OEBPS/x/o.opf", "../img/a%20b.jpg"),
            "OEBPS/img/a b.jpg"
        );
    }

    #[test]
    fn rejects_empty_title() {
        assert!(rewrite_opf("<package/>", &Metadata::default()).is_err());
    }
}
