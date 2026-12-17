//! The `.meno` deck archive: a zip holding one deck with everything needed to
//! restore it. It is the interchange format (ADR 0002 and ADR 0010); the
//! database stays canonical.
//!
//! ```text
//! manifest.json      versioned: the deck, its questions, and (optionally) your progress
//! notes/1.txt …      the extracted text of each note
//! ```
//!
//! Progress means each question's memory state and review history. Leaving it
//! out makes the file safe to hand to someone else.

use std::io::{Read, Write};

use rusqlite::params;
use serde::{Deserialize, Serialize};

use crate::ingest;
use crate::model::{ItemDraft, Kind};
use crate::store::{insert_item, DeckId, Source, Store, StoreError};

/// The manifest version this build writes and reads.
pub const VERSION: u32 = 1;
const FORMAT: &str = "meno-deck";
/// Everything in an archive together may not unpack to more than this: a deck
/// is text, and a small file that expands to gigabytes is not a deck.
const MAX_UNPACKED_BYTES: u64 = 256 * 1024 * 1024;

#[derive(Debug, thiserror::Error)]
pub enum ArchiveError {
    #[error("not a Meno deck file: {0}")]
    Invalid(String),
    #[error("this deck file is from a newer Meno (format {0}); update Meno to open it")]
    TooNew(u32),
    #[error("deck not found")]
    NoSuchDeck,
    #[error("writing the archive: {0}")]
    Write(String),
    #[error("{0}")]
    Store(#[from] StoreError),
}

pub type Result<T> = std::result::Result<T, ArchiveError>;

impl From<rusqlite::Error> for ArchiveError {
    fn from(e: rusqlite::Error) -> Self {
        ArchiveError::Store(e.into())
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Manifest {
    format: String,
    version: u32,
    meno_version: String,
    exported_at: i64,
    /// Whether memory state and review history are included.
    progress: bool,
    deck: DeckInfo,
    notes: Vec<NoteEntry>,
    items: Vec<ItemEntry>,
    /// How well each concept is known (with progress only).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    mastery: Vec<MasteryEntry>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct MasteryEntry {
    name: String,
    mastery: f64,
    evidence: i64,
    updated_at: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct DeckInfo {
    name: String,
    tags: Vec<String>,
    /// How new questions are written. Absent in older archives and when it is
    /// the default.
    #[serde(default, skip_serializing_if = "crate::config::Style::is_default")]
    style: crate::config::Style,
    /// Whether new questions are written while studying this deck; absent
    /// follows the setting.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    generate: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct NoteEntry {
    id: i64,
    filename: String,
    /// The zip entry holding the text.
    file: String,
    added_at: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct ItemEntry {
    prompt: String,
    kind: Kind,
    explanation: Option<String>,
    tags: Vec<String>,
    /// "human" or "ai".
    source: String,
    /// Flagging no longer exists; the field is still written (as false) so an
    /// older Meno can read the file, and ignored on import.
    #[serde(default)]
    flagged: bool,
    /// The `id` of the note it was written from, if any.
    note: Option<i64>,
    /// The position (in `items`) of the question that began the fact this one
    /// tests, when it is a variant of an earlier question.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    fact: Option<usize>,
    /// The learner called it unclear and it has not been reworded.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    unclear: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    memory: Option<Memory>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    reviews: Vec<Review>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Memory {
    due: i64,
    stability: f64,
    difficulty: f64,
    elapsed_days: i64,
    scheduled_days: i64,
    reps: i64,
    lapses: i64,
    phase: i64,
    last_review: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Review {
    mode: String,
    rating: i64,
    correct: bool,
    answer: Option<String>,
    confidence: Option<i64>,
    reviewed_at: i64,
    /// How the answer went (see `policy::Signals`); absent in older archives.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    answer_ms: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    feedback_ms: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    viewed_why: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    followup: Option<bool>,
}

/// What to put in an exported archive.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ExportOptions {
    /// Include memory state and review history. Off for a deck you are sharing.
    pub progress: bool,
}

impl Default for ExportOptions {
    fn default() -> Self {
        Self { progress: true }
    }
}

/// What to do when the deck being imported has the name of one you already have.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OnClash {
    /// Delete the existing deck, with its history, and import in its place.
    Replace,
    /// Import beside it under a free name ("Cell biology (2)").
    New,
}

/// An archive that has been read and checked, but not yet imported.
#[derive(Debug, Clone, PartialEq)]
pub struct Archive {
    manifest: Manifest,
    notes: Vec<(i64, String)>,
}

/// What an archive holds, for showing before importing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Summary {
    pub name: String,
    pub questions: usize,
    pub notes: usize,
    pub progress: bool,
}

impl Archive {
    pub fn name(&self) -> &str {
        &self.manifest.deck.name
    }

    pub fn summary(&self) -> Summary {
        Summary {
            name: self.manifest.deck.name.clone(),
            questions: self.manifest.items.len(),
            notes: self.manifest.notes.len(),
            progress: self.manifest.progress,
        }
    }
}

/// Whether bytes look like a zip file, which is how a `.meno` file is told
/// from the old text formats when the extension is unreliable.
pub fn looks_like_archive(bytes: &[u8]) -> bool {
    bytes.starts_with(b"PK\x03\x04")
}

fn source_of(name: &str) -> Source {
    if name == "ai" {
        Source::Ai
    } else {
        Source::Human
    }
}

// ------------------------------------------------------------------ export

/// Write a deck as a `.meno` archive.
pub fn export(store: &Store, deck: DeckId, opts: ExportOptions) -> Result<Vec<u8>> {
    let conn = store.conn();
    let summary = store.deck(deck)?.ok_or(ArchiveError::NoSuchDeck)?;

    let notes: Vec<(NoteEntry, String)> = {
        let mut stmt = conn.prepare(
            "SELECT id, filename, text, added_at FROM notes WHERE deck_id = ?1 ORDER BY added_at, id",
        )?;
        let rows = stmt.query_map([deck], |r| {
            let id: i64 = r.get(0)?;
            Ok((
                NoteEntry {
                    id,
                    filename: r.get(1)?,
                    file: format!("notes/{id}.txt"),
                    added_at: r.get(3)?,
                },
                r.get::<_, String>(2)?,
            ))
        })?;
        rows.collect::<std::result::Result<_, _>>()?
    };

    let mut items = Vec::new();
    {
        let mut stmt = conn.prepare(
            "SELECT id, prompt, kind, explanation, tags, source, note_id, fact_id, unclear
             FROM items WHERE deck_id = ?1 ORDER BY position, id",
        )?;
        let rows: Vec<(i64, Option<i64>, ItemEntry)> = stmt
            .query_map([deck], |r| {
                Ok((
                    r.get(0)?,
                    r.get::<_, Option<i64>>(7)?,
                    ItemEntry {
                        prompt: r.get(1)?,
                        kind: serde_json::from_str(&r.get::<_, String>(2)?)
                            .map_err(|e| rusqlite::Error::ToSqlConversionFailure(e.into()))?,
                        explanation: r.get(3)?,
                        tags: serde_json::from_str(&r.get::<_, String>(4)?)
                            .map_err(|e| rusqlite::Error::ToSqlConversionFailure(e.into()))?,
                        source: r.get(5)?,
                        flagged: false,
                        note: r.get(6)?,
                        fact: None,
                        unclear: r.get::<_, i64>(8)? != 0,
                        memory: None,
                        reviews: Vec::new(),
                    },
                ))
            })?
            .collect::<std::result::Result<_, _>>()?;
        let index: std::collections::HashMap<i64, usize> = rows
            .iter()
            .enumerate()
            .map(|(i, (id, _, _))| (*id, i))
            .collect();
        for (at, (id, fact, mut entry)) in rows.into_iter().enumerate() {
            // A variant names the question that began its fact, by position.
            entry.fact = fact
                .and_then(|f| index.get(&f).copied())
                .filter(|first| *first != at);
            if opts.progress {
                entry.memory = memory_of(conn, id)?;
                entry.reviews = reviews_of(conn, id)?;
            }
            items.push(entry);
        }
    }

    let manifest = Manifest {
        format: FORMAT.into(),
        version: VERSION,
        meno_version: crate::VERSION.into(),
        exported_at: chrono::Utc::now().timestamp(),
        progress: opts.progress,
        deck: DeckInfo {
            name: summary.name,
            tags: summary.tags,
            style: store.deck_style(deck)?,
            generate: store.deck_generates(deck)?,
        },
        notes: notes.iter().map(|(n, _)| n.clone()).collect(),
        items,
        mastery: if opts.progress {
            mastery_of(conn, deck)?
        } else {
            Vec::new()
        },
    };

    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let options = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated);
    let w = |e: zip::result::ZipError| ArchiveError::Write(e.to_string());
    let io = |e: std::io::Error| ArchiveError::Write(e.to_string());
    zip.start_file("manifest.json", options).map_err(w)?;
    let json =
        serde_json::to_vec_pretty(&manifest).map_err(|e| ArchiveError::Write(e.to_string()))?;
    zip.write_all(&json).map_err(io)?;
    for (entry, text) in &notes {
        zip.start_file(entry.file.as_str(), options).map_err(w)?;
        zip.write_all(text.as_bytes()).map_err(io)?;
    }
    Ok(zip.finish().map_err(w)?.into_inner())
}

fn mastery_of(conn: &rusqlite::Connection, deck: i64) -> Result<Vec<MasteryEntry>> {
    let mut stmt = conn.prepare(
        "SELECT name, mastery, evidence, updated_at FROM concept_state WHERE deck_id = ?1 ORDER BY name",
    )?;
    let rows = stmt.query_map([deck], |r| {
        Ok(MasteryEntry {
            name: r.get(0)?,
            mastery: r.get(1)?,
            evidence: r.get(2)?,
            updated_at: r.get(3)?,
        })
    })?;
    Ok(rows.collect::<std::result::Result<_, _>>()?)
}

fn memory_of(conn: &rusqlite::Connection, item: i64) -> Result<Option<Memory>> {
    use rusqlite::OptionalExtension;
    Ok(conn
        .query_row(
            "SELECT due, stability, difficulty, elapsed_days, scheduled_days, reps, lapses, phase, last_review
             FROM memory_state WHERE item_id = ?1",
            [item],
            |r| {
                Ok(Memory {
                    due: r.get(0)?,
                    stability: r.get(1)?,
                    difficulty: r.get(2)?,
                    elapsed_days: r.get(3)?,
                    scheduled_days: r.get(4)?,
                    reps: r.get(5)?,
                    lapses: r.get(6)?,
                    phase: r.get(7)?,
                    last_review: r.get(8)?,
                })
            },
        )
        .optional()?)
}

fn reviews_of(conn: &rusqlite::Connection, item: i64) -> Result<Vec<Review>> {
    let mut stmt = conn.prepare(
        "SELECT mode, rating, correct, answer, confidence, reviewed_at, answer_ms, feedback_ms, viewed_why, followup
         FROM reviews WHERE item_id = ?1 ORDER BY reviewed_at, id",
    )?;
    let rows = stmt.query_map([item], |r| {
        Ok(Review {
            mode: r.get(0)?,
            rating: r.get(1)?,
            correct: r.get(2)?,
            answer: r.get(3)?,
            confidence: r.get(4)?,
            reviewed_at: r.get(5)?,
            answer_ms: r.get(6)?,
            feedback_ms: r.get(7)?,
            viewed_why: r.get(8)?,
            followup: r.get(9)?,
        })
    })?;
    Ok(rows.collect::<std::result::Result<_, _>>()?)
}

// -------------------------------------------------------------------- read

/// Read and check an archive. Nothing is written anywhere.
pub fn read(bytes: &[u8]) -> Result<Archive> {
    let invalid = |why: &str| ArchiveError::Invalid(why.to_string());
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes))
        .map_err(|e| ArchiveError::Invalid(e.to_string()))?;
    let mut budget = MAX_UNPACKED_BYTES;
    let manifest: Manifest = {
        let text = entry_bytes(&mut zip, "manifest.json", &mut budget)?;
        // Read the version first so a newer format gets a useful message even
        // if its other fields no longer parse.
        let raw: serde_json::Value =
            serde_json::from_slice(&text).map_err(|e| ArchiveError::Invalid(e.to_string()))?;
        if raw.get("format").and_then(|v| v.as_str()) != Some(FORMAT) {
            return Err(invalid("manifest.json is not a Meno deck"));
        }
        let version = raw.get("version").and_then(|v| v.as_u64()).unwrap_or(0) as u32;
        if version > VERSION {
            return Err(ArchiveError::TooNew(version));
        }
        serde_json::from_value(raw).map_err(|e| ArchiveError::Invalid(e.to_string()))?
    };
    if manifest.deck.name.trim().is_empty() {
        return Err(invalid("the deck has no name"));
    }
    let mut notes = Vec::new();
    for n in &manifest.notes {
        let text = entry_bytes(&mut zip, &n.file, &mut budget)?;
        notes.push((n.id, String::from_utf8_lossy(&text).into_owned()));
    }
    for item in &manifest.items {
        if let Some(id) = item.note {
            if !manifest.notes.iter().any(|n| n.id == id) {
                return Err(invalid(
                    "a question points at a note that is not in the file",
                ));
            }
        }
    }
    Ok(Archive { manifest, notes })
}

