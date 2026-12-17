//! Reading deck files of every kind, and importing them.
//!
//! A `.meno` archive is the interchange format. The older text format
//! (`# Deck:` / `Q:` / `A:`) and CSV/TSV are still read, so existing files and
//! `examples/` keep working, but nothing writes them any more except the
//! one-way Anki export.

use crate::archive::{self, Archive, ArchiveError, OnClash};
use crate::format::{import_csv, parse_deck};
use crate::model::DeckDraft;
use crate::store::{DeckId, Store, StoreError};

#[derive(Debug, thiserror::Error)]
pub enum DeckFileError {
    #[error("{0}")]
    Archive(#[from] ArchiveError),
    #[error("{0}")]
    Format(String),
    #[error("{0}")]
    Store(#[from] StoreError),
    #[error("{0} contains no questions")]
    Empty(String),
}

/// A deck file that has been read and checked but not imported.
#[derive(Debug)]
#[allow(clippy::large_enum_variant)] // one value at a time, made when a file is opened
pub enum Incoming {
    Archive(Archive),
    Text(DeckDraft),
}

/// What an incoming deck holds, for showing before it is imported.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Summary {
    pub name: String,
    pub questions: usize,
    pub notes: usize,
    /// Whether it carries review history and memory state.
    pub progress: bool,
}

/// Read a deck file. `filename` decides the format (`.meno`, `.csv`, `.tsv`,
/// otherwise the text format), except that a zip is always an archive.
/// `name` overrides the deck's name, for text files.
pub fn read(filename: &str, bytes: &[u8], name: Option<&str>) -> Result<Incoming, DeckFileError> {
    let path = std::path::Path::new(filename);
    let ext = path
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    if ext == "meno" || archive::looks_like_archive(bytes) {
        return Ok(Incoming::Archive(archive::read(bytes)?));
    }
    let text = std::str::from_utf8(bytes)
        .map_err(|_| DeckFileError::Format(format!("{filename} is not a text file")))?;
    let stem = path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "Imported".into());
    let mut deck = match ext.as_str() {
        "csv" => import_csv(text, &stem, b','),
        "tsv" => import_csv(text, &stem, b'\t'),
        _ => parse_deck(text),
    }
    .map_err(|e| DeckFileError::Format(e.to_string()))?;
    if let Some(n) = name.map(str::trim).filter(|n| !n.is_empty()) {
        deck.name = n.to_string();
    }
    if deck.name.trim().is_empty() {
        deck.name = stem;
    }
    if deck.items.is_empty() {
        return Err(DeckFileError::Empty(filename.to_string()));
    }
    Ok(Incoming::Text(deck))
}

impl Incoming {
    pub fn name(&self) -> &str {
        match self {
            Incoming::Archive(a) => a.name(),
            Incoming::Text(d) => &d.name,
        }
    }

    pub fn summary(&self) -> Summary {
        match self {
            Incoming::Archive(a) => {
                let s = a.summary();
                Summary {
                    name: s.name,
                    questions: s.questions,
                    notes: s.notes,
                    progress: s.progress,
                }
            }
            Incoming::Text(d) => Summary {
                name: d.name.clone(),
                questions: d.items.len(),
                notes: 0,
                progress: false,
            },
        }
    }

    /// Whether a deck of this name already exists.
    pub fn clashes(&self, store: &Store) -> Result<bool, StoreError> {
        Ok(store.decks()?.iter().any(|d| d.name == self.name()))
    }

    /// Import as a new deck. On a name clash, `clash` says what to do.
    pub fn import(&self, store: &mut Store, clash: OnClash) -> Result<DeckId, DeckFileError> {
        match self {
            Incoming::Archive(a) => Ok(archive::import(store, a, clash)?),
            Incoming::Text(d) => {
                let mut deck = d.clone();
                if let Some(old) = store.decks()?.into_iter().find(|x| x.name == deck.name) {
                    match clash {
                        OnClash::Replace => store.delete_deck(old.id)?,
                        OnClash::New => deck.name = archive::free_name(store, &deck.name)?,
                    }
                }
                Ok(store.import_deck(&deck)?)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::archive::ExportOptions;

    const TEXT: &str = "# Deck: Bio\n\nQ: a?\nA: b\n";

    #[test]
    fn text_csv_and_archives_are_told_apart() {
        let t = read("bio.txt", TEXT.as_bytes(), None).unwrap();
        assert_eq!(t.summary().questions, 1);
        let c = read("geo.csv", b"question,answer\nCapital?,Paris\n", None).unwrap();
        assert_eq!(c.name(), "geo");

        let mut s = Store::open_in_memory().unwrap();
        let id = t.import(&mut s, OnClash::New).unwrap();
        let bytes = archive::export(&s, id, ExportOptions::default()).unwrap();
        for name in ["bio.meno", "renamed.bin"] {
            let a = read(name, &bytes, None).unwrap();
            assert!(matches!(a, Incoming::Archive(_)), "{name}");
            assert_eq!(a.name(), "Bio");
        }
    }

    #[test]
    fn the_name_override_applies_to_text_and_empty_files_are_refused() {
        assert_eq!(
            read("x.txt", TEXT.as_bytes(), Some(" Other "))
                .unwrap()
                .name(),
            "Other"
        );
        assert!(matches!(
            read("x.txt", b"# Deck: E\n", None),
            Err(DeckFileError::Empty(_))
        ));
        assert!(matches!(
            read("x.txt", b"Q: no answer\n", None),
            Err(DeckFileError::Format(m)) if m.contains("line 1")
        ));
        assert!(read("x.txt", &[0xff, 0xfe, 0x00], None).is_err());
    }

    #[test]
    fn a_text_deck_clash_replaces_or_renames() {
        let mut s = Store::open_in_memory().unwrap();
        let t = read("bio.txt", TEXT.as_bytes(), None).unwrap();
        let first = t.import(&mut s, OnClash::New).unwrap();
        assert!(t.clashes(&s).unwrap());
        let second = t.import(&mut s, OnClash::New).unwrap();
        let names: Vec<_> = s.decks().unwrap().into_iter().map(|d| d.name).collect();
        assert_eq!(names, ["Bio", "Bio (2)"]);
        t.import(&mut s, OnClash::Replace).unwrap();
        assert!(s.deck(first).unwrap().is_none());
        assert!(s.deck(second).unwrap().is_some());
        assert_eq!(s.decks().unwrap().len(), 2);
    }
}
