//! Deck file import and export on disk.

use std::path::Path;

use anyhow::{anyhow, Context, Result};
use meno_core::format::{import_csv, parse_deck, write_deck};
use meno_core::store::{DeckId, Store};

/// Import a deck file (`.csv`, `.tsv`, or the deck text format). Returns the
/// deck name and number of items. `name` overrides the name in the file.
pub fn import_file(
    store: &mut Store,
    path: &Path,
    name: Option<&str>,
) -> Result<(DeckId, String, usize)> {
    let text =
        std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
    let stem = path
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "Imported".into());
    let ext = path
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    let mut deck = match ext.as_str() {
        "csv" => import_csv(&text, &stem, b',')?,
        "tsv" => import_csv(&text, &stem, b'\t')?,
        _ => parse_deck(&text)?,
    };
    if let Some(n) = name {
        deck.name = n.to_string();
    }
    if deck.name.trim().is_empty() {
        deck.name = stem;
    }
    if deck.items.is_empty() {
        return Err(anyhow!("{} contains no questions", path.display()));
    }
    let n = deck.items.len();
    let id = store.import_deck(&deck)?;
    Ok((id, deck.name, n))
}

/// Export a deck to a deck text file.
pub fn export_file(store: &Store, deck: DeckId, path: &Path) -> Result<usize> {
    let d = store
        .export_deck(deck)?
        .ok_or_else(|| anyhow!("no such deck"))?;
    std::fs::write(path, write_deck(&d)).with_context(|| format!("writing {}", path.display()))?;
    Ok(d.items.len())
}

/// Expand a leading `~/` to the home directory.
pub fn expand(path: &str) -> std::path::PathBuf {
    match path.strip_prefix("~/") {
        Some(rest) => std::env::var_os("HOME")
            .map(|h| Path::new(&h).join(rest))
            .unwrap_or_else(|| path.into()),
        None => path.into(),
    }
}

/// Export a deck as an Anki-importable tab-separated text file.
pub fn export_anki_file(store: &Store, deck: DeckId, path: &Path) -> Result<usize> {
    let d = store
        .export_deck(deck)?
        .ok_or_else(|| anyhow!("no such deck"))?;
    std::fs::write(path, meno_core::anki::to_anki_tsv(&d))
        .with_context(|| format!("writing {}", path.display()))?;
    Ok(d.items.len())
}
/// What importing this file would produce, without touching the database.
/// Returns the deck name and the number of questions, or why it cannot be read.
pub fn preview_file(path: &Path) -> Result<(String, usize), String> {
    let text = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
    let stem = path
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_default();
    let ext = path
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    let deck = match ext.as_str() {
        "csv" => import_csv(&text, &stem, b','),
        "tsv" => import_csv(&text, &stem, b'\t'),
        _ => parse_deck(&text),
    }
    .map_err(|e| e.to_string())?;
    let name = if deck.name.trim().is_empty() {
        stem
    } else {
        deck.name
    };
    if deck.items.is_empty() {
        return Err("no questions in this file".into());
    }
    Ok((name, deck.items.len()))
}
#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("meno-files-{}-{}", std::process::id(), name));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn imports_by_extension_and_exports_back() {
        let dir = tmp("a");
        let mut s = Store::open_in_memory().unwrap();
        std::fs::write(
            dir.join("geo.csv"),
            "question,answer\nCapital of France?,Paris\n",
        )
        .unwrap();
        std::fs::write(dir.join("bio.txt"), "# Deck: Bio\n\nQ: x?\nA: y\n").unwrap();
        let (_, name, n) = import_file(&mut s, &dir.join("geo.csv"), None).unwrap();
        assert_eq!((name.as_str(), n), ("geo", 1));
        let (id, name, _) = import_file(&mut s, &dir.join("bio.txt"), Some("Biology")).unwrap();
        assert_eq!(name, "Biology");
        assert_eq!(export_file(&s, id, &dir.join("out.txt")).unwrap(), 1);
        assert!(std::fs::read_to_string(dir.join("out.txt"))
            .unwrap()
            .contains("# Deck: Biology"));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn errors_are_descriptive() {
        let dir = tmp("b");
        let mut s = Store::open_in_memory().unwrap();
        assert!(import_file(&mut s, &dir.join("missing.txt"), None)
            .unwrap_err()
            .to_string()
            .contains("reading"));
        std::fs::write(dir.join("empty.txt"), "# Deck: E\n").unwrap();
        assert!(import_file(&mut s, &dir.join("empty.txt"), None)
            .unwrap_err()
            .to_string()
            .contains("no questions"));
        std::fs::write(dir.join("bad.txt"), "Q: no answer\n").unwrap();
        assert!(import_file(&mut s, &dir.join("bad.txt"), None)
            .unwrap_err()
            .to_string()
            .contains("line 1"));
        std::fs::remove_dir_all(&dir).ok();
    }
}