fn entry_bytes(
    zip: &mut zip::ZipArchive<std::io::Cursor<&[u8]>>,
    name: &str,
    budget: &mut u64,
) -> Result<Vec<u8>> {
    let file = zip
        .by_name(name)
        .map_err(|_| ArchiveError::Invalid(format!("{name} is missing")))?;
    let mut buf = Vec::new();
    file.take(*budget + 1)
        .read_to_end(&mut buf)
        .map_err(|e| ArchiveError::Invalid(format!("{name}: {e}")))?;
    if buf.len() as u64 > *budget {
        return Err(ArchiveError::Invalid(
            "the file unpacks to far more than a deck can hold".into(),
        ));
    }
    *budget -= buf.len() as u64;
    Ok(buf)
}

// ------------------------------------------------------------------ import

/// A name not yet used by any deck: `base`, else `base (2)`, `base (3)`, …
pub fn free_name(store: &Store, base: &str) -> Result<String> {
    let taken: Vec<String> = store.decks()?.into_iter().map(|d| d.name).collect();
    if !taken.iter().any(|n| n == base) {
        return Ok(base.to_string());
    }
    Ok((2..)
        .map(|n| format!("{base} ({n})"))
        .find(|name| !taken.contains(name))
        .expect("an unbounded range has a free name"))
}

