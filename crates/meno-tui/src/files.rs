//! Deck files on disk: reading them for import, and writing exports.

use std::path::Path;

use anyhow::{anyhow, Context, Result};
use meno_core::archive::{self, ExportOptions};
use meno_core::deckfile::{self, Incoming};
use meno_core::store::{DeckId, Store};

/// Read a deck file of any kind (`.meno`, the text format, `.csv`, `.tsv`).
/// `name` overrides the deck's name for text files.
pub fn read_incoming(path: &Path, name: Option<&str>) -> Result<Incoming> {
    let bytes = std::fs::read(path).with_context(|| format!("reading {}", path.display()))?;
    let filename = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    Ok(deckfile::read(&filename, &bytes, name)?)
}

/// What importing this file would produce, without touching the database.
/// Returns the deck name and the number of questions, or why it cannot be read.
pub fn preview_file(path: &Path) -> Result<(String, usize), String> {
    read_incoming(path, None)
        .map(|i| {
            let s = i.summary();
            (s.name, s.questions)
        })
        .map_err(|e| format!("{e:#}"))
}

/// Export a deck as a `.meno` archive. `progress` leaves your review history
/// in (a backup) or out (sharing).
pub fn export_archive_file(
    store: &Store,
    deck: DeckId,
    path: &Path,
    progress: bool,
) -> Result<usize> {
    let bytes = archive::export(store, deck, ExportOptions { progress })?;
    std::fs::write(path, bytes).with_context(|| format!("writing {}", path.display()))?;
    Ok(store.deck(deck)?.map_or(0, |d| d.item_count))
}

/// Expand a leading `~/` (or `~\\`, on Windows) to the home directory.
pub fn expand(path: &str) -> std::path::PathBuf {
    match path.strip_prefix("~/").or_else(|| path.strip_prefix("~\\")) {
        Some(rest) => meno_core::config::home_dir()
            .map(|h| h.join(rest))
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

#[cfg(test)]
mod tests {
    use super::*;
    use meno_core::archive::OnClash;

    #[test]
    fn a_leading_tilde_means_the_home_folder_and_nothing_else_changes() {
        let home = meno_core::config::home_dir().expect("a home folder");
        assert_eq!(expand("~/notes/a.md"), home.join("notes/a.md"));
        assert_eq!(
            expand("~\\notes\\a.md"),
            home.join("notes\\a.md"),
            "the Windows spelling too"
        );
        assert_eq!(expand("/tmp/x"), std::path::PathBuf::from("/tmp/x"));
        assert_eq!(
            expand("a~/b"),
            std::path::PathBuf::from("a~/b"),
            "only a leading one"
        );
        assert_eq!(expand("~user/x"), std::path::PathBuf::from("~user/x"));
    }

    fn tmp(name: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("meno-files-{}-{}", std::process::id(), name));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn reads_every_kind_and_exports_an_archive_that_reads_back() {
        let dir = tmp("a");
        let mut s = Store::open_in_memory().unwrap();
        std::fs::write(
            dir.join("geo.csv"),
            "question,answer\nCapital of France?,Paris\n",
        )
        .unwrap();
        std::fs::write(dir.join("bio.txt"), "# Deck: Bio\n\nQ: x?\nA: y\n").unwrap();
        let geo = read_incoming(&dir.join("geo.csv"), None).unwrap();
        assert_eq!(geo.name(), "geo");
        let bio = read_incoming(&dir.join("bio.txt"), Some("Biology")).unwrap();
        let id = bio.import(&mut s, OnClash::New).unwrap();
        assert_eq!(
            export_archive_file(&s, id, &dir.join("out.meno"), true).unwrap(),
            1
        );
        let back = read_incoming(&dir.join("out.meno"), None).unwrap();
        assert_eq!(back.name(), "Biology");
        assert!(back.summary().progress);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn errors_are_descriptive() {
        let dir = tmp("b");
        assert!(read_incoming(&dir.join("missing.txt"), None)
            .unwrap_err()
            .to_string()
            .contains("reading"));
        std::fs::write(dir.join("empty.txt"), "# Deck: E\n").unwrap();
        assert!(read_incoming(&dir.join("empty.txt"), None)
            .unwrap_err()
            .to_string()
            .contains("no questions"));
        std::fs::write(dir.join("bad.txt"), "Q: no answer\n").unwrap();
        assert!(read_incoming(&dir.join("bad.txt"), None)
            .unwrap_err()
            .to_string()
            .contains("line 1"));
        std::fs::remove_dir_all(&dir).ok();
    }
}