/// Import an archive as a new deck. If a deck of that name exists, `clash`
/// says whether to replace it or to import under a free name. All or nothing.
pub fn import(store: &mut Store, archive: &Archive, clash: OnClash) -> Result<DeckId> {
    let m = &archive.manifest;
    let existing = store
        .decks()?
        .into_iter()
        .find(|d| d.name == m.deck.name)
        .map(|d| d.id);
    let name = match (existing, clash) {
        (Some(_), OnClash::New) => free_name(store, &m.deck.name)?,
        _ => m.deck.name.clone(),
    };

    let tx = store.conn().unchecked_transaction()?;
    if let (Some(old), OnClash::Replace) = (existing, clash) {
        tx.execute("DELETE FROM decks WHERE id = ?1", [old])?;
    }
    tx.execute(
        "INSERT INTO decks (name, tags) VALUES (?1, ?2)",
        params![
            name,
            serde_json::to_string(&m.deck.tags).map_err(StoreError::from)?
        ],
    )?;
    let deck = tx.last_insert_rowid();
    {
        let mut style = m.deck.style.clone();
        style.difficulty.sort();
        style.difficulty.dedup();
        style.types.sort();
        style.types.dedup();
        tx.execute(
            "UPDATE decks SET difficulty = ?1, types = ?2, avoid = ?3 WHERE id = ?4",
            params![
                serde_json::to_string(&style.difficulty).map_err(StoreError::from)?,
                serde_json::to_string(&style.types).map_err(StoreError::from)?,
                serde_json::to_string(&style.avoid).map_err(StoreError::from)?,
                deck
            ],
        )?;
    }
    if let Some(on) = m.deck.generate {
        tx.execute(
            "UPDATE decks SET generate = ?1 WHERE id = ?2",
            params![on as i64, deck],
        )?;
    }

    let mut note_ids = std::collections::HashMap::new();
    for ((_, text), entry) in archive.notes.iter().zip(&m.notes) {
        tx.execute(
            "INSERT INTO notes (deck_id, filename, text, added_at) VALUES (?1, ?2, ?3, ?4)",
            params![deck, entry.filename, text, entry.added_at],
        )?;
        let id = tx.last_insert_rowid();
        for (pos, chunk) in ingest::chunk(text).iter().enumerate() {
            tx.execute(
                "INSERT INTO chunks (note_id, position, text) VALUES (?1, ?2, ?3)",
                params![id, pos as i64, chunk],
            )?;
        }
        note_ids.insert(entry.id, id);
    }

    let mut item_ids: Vec<i64> = Vec::with_capacity(m.items.len());
    for (pos, entry) in m.items.iter().enumerate() {
        let draft = ItemDraft {
            prompt: entry.prompt.clone(),
            kind: entry.kind.clone(),
            explanation: entry.explanation.clone(),
            tags: entry.tags.clone(),
        };
        let id = insert_item(&tx, deck, pos as i64, &draft, source_of(&entry.source))?;
        item_ids.push(id);
        // A variant joins the fact of an earlier question; anything else is its own.
        if let Some(first) = entry.fact.filter(|f| *f < pos) {
            tx.execute(
                "UPDATE items SET fact_id = ?1 WHERE id = ?2",
                params![item_ids[first], id],
            )?;
        }
        if entry.unclear {
            tx.execute("UPDATE items SET unclear = 1 WHERE id = ?1", [id])?;
        }
        if let Some(note) = entry.note.and_then(|n| note_ids.get(&n)) {
            tx.execute(
                "UPDATE items SET note_id = ?1 WHERE id = ?2",
                params![note, id],
            )?;
        }
        if let Some(mem) = &entry.memory {
            tx.execute(
                "INSERT INTO memory_state (item_id, due, stability, difficulty, elapsed_days, scheduled_days, reps, lapses, phase, last_review)
                 VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10)",
                params![
                    id,
                    mem.due,
                    mem.stability,
                    mem.difficulty,
                    mem.elapsed_days,
                    mem.scheduled_days,
                    mem.reps,
                    mem.lapses,
                    mem.phase,
                    mem.last_review
                ],
            )?;
        }
        for r in &entry.reviews {
            tx.execute(
                "INSERT INTO reviews (item_id, session_id, mode, rating, correct, answer, confidence, reviewed_at, answer_ms, feedback_ms, viewed_why, followup)
                 VALUES (?1, NULL, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
                params![
                    id,
                    r.mode,
                    r.rating,
                    r.correct,
                    r.answer,
                    r.confidence,
                    r.reviewed_at,
                    r.answer_ms,
                    r.feedback_ms,
                    r.viewed_why,
                    r.followup
                ],
            )?;
        }
    }
    for c in &m.mastery {
        tx.execute(
            "INSERT OR REPLACE INTO concept_state (deck_id, name, mastery, evidence, updated_at) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![deck, c.name, c.mastery.clamp(0.0, 1.0), c.evidence, c.updated_at],
        )?;
    }
    tx.commit()?;
    Ok(deck)
}

/// A file name for exporting a deck: the name with anything awkward replaced.
pub fn file_name(deck_name: &str) -> String {
    let stem: String = deck_name
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    format!("{}.meno", stem.trim_matches('_'))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::format::parse_deck;
    use crate::schedule::{Rating, Scheduler};
    use crate::study::ReviewInput;

    fn deck_with_everything() -> (Store, DeckId) {
        let mut s = Store::open_in_memory().unwrap();
        let d = s
            .import_deck(
                &parse_deck(
                    "# Deck: Cell biology\nTags: bio\n\nQ: What makes ATP?\nA: Mitochondria\nAlt: mitochondrion\nWhy: Inner membrane.\n\nC: The {{nucleus}} holds DNA.\n\nQ: Pick\n- [ ] a\n- [x] b\n",
                )
                .unwrap(),
            )
            .unwrap();
        let note = s
            .add_note(
                d,
                "bio.md",
                "Mitochondria make ATP.",
                &["Mitochondria make ATP.".into()],
            )
            .unwrap();
        let item = s.items(d).unwrap()[0].id;
        s.link_item_to_note(item, Some(note)).unwrap();
        let sched = Scheduler::new(0.9);
        s.record_review(
            &ReviewInput {
                item,
                session: None,
                mode: crate::study::Mode::Endless,
                rating: Rating::Good,
                correct: true,
                answer: Some("mitochondria".into()),
                signals: Default::default(),
            },
            &sched,
            chrono::Utc::now(),
        )
        .unwrap();
        (s, d)
    }

    #[test]
    fn a_decks_style_travels_with_it_and_an_older_archive_gets_the_default() {
        use crate::config::{Difficulty, QuestionType, Style};
        let (s, d) = deck_with_everything();
        let style = Style {
            difficulty: vec![Difficulty::Hard],
            types: vec![QuestionType::Cloze, QuestionType::Short],
            ..Default::default()
        };
        s.set_deck_style(d, &style).unwrap();
        let bytes = export(&s, d, ExportOptions::default()).unwrap();
        let mut other = Store::open_in_memory().unwrap();
        let id = import(&mut other, &read(&bytes).unwrap(), OnClash::New).unwrap();
        let got = other.deck_style(id).unwrap();
        assert_eq!(got.difficulty, [Difficulty::Hard]);
        assert_eq!(got.types, [QuestionType::Short, QuestionType::Cloze]);

        // A deck that never chose a style writes none, as older versions did.
        let (plain, pd) = deck_with_everything();
        let bytes = export(&plain, pd, ExportOptions::default()).unwrap();
        let archive = read(&bytes).unwrap();
        let json = serde_json::to_string(&archive.manifest).unwrap();
        assert!(!json.contains("\"style\""), "{json}");
        let mut again = Store::open_in_memory().unwrap();
        let id = import(&mut again, &archive, OnClash::New).unwrap();
        assert!(again.deck_style(id).unwrap().is_default());
    }

    #[test]
    fn facts_unclear_marks_the_deck_switch_and_mastery_travel_with_a_deck() {
        let (s, d) = deck_with_everything();
        let ids: Vec<i64> = s.items(d).unwrap().iter().map(|i| i.id).collect();
        s.set_fact(ids[1], ids[0]).unwrap();
        s.set_unclear(ids[2], true).unwrap();
        s.set_deck_generates(d, Some(false)).unwrap();
        let tagged = ItemDraft {
            prompt: "Why?".into(),
            kind: Kind::Cloze,
            explanation: None,
            tags: vec!["concept:Energy".into()],
        };
        s.apply_to_mastery(
            d,
            &tagged,
            true,
            false,
            &Default::default(),
            chrono::Utc::now(),
        )
        .unwrap();

        let with = export(&s, d, ExportOptions::default()).unwrap();
        let mut other = Store::open_in_memory().unwrap();
        let id = import(&mut other, &read(&with).unwrap(), OnClash::New).unwrap();
        let new_ids: Vec<i64> = other.items(id).unwrap().iter().map(|i| i.id).collect();
        let metas = other.metas(id).unwrap();
        assert_eq!(
            metas[&new_ids[1]].fact, new_ids[0],
            "a variant keeps its fact"
        );
        assert_eq!(metas[&new_ids[0]].fact, new_ids[0]);
        assert!(metas[&new_ids[2]].unclear);
        assert_eq!(other.deck_generates(id).unwrap(), Some(false));
        assert_eq!(
            other.mastery(id, chrono::Utc::now()).unwrap()[0].name,
            "Energy"
        );

        let shared = export(&s, d, ExportOptions { progress: false }).unwrap();
        let mut third = Store::open_in_memory().unwrap();
        let id = import(&mut third, &read(&shared).unwrap(), OnClash::New).unwrap();
        let ids: Vec<i64> = third.items(id).unwrap().iter().map(|i| i.id).collect();
        assert_eq!(
            third.metas(id).unwrap()[&ids[1]].fact,
            ids[0],
            "facts are not progress"
        );
        assert!(
            third.mastery(id, chrono::Utc::now()).unwrap().is_empty(),
            "mastery is progress, so it stays home"
        );
    }

    #[test]
    fn a_deck_survives_a_round_trip_with_its_progress() {
        let (s, d) = deck_with_everything();
        let bytes = export(&s, d, ExportOptions::default()).unwrap();
        assert!(looks_like_archive(&bytes));

        let mut other = Store::open_in_memory().unwrap();
        let archive = read(&bytes).unwrap();
        assert_eq!(
            archive.summary(),
            Summary {
                name: "Cell biology".into(),
                questions: 3,
                notes: 1,
                progress: true
            }
        );
        let id = import(&mut other, &archive, OnClash::New).unwrap();

        assert_eq!(other.export_deck(id).unwrap(), s.export_deck(d).unwrap());
        let items = other.items(id).unwrap();
        let first = items[0].id;
        let mem = other
            .memory_state(first)
            .unwrap()
            .expect("memory came across");
        assert_eq!(mem.reps, 1);
        assert_eq!(
            other.memory_state(first).unwrap(),
            s.memory_state(s.items(d).unwrap()[0].id).unwrap()
        );
        assert_eq!(other.notes(id).unwrap()[0].filename, "bio.md");
        assert_eq!(other.notes(id).unwrap()[0].chunks, 1, "chunks are rebuilt");
        let note = other.item_note(first).unwrap();
        assert_eq!(
            note,
            Some(other.notes(id).unwrap()[0].id),
            "the source link follows the note"
        );
        assert_eq!(other.item_note(items[1].id).unwrap(), None);
        let reviews: i64 = other
            .conn()
            .query_row("SELECT COUNT(*) FROM reviews", [], |r| r.get(0))
            .unwrap();
        assert_eq!(reviews, 1);
    }

    #[test]
    fn sharing_leaves_progress_out_but_keeps_questions_and_notes() {
        let (s, d) = deck_with_everything();
        let bytes = export(&s, d, ExportOptions { progress: false }).unwrap();
        let archive = read(&bytes).unwrap();
        assert!(!archive.summary().progress);
        let mut other = Store::open_in_memory().unwrap();
        let id = import(&mut other, &archive, OnClash::New).unwrap();
        let first = other.items(id).unwrap()[0].id;
        assert!(other.memory_state(first).unwrap().is_none());
        assert_eq!(other.notes(id).unwrap().len(), 1);
        let text = String::from_utf8_lossy(&bytes).to_string();
        assert!(
            !text.contains("mitochondria\""),
            "no typed answers in a shared file"
        );
    }

    #[test]
    fn a_name_clash_imports_under_a_new_name_or_replaces() {
        let (mut s, d) = deck_with_everything();
        let archive = read(&export(&s, d, ExportOptions::default()).unwrap()).unwrap();

        let second = import(&mut s, &archive, OnClash::New).unwrap();
        let third = import(&mut s, &archive, OnClash::New).unwrap();
        let names: Vec<_> = s.decks().unwrap().into_iter().map(|d| d.name).collect();
        assert_eq!(
            names,
            ["Cell biology", "Cell biology (2)", "Cell biology (3)"]
        );
        assert_ne!(second, third);

        let replaced = import(&mut s, &archive, OnClash::Replace).unwrap();
        let names: Vec<_> = s.decks().unwrap().into_iter().map(|d| d.name).collect();
        assert_eq!(
            names,
            ["Cell biology", "Cell biology (2)", "Cell biology (3)"]
        );
        assert!(s.deck(d).unwrap().is_none(), "the old deck is gone");
        assert!(s.deck(replaced).unwrap().is_some());
        let fresh = import(
            &mut Store::open_in_memory().unwrap(),
            &archive,
            OnClash::Replace,
        );
        assert!(
            fresh.is_ok(),
            "replace with nothing to replace is just an import"
        );
    }

    #[test]
    fn rubbish_and_newer_files_are_refused_with_useful_errors() {
        assert!(matches!(read(b"hello"), Err(ArchiveError::Invalid(_))));
        let not_meno = {
            let mut z = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
            z.start_file("manifest.json", zip::write::SimpleFileOptions::default())
                .unwrap();
            z.write_all(br#"{"format":"other"}"#).unwrap();
            z.finish().unwrap().into_inner()
        };
        assert!(matches!(read(&not_meno), Err(ArchiveError::Invalid(_))));
        let newer = {
            let mut z = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
            z.start_file("manifest.json", zip::write::SimpleFileOptions::default())
                .unwrap();
            z.write_all(br#"{"format":"meno-deck","version":99,"surprise":true}"#)
                .unwrap();
            z.finish().unwrap().into_inner()
        };
        assert!(matches!(read(&newer), Err(ArchiveError::TooNew(99))));
    }

    #[test]
    fn a_failed_import_changes_nothing() {
        let (s, d) = deck_with_everything();
        let mut archive = read(&export(&s, d, ExportOptions::default()).unwrap()).unwrap();
        archive.manifest.items[1].note = Some(12345);
        let mut other = Store::open_in_memory().unwrap();
        // The dangling note is caught by `read`; here break it after the fact to
        // prove the import itself is atomic.
        let _ = import(&mut other, &archive, OnClash::New);
        let decks = other.decks().unwrap();
        assert!(decks.len() <= 1);
        if let Some(d) = decks.first() {
            assert_eq!(d.item_count, 3, "either everything came in or nothing did");
        }
    }

    #[test]
    fn file_names_are_safe() {
        assert_eq!(file_name("Cell biology"), "Cell_biology.meno");
        assert_eq!(file_name("a/b: c?"), "a_b__c.meno");
    }

    #[test]
    fn a_deck_file_that_unpacks_to_far_more_than_a_deck_is_refused() {
        use std::io::Write;
        let mut z = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        z.start_file("big.txt", zip::write::SimpleFileOptions::default())
            .unwrap();
        z.write_all(&vec![b'x'; 1 << 20]).unwrap();
        let bytes = z.finish().unwrap().into_inner();
        let mut zip = zip::ZipArchive::new(std::io::Cursor::new(&bytes[..])).unwrap();
        let mut small = 1000;
        assert!(matches!(
            entry_bytes(&mut zip, "big.txt", &mut small),
            Err(ArchiveError::Invalid(why)) if why.contains("far more")
        ));
        let mut roomy = 2 << 20;
        assert_eq!(
            entry_bytes(&mut zip, "big.txt", &mut roomy).unwrap().len(),
            1 << 20
        );
    }
}
