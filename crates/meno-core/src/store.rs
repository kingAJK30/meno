//! SQLite persistence. The database is canonical (see ADR 0002).

use std::path::Path;

use rusqlite::{params, Connection, OptionalExtension};

use crate::model::{DeckDraft, ItemDraft};

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("database: {0}")]
    Db(#[from] rusqlite::Error),
    #[error("corrupt item data: {0}")]
    Data(#[from] serde_json::Error),
    #[error("a deck named {0:?} already exists")]
    DuplicateDeck(String),
    #[error("database is from a newer meno (schema {0})")]
    TooNew(i64),
    /// SQLite's own check found the file damaged.
    #[error("database is damaged: {0}")]
    Corrupt(String),
}

pub type Result<T> = std::result::Result<T, StoreError>;

/// How old the backup copy may get before a new one is taken.
const BACKUP_EVERY: std::time::Duration = std::time::Duration::from_secs(24 * 60 * 60);

/// Where the backup copy of the library at `path` is kept: the same name with
/// `.bak` added (`meno.db.bak`).
pub fn backup_path(path: &Path) -> std::path::PathBuf {
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(".bak");
    path.with_file_name(name)
}

pub type DeckId = i64;
pub type ItemId = i64;

/// Where an item came from. Recorded for provenance; not shown or filtered on yet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    Human,
    Ai,
}

/// A stored item.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    pub id: ItemId,
    pub deck_id: DeckId,
    pub draft: ItemDraft,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeckSummary {
    pub id: DeckId,
    pub name: String,
    pub tags: Vec<String>,
    pub item_count: usize,
}

const MIGRATIONS: &[&str] = &[
    "CREATE TABLE decks (
        id INTEGER PRIMARY KEY,
        name TEXT NOT NULL UNIQUE,
        tags TEXT NOT NULL DEFAULT '[]',
        created_at INTEGER NOT NULL DEFAULT (strftime('%s','now'))
    );
    CREATE TABLE items (
        id INTEGER PRIMARY KEY,
        deck_id INTEGER NOT NULL REFERENCES decks(id) ON DELETE CASCADE,
        position INTEGER NOT NULL,
        prompt TEXT NOT NULL,
        kind TEXT NOT NULL,
        explanation TEXT,
        tags TEXT NOT NULL DEFAULT '[]',
        source TEXT NOT NULL DEFAULT 'human',
        flagged INTEGER NOT NULL DEFAULT 0,
        created_at INTEGER NOT NULL DEFAULT (strftime('%s','now'))
    );
    CREATE INDEX items_deck ON items(deck_id, position);",
    "CREATE TABLE memory_state (
        item_id INTEGER PRIMARY KEY REFERENCES items(id) ON DELETE CASCADE,
        due INTEGER NOT NULL,
        stability REAL NOT NULL,
        difficulty REAL NOT NULL,
        elapsed_days INTEGER NOT NULL,
        scheduled_days INTEGER NOT NULL,
        reps INTEGER NOT NULL,
        lapses INTEGER NOT NULL,
        phase INTEGER NOT NULL,
        last_review INTEGER NOT NULL
    );
    CREATE INDEX memory_due ON memory_state(due);
    CREATE TABLE sessions (
        id INTEGER PRIMARY KEY,
        mode TEXT NOT NULL,
        deck_ids TEXT NOT NULL,
        started_at INTEGER NOT NULL,
        finished_at INTEGER
    );
    CREATE TABLE reviews (
        id INTEGER PRIMARY KEY,
        item_id INTEGER NOT NULL REFERENCES items(id) ON DELETE CASCADE,
        session_id INTEGER REFERENCES sessions(id) ON DELETE SET NULL,
        mode TEXT NOT NULL,
        rating INTEGER NOT NULL,
        correct INTEGER NOT NULL,
        answer TEXT,
        confidence INTEGER,
        reviewed_at INTEGER NOT NULL
    );
    CREATE INDEX reviews_item ON reviews(item_id);
    CREATE INDEX reviews_session ON reviews(session_id);",
    "CREATE TABLE notes (
        id INTEGER PRIMARY KEY,
        deck_id INTEGER NOT NULL REFERENCES decks(id) ON DELETE CASCADE,
        filename TEXT NOT NULL,
        text TEXT NOT NULL,
        added_at INTEGER NOT NULL DEFAULT (strftime('%s','now'))
    );
    CREATE INDEX notes_deck ON notes(deck_id);
    CREATE TABLE chunks (
        id INTEGER PRIMARY KEY,
        note_id INTEGER NOT NULL REFERENCES notes(id) ON DELETE CASCADE,
        position INTEGER NOT NULL,
        text TEXT NOT NULL,
        used INTEGER NOT NULL DEFAULT 0
    );
    CREATE INDEX chunks_note ON chunks(note_id);
    ALTER TABLE items ADD COLUMN note_id INTEGER REFERENCES notes(id) ON DELETE SET NULL;",
    // How new questions are written, per deck: JSON lists, empty meaning "any".
    "ALTER TABLE decks ADD COLUMN difficulty TEXT NOT NULL DEFAULT '[]';
    ALTER TABLE decks ADD COLUMN types TEXT NOT NULL DEFAULT '[]';",
    // Flagging a question is gone (edit or delete it instead). Questions that
    // were flagged come back into use; the column stays, unused.
    "UPDATE items SET flagged = 0;",
    // Facts and variants, unclear questions, a per-deck switch for generation,
    // how each answer went, and mastery per concept of a deck.
    "ALTER TABLE items ADD COLUMN fact_id INTEGER;
    ALTER TABLE items ADD COLUMN unclear INTEGER NOT NULL DEFAULT 0;
    ALTER TABLE decks ADD COLUMN generate INTEGER;
    ALTER TABLE reviews ADD COLUMN answer_ms INTEGER;
    ALTER TABLE reviews ADD COLUMN feedback_ms INTEGER;
    ALTER TABLE reviews ADD COLUMN viewed_why INTEGER;
    ALTER TABLE reviews ADD COLUMN followup INTEGER;
    CREATE TABLE concept_state (
        deck_id INTEGER NOT NULL REFERENCES decks(id) ON DELETE CASCADE,
        name TEXT NOT NULL,
        mastery REAL NOT NULL,
        evidence INTEGER NOT NULL,
        updated_at INTEGER NOT NULL,
        PRIMARY KEY (deck_id, name)
    );",
    // Categories: the closed, broad list a deck's mastery is kept under, and the
    // standing rules from critiquing questions ("no date questions").
    "CREATE TABLE categories (
        deck_id INTEGER NOT NULL REFERENCES decks(id) ON DELETE CASCADE,
        name TEXT NOT NULL,
        position INTEGER NOT NULL,
        PRIMARY KEY (deck_id, name)
    );
    ALTER TABLE decks ADD COLUMN avoid TEXT NOT NULL DEFAULT '[]';",
    // Notes were added after the categories were chosen: check that they still cover everything.
    "ALTER TABLE decks ADD COLUMN categories_stale INTEGER NOT NULL DEFAULT 0;",
];

pub struct Store {
    conn: Connection,
}

impl Store {
    pub(crate) fn conn(&self) -> &Connection {
        &self.conn
    }

    /// Open (creating if need be) the library file at `path`. A file that is
    /// damaged is refused and left untouched. Once it opens, a copy is kept next
    /// to it (see [`backup_path`]) at most once a day.
    pub fn open(path: &Path) -> Result<Self> {
        let store = Self::init(Connection::open(path)?)?;
        store.keep_backup(path);
        Ok(store)
    }

    pub fn open_in_memory() -> Result<Self> {
        Self::init(Connection::open_in_memory()?)
    }

    fn init(mut conn: Connection) -> Result<Self> {
        // The terminal app and the web server may share one file; wait for the
        // other's write instead of failing the moment it holds the lock.
        conn.busy_timeout(std::time::Duration::from_secs(5))?;
        // A write that starts by reading must take the write lock first: with the
        // default, it reads, another writer commits, and the upgrade then fails at
        // once ("database is locked") whatever the timeout says.
        conn.set_transaction_behavior(rusqlite::TransactionBehavior::Immediate);
        conn.pragma_update(None, "foreign_keys", true)?;
        let _: String = conn.query_row("PRAGMA journal_mode = WAL", [], |r| r.get(0))?;
        // Refuse a damaged file now, with a message, rather than failing on some
        // later screen. (A quick check reads the file once; a library is small.)
        let check: String = conn.query_row("PRAGMA quick_check(1)", [], |r| r.get(0))?;
        if check != "ok" {
            return Err(StoreError::Corrupt(check));
        }
        let version: i64 = conn.pragma_query_value(None, "user_version", |r| r.get(0))?;
        if version > MIGRATIONS.len() as i64 {
            return Err(StoreError::TooNew(version));
        }
        for (i, sql) in MIGRATIONS.iter().enumerate().skip(version as usize) {
            let tx = conn.unchecked_transaction()?;
            tx.execute_batch(sql)?;
            tx.pragma_update(None, "user_version", i as i64 + 1)?;
            tx.commit()?;
        }
        Ok(Store { conn })
    }

    /// Keep a copy of the library beside it, so a damaged file has something to
    /// be restored from. Taken with SQLite's own `VACUUM INTO` (a consistent copy
    /// even while the file is in use; a plain file copy of a WAL database is not),
    /// written aside and renamed so a half-written copy never replaces a good one.
    /// At most one a day, and only once there is something worth keeping. Best
    /// effort: a failure here must never stop Meno starting.
    fn keep_backup(&self, path: &Path) {
        let decks: i64 = self
            .conn
            .query_row("SELECT COUNT(*) FROM decks", [], |r| r.get(0))
            .unwrap_or(0);
        if decks == 0 {
            return;
        }
        let bak = backup_path(path);
        let fresh = std::fs::metadata(&bak)
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.elapsed().ok())
            .is_some_and(|age| age < BACKUP_EVERY);
        if fresh {
            return;
        }
        let tmp = bak.with_extension("bak.tmp");
        let _ = std::fs::remove_file(&tmp);
        let made = self
            .conn
            .execute("VACUUM INTO ?1", [tmp.to_string_lossy().as_ref()])
            .is_ok();
        if made {
            let _ = std::fs::rename(&tmp, &bak);
        } else {
            let _ = std::fs::remove_file(&tmp);
        }
    }

    /// Import a parsed deck. Fails if a deck with that name exists.
    pub fn import_deck(&mut self, deck: &DeckDraft) -> Result<DeckId> {
        let tx = self.conn.transaction()?;
        let exists: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM decks WHERE name = ?1)",
            [&deck.name],
            |r| r.get(0),
        )?;
        if exists {
            return Err(StoreError::DuplicateDeck(deck.name.clone()));
        }
        tx.execute(
            "INSERT INTO decks (name, tags) VALUES (?1, ?2)",
            params![deck.name, serde_json::to_string(&deck.tags)?],
        )?;
        let deck_id = tx.last_insert_rowid();
        for (pos, item) in deck.items.iter().enumerate() {
            insert_item(&tx, deck_id, pos as i64, item, Source::Human)?;
        }
        tx.commit()?;
        Ok(deck_id)
    }

    /// Run `SELECT <deck columns> FROM decks d <tail>`; the one place deck rows are read.
    fn query_decks(&self, tail: &str, params: impl rusqlite::Params) -> Result<Vec<DeckSummary>> {
        let sql = format!(
            "SELECT d.id, d.name, d.tags, (SELECT COUNT(*) FROM items i WHERE i.deck_id = d.id) FROM decks d {tail}"
        );
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map(params, |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, i64>(3)?,
            ))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (id, name, tags, n) = row?;
            out.push(DeckSummary {
                id,
                name,
                tags: serde_json::from_str(&tags)?,
                item_count: n as usize,
            });
        }
        Ok(out)
    }

    pub fn decks(&self) -> Result<Vec<DeckSummary>> {
        self.query_decks("ORDER BY d.name", [])
    }

    pub fn deck(&self, id: DeckId) -> Result<Option<DeckSummary>> {
        Ok(self
            .query_decks("WHERE d.id = ?1", [id])?
            .into_iter()
            .next())
    }

    /// How this deck's new questions are written. A deck that is missing, or a
    /// style that cannot be read, gives the default.
    pub fn deck_style(&self, id: DeckId) -> Result<crate::config::Style> {
        let row: Option<(String, String, String)> = self
            .conn
            .query_row(
                "SELECT difficulty, types, avoid FROM decks WHERE id = ?1",
                [id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()?;
        let (difficulty, types, avoid) = row.unwrap_or_default();
        Ok(crate::config::Style {
            difficulty: serde_json::from_str(&difficulty).unwrap_or_default(),
            types: serde_json::from_str(&types).unwrap_or_default(),
            avoid: serde_json::from_str(&avoid).unwrap_or_default(),
        })
    }

    /// Choose how this deck's new questions are written. Questions already in
    /// the deck are not changed.
    pub fn set_deck_style(&self, id: DeckId, style: &crate::config::Style) -> Result<()> {
        let mut difficulty = style.difficulty.clone();
        difficulty.sort();
        difficulty.dedup();
        let mut types = style.types.clone();
        types.sort();
        types.dedup();
        // Every type is the same as none chosen; store the plain form.
        if types.len() == crate::config::QuestionType::ALL.len() {
            types.clear();
        }
        self.conn.execute(
            "UPDATE decks SET difficulty = ?1, types = ?2, avoid = ?3 WHERE id = ?4",
            params![
                serde_json::to_string(&difficulty)?,
                serde_json::to_string(&types)?,
                serde_json::to_string(&style.avoid)?,
                id
            ],
        )?;
        Ok(())
    }

    pub fn delete_deck(&mut self, id: DeckId) -> Result<()> {
        self.conn.execute("DELETE FROM decks WHERE id = ?1", [id])?;
        Ok(())
    }

    /// Run `SELECT <item columns> FROM items i <tail>`; the one place item rows are read.
    pub(crate) fn query_items(
        &self,
        tail: &str,
        params: impl rusqlite::Params,
    ) -> Result<Vec<Item>> {
        let sql = format!(
            "SELECT i.id, i.deck_id, i.prompt, i.kind, i.explanation, i.tags FROM items i {tail}"
        );
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map(params, |r| {
            Ok(RawItem {
                id: r.get(0)?,
                deck_id: r.get(1)?,
                prompt: r.get(2)?,
                kind: r.get(3)?,
                explanation: r.get(4)?,
                tags: r.get(5)?,
            })
        })?;
        rows.map(|r| r?.into_item()).collect()
    }

    pub fn items(&self, deck: DeckId) -> Result<Vec<Item>> {
        self.query_items("WHERE i.deck_id = ?1 ORDER BY i.position, i.id", [deck])
    }

    /// The items with these ids, in the order given; ids that no longer exist are skipped.
    pub fn items_by_ids(&self, ids: &[ItemId]) -> Result<Vec<Item>> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let marks = vec!["?"; ids.len()].join(",");
        let mut found = self.query_items(
            &format!("WHERE i.id IN ({marks})"),
            rusqlite::params_from_iter(ids),
        )?;
        found.sort_by_key(|i| ids.iter().position(|id| *id == i.id));
        Ok(found)
    }

    pub fn item(&self, id: ItemId) -> Result<Option<Item>> {
        Ok(self
            .query_items("WHERE i.id = ?1", [id])?
            .into_iter()
            .next())
    }

    /// Append an item to a deck (used by generation).
    pub fn add_item(&mut self, deck: DeckId, item: &ItemDraft, source: Source) -> Result<ItemId> {
        let tx = self.conn.transaction()?;
        let pos: i64 = tx.query_row(
            "SELECT COALESCE(MAX(position) + 1, 0) FROM items WHERE deck_id = ?1",
            [deck],
            |r| r.get(0),
        )?;
        let id = insert_item(&tx, deck, pos, item, source)?;
        tx.commit()?;
        Ok(id)
    }

    /// Replace an item's text, answers, explanation and tags. Its study
    /// history stays when the answer is unchanged and is reset when the
    /// answer changed (the old schedule no longer describes what is asked).
    /// The item then counts as written by a person.
    pub fn update_item(&mut self, id: ItemId, draft: &ItemDraft) -> Result<()> {
        let old = self.item(id)?;
        let answer_changed = old.is_none_or(|o| o.draft.kind != draft.kind);
        let tx = self.conn.transaction()?;
        tx.execute(
            "UPDATE items SET prompt = ?1, kind = ?2, explanation = ?3, tags = ?4, source = 'human' WHERE id = ?5",
            params![
                draft.prompt,
                serde_json::to_string(&draft.kind)?,
                draft.explanation,
                serde_json::to_string(&draft.tags)?,
                id
            ],
        )?;
        if answer_changed {
            tx.execute("DELETE FROM memory_state WHERE item_id = ?1", [id])?;
        }
        tx.commit()?;
        Ok(())
    }

    pub fn delete_item(&mut self, id: ItemId) -> Result<()> {
        self.conn.execute("DELETE FROM items WHERE id = ?1", [id])?;
        Ok(())
    }

    /// Delete these items, with their history. Returns how many were deleted.
    /// All or nothing.
    pub fn delete_items(&mut self, ids: &[ItemId]) -> Result<usize> {
        let tx = self.conn.unchecked_transaction()?;
        let mut deleted = 0;
        for id in ids {
            deleted += tx.execute("DELETE FROM items WHERE id = ?1", [id])?;
        }
        tx.commit()?;
        Ok(deleted)
    }

    /// Export a deck back to the draft form (for the deck file writer).
    pub fn export_deck(&self, id: DeckId) -> Result<Option<DeckDraft>> {
        let head = self
            .conn
            .query_row("SELECT name, tags FROM decks WHERE id = ?1", [id], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
            })
            .optional()?;
        let Some((name, tags)) = head else {
            return Ok(None);
        };
        let items = self.items(id)?.into_iter().map(|i| i.draft).collect();
        Ok(Some(DeckDraft {
            name,
            tags: serde_json::from_str(&tags)?,
            items,
        }))
    }
}

pub(crate) fn insert_item(
    tx: &rusqlite::Transaction,
    deck: DeckId,
    pos: i64,
    item: &ItemDraft,
    source: Source,
) -> Result<ItemId> {
    let kind = serde_json::to_string(&item.kind)?;
    tx.execute(
        "INSERT INTO items (deck_id, position, prompt, kind, explanation, tags, source) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        params![
            deck,
            pos,
            item.prompt,
            kind,
            item.explanation,
            serde_json::to_string(&item.tags)?,
            match source {
                Source::Human => "human",
                Source::Ai => "ai",
            }
        ],
    )?;
    Ok(tx.last_insert_rowid())
}

/// An item row as stored: JSON columns still encoded.
struct RawItem {
    id: ItemId,
    deck_id: DeckId,
    prompt: String,
    kind: String,
    explanation: Option<String>,
    tags: String,
}

impl RawItem {
    fn into_item(self) -> Result<Item> {
        Ok(Item {
            id: self.id,
            deck_id: self.deck_id,
            draft: ItemDraft {
                prompt: self.prompt,
                kind: serde_json::from_str(&self.kind)?,
                explanation: self.explanation,
                tags: serde_json::from_str(&self.tags)?,
            },
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::format::parse_deck;
    use crate::model::Kind;

    fn has_memory(s: &Store, id: ItemId) -> bool {
        s.conn
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM memory_state WHERE item_id = ?1)",
                [id],
                |r| r.get(0),
            )
            .unwrap()
    }

    #[test]
    fn editing_keeps_memory_unless_the_answer_changes() {
        let mut s = Store::open_in_memory().unwrap();
        let deck_id = s.import_deck(&deck()).unwrap();
        let item = s.items(deck_id).unwrap().remove(0);
        s.conn
            .execute(
                "INSERT INTO memory_state VALUES (?1, 1, 1.0, 1.0, 0, 0, 1, 0, 0, 0)",
                [item.id],
            )
            .unwrap();
        let mut draft = item.draft.clone();
        draft.prompt = "reworded?".into();
        draft.explanation = Some("new".into());
        s.update_item(item.id, &draft).unwrap();
        let after = s.item(item.id).unwrap().unwrap();
        assert_eq!(after.draft, draft);
        assert!(has_memory(&s, item.id), "same answer keeps the schedule");
        draft.kind = Kind::Short {
            answers: vec!["different".into()],
        };
        s.update_item(item.id, &draft).unwrap();
        assert!(!has_memory(&s, item.id), "a new answer resets it");
    }

    fn deck() -> DeckDraft {
        parse_deck("# Deck: Bio\nTags: x\n\nQ: a?\nA: b\nWhy: because\n\nC: {{x}} marks the spot\n")
            .unwrap()
    }

    #[test]
    fn import_then_export_round_trips() {
        let mut s = Store::open_in_memory().unwrap();
        let id = s.import_deck(&deck()).unwrap();
        assert_eq!(s.export_deck(id).unwrap().unwrap(), deck());
        let list = s.decks().unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].item_count, 2);
    }

    #[test]
    fn duplicate_deck_name_rejected_and_nothing_written() {
        let mut s = Store::open_in_memory().unwrap();
        s.import_deck(&deck()).unwrap();
        assert!(matches!(
            s.import_deck(&deck()),
            Err(StoreError::DuplicateDeck(_))
        ));
        assert_eq!(s.decks().unwrap().len(), 1);
    }

    #[test]
    fn added_items_record_their_source_and_can_be_deleted() {
        let mut s = Store::open_in_memory().unwrap();
        let d = s.import_deck(&deck()).unwrap();
        let mut draft = deck().items[0].clone();
        draft.prompt = "generated?".into();
        let id = s.add_item(d, &draft, Source::Ai).unwrap();
        let source: String = s
            .conn()
            .query_row("SELECT source FROM items WHERE id = ?1", [id], |r| r.get(0))
            .unwrap();
        assert_eq!(source, "ai", "provenance is recorded");
        s.delete_item(id).unwrap();
        assert!(s.item(id).unwrap().is_none());
        assert_eq!(s.items(d).unwrap().len(), 2);
    }

    #[test]
    fn deleting_a_deck_removes_its_items() {
        let mut s = Store::open_in_memory().unwrap();
        let d = s.import_deck(&deck()).unwrap();
        s.delete_deck(d).unwrap();
        assert!(s.decks().unwrap().is_empty());
        assert!(s.items(d).unwrap().is_empty());
    }

    #[test]
    fn persists_across_reopen_and_rejects_newer_schema() {
        let dir = std::env::temp_dir().join(format!("meno-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("m.db");
        {
            let mut s = Store::open(&path).unwrap();
            s.import_deck(&deck()).unwrap();
        }
        assert_eq!(Store::open(&path).unwrap().decks().unwrap().len(), 1);
        Connection::open(&path)
            .unwrap()
            .pragma_update(None, "user_version", 99)
            .unwrap();
        assert!(matches!(Store::open(&path), Err(StoreError::TooNew(99))));
        std::fs::remove_dir_all(&dir).ok();
    }
}

#[cfg(test)]
mod items_by_ids_tests {
    use super::*;
    use crate::format::parse_deck;

    #[test]
    fn returns_requested_items_in_the_requested_order_skipping_missing() {
        let mut s = Store::open_in_memory().unwrap();
        let d = s
            .import_deck(
                &parse_deck("# Deck: A\n\nQ: 1?\nA: 1\n\nQ: 2?\nA: 2\n\nQ: 3?\nA: 3\n").unwrap(),
            )
            .unwrap();
        let ids: Vec<_> = s.items(d).unwrap().iter().map(|i| i.id).collect();
        let got = s.items_by_ids(&[ids[2], 9999, ids[0]]).unwrap();
        assert_eq!(
            got.iter().map(|i| i.id).collect::<Vec<_>>(),
            vec![ids[2], ids[0]]
        );
        assert!(s.items_by_ids(&[]).unwrap().is_empty());
    }
}

#[cfg(test)]
mod deck_lookup_tests {
    use super::*;
    use crate::format::parse_deck;

    #[test]
    fn a_deck_is_found_by_id_with_its_count_and_a_missing_one_is_none() {
        let mut s = Store::open_in_memory().unwrap();
        let a = s
            .import_deck(&parse_deck("# Deck: A\nTags: x\n\nQ: 1?\nA: 1\n\nQ: 2?\nA: 2\n").unwrap())
            .unwrap();
        let b = s
            .import_deck(&parse_deck("# Deck: B\n\nQ: 3?\nA: 3\n").unwrap())
            .unwrap();
        let found = s.deck(a).unwrap().unwrap();
        assert_eq!(
            (found.name.as_str(), found.item_count, found.tags.clone()),
            ("A", 2, vec!["x".to_string()])
        );
        assert_eq!(s.deck(b).unwrap().unwrap().item_count, 1);
        assert!(s.deck(9999).unwrap().is_none());
        assert_eq!(s.decks().unwrap().len(), 2, "listing is unchanged");
    }

    #[test]
    fn a_deck_remembers_how_its_questions_are_written() {
        use crate::config::{Difficulty, QuestionType, Style};
        let mut s = Store::open_in_memory().unwrap();
        let a = s
            .import_deck(&DeckDraft {
                name: "A".into(),
                ..Default::default()
            })
            .unwrap();
        let b = s
            .import_deck(&DeckDraft {
                name: "B".into(),
                ..Default::default()
            })
            .unwrap();
        assert!(
            s.deck_style(a).unwrap().is_default(),
            "new decks have no style"
        );
        assert!(
            s.deck_style(999).unwrap().is_default(),
            "a missing deck reads as default"
        );
        s.set_deck_style(
            a,
            &Style {
                difficulty: vec![Difficulty::Hard, Difficulty::Easy, Difficulty::Hard],
                types: vec![QuestionType::Choice],
                ..Default::default()
            },
        )
        .unwrap();
        let got = s.deck_style(a).unwrap();
        assert_eq!(
            got.difficulty,
            [Difficulty::Easy, Difficulty::Hard],
            "sorted, no repeats"
        );
        assert_eq!(got.types, [QuestionType::Choice]);
        assert!(
            s.deck_style(b).unwrap().is_default(),
            "another deck is untouched"
        );
        s.set_deck_style(
            a,
            &Style {
                difficulty: vec![],
                types: QuestionType::ALL.to_vec(),
                ..Default::default()
            },
        )
        .unwrap();
        assert!(s.deck_style(a).unwrap().is_default());
        let stored: String = s
            .conn()
            .query_row("SELECT types FROM decks WHERE id = ?1", [a], |r| r.get(0))
            .unwrap();
        assert_eq!(stored, "[]", "every type is stored as none chosen");
    }

    #[test]
    fn upgrading_brings_flagged_questions_back_into_use() {
        let dir = std::env::temp_dir().join(format!("meno-unflag-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("old.db");
        {
            let mut s = Store::open(&path).unwrap();
            let d = s
                .import_deck(&crate::format::parse_deck("Q: a?\nA: b\n").unwrap())
                .unwrap();
            let id = s.items(d).unwrap()[0].id;
            // As an older Meno left it: flagged, and the schema one step back.
            s.conn()
                .execute("UPDATE items SET flagged = 1 WHERE id = ?1", [id])
                .unwrap();
            // The upgrade step that unflags runs again, as it would on upgrade.
            let unflag = MIGRATIONS
                .iter()
                .find(|m| m.starts_with("UPDATE items SET flagged"))
                .unwrap();
            s.conn().execute_batch(unflag).unwrap();
        }
        let s = Store::open(&path).unwrap();
        let flagged: i64 = s
            .conn()
            .query_row("SELECT COUNT(*) FROM items WHERE flagged = 1", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(
            flagged, 0,
            "nothing stays hidden by a flag that can no longer be undone"
        );
        std::fs::remove_dir_all(&dir).ok();
    }
}

#[cfg(test)]
mod failure_tests {
    //! What happens when the library file or the disk misbehaves.

    use super::*;
    use crate::format::parse_deck;

    fn temp(tag: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("meno-fail-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn deck(n: usize) -> crate::model::DeckDraft {
        let text: String = (0..n)
            .map(|i| format!("Q: question {i}?\nA: answer {i}\n\n"))
            .collect();
        let mut d = parse_deck(&format!("# Deck: Bio\n\n{text}")).unwrap();
        d.name = "Bio".into();
        d
    }

    /// The message a person would read if opening `path` fails.
    fn said(path: &Path) -> String {
        match Store::open(path) {
            Ok(_) => panic!("{} opened", path.display()),
            Err(e) => crate::friendly::library_problem(path, &e),
        }
    }

    #[test]
    fn a_file_that_is_not_a_library_is_refused_in_words_and_left_alone() {
        let dir = temp("junk");
        let path = dir.join("meno.db");
        let junk: Vec<u8> = (0..5000u32)
            .map(|i| (i.wrapping_mul(2654435761) >> 7) as u8)
            .collect();
        std::fs::write(&path, &junk).unwrap();
        let msg = said(&path);
        assert!(msg.contains("damaged, or is not a Meno library"), "{msg}");
        assert!(msg.contains("has not changed it"), "{msg}");
        assert!(msg.contains("meno.db"), "names the file: {msg}");
        assert!(
            !msg.contains("Error code") && !msg.contains("SQLITE"),
            "no jargon: {msg}"
        );
        assert_eq!(std::fs::read(&path).unwrap(), junk, "never touched");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_library_cut_short_or_scribbled_on_is_refused_not_half_read() {
        let dir = temp("damaged");
        let good = dir.join("good.db");
        {
            let mut s = Store::open(&good).unwrap();
            s.import_deck(&deck(300)).unwrap();
        }
        let bytes = std::fs::read(&good).unwrap();
        assert!(
            bytes.len() > 20_000,
            "big enough to damage: {}",
            bytes.len()
        );

        let cut = dir.join("cut.db");
        std::fs::write(&cut, &bytes[..bytes.len() / 2]).unwrap();
        assert!(said(&cut).contains("damaged"), "{}", said(&cut));

        let scribbled = dir.join("scribbled.db");
        let mut b = bytes.clone();
        for byte in &mut b[8192..16384] {
            *byte = 0xFF;
        }
        std::fs::write(&scribbled, &b).unwrap();
        let msg = said(&scribbled);
        assert!(msg.contains("damaged"), "{msg}");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_library_from_a_newer_meno_says_so() {
        let dir = temp("newer");
        let path = dir.join("meno.db");
        {
            let s = Store::open(&path).unwrap();
            s.conn().pragma_update(None, "user_version", 99).unwrap();
        }
        let msg = said(&path);
        assert!(msg.contains("newer Meno"), "{msg}");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_folder_that_cannot_be_written_says_so() {
        let msg = {
            let path = Path::new("/proc/meno-cannot-write-here/meno.db");
            match Store::open(path) {
                Ok(_) => panic!("opened"),
                Err(e) => crate::friendly::library_problem(path, &e),
            }
        };
        assert!(
            msg.contains("can't open") && msg.contains("allowed to write"),
            "{msg}"
        );
    }

    #[test]
    fn a_daily_copy_is_kept_and_can_replace_a_damaged_library() {
        let dir = temp("backup");
        let path = dir.join("meno.db");
        let bak = backup_path(&path);
        assert!(bak.ends_with("meno.db.bak"));
        {
            Store::open(&path).unwrap();
        }
        assert!(!bak.exists(), "nothing worth keeping in an empty library");
        {
            let mut s = Store::open(&path).unwrap();
            s.import_deck(&deck(5)).unwrap();
        }
        // The copy is taken when the library is opened with something in it.
        Store::open(&path).unwrap();
        assert!(bak.exists());
        let first = std::fs::metadata(&bak).unwrap().modified().unwrap();
        Store::open(&path).unwrap();
        assert_eq!(
            std::fs::metadata(&bak).unwrap().modified().unwrap(),
            first,
            "not again within the day"
        );
        // A day later it is renewed.
        let old = std::time::SystemTime::now() - std::time::Duration::from_secs(2 * 86_400);
        std::fs::File::options()
            .write(true)
            .open(&bak)
            .unwrap()
            .set_modified(old)
            .unwrap();
        Store::open(&path).unwrap();
        assert!(std::fs::metadata(&bak).unwrap().modified().unwrap() > old);
        assert!(
            !bak.with_extension("bak.tmp").exists(),
            "no half-written copy left"
        );

        // The library is damaged; the message points at the copy; the copy restores.
        std::fs::write(&path, b"this is no longer a database at all, just text").unwrap();
        let _ = std::fs::remove_file(path.with_extension("db-wal"));
        let _ = std::fs::remove_file(path.with_extension("db-shm"));
        let msg = said(&path);
        assert!(msg.contains("meno.db.bak"), "names the copy: {msg}");
        std::fs::copy(&bak, &path).unwrap();
        let s = Store::open(&path).unwrap();
        let decks = s.decks().unwrap();
        assert_eq!(
            (decks.len(), decks[0].item_count),
            (1, 5),
            "everything is back"
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    // Copies the library and its write-ahead log while the library is open, which
    // Windows does not allow, so this runs where the files can be read in use.
    #[cfg(unix)]
    #[test]
    fn a_crash_in_the_middle_of_a_write_leaves_only_what_was_saved() {
        let dir = temp("crash");
        let path = dir.join("meno.db");
        let mut s = Store::open(&path).unwrap();
        let id = s.import_deck(&deck(2)).unwrap();
        // A write is under way: a hundred questions added, not yet committed.
        let tx = s.conn().unchecked_transaction().unwrap();
        for i in 0..100 {
            tx.execute(
                "INSERT INTO items (deck_id, position, prompt, kind, tags, source) VALUES (?1, ?2, 'half', '{\"Cloze\":null}', '[]', 'ai')",
                params![id, 100 + i],
            )
            .unwrap();
        }
        // The power goes now: what is on disk at this instant is all there is.
        let crashed = dir.join("after-crash.db");
        std::fs::copy(&path, &crashed).unwrap();
        let wal = dir.join("meno.db-wal");
        if wal.exists() {
            std::fs::copy(&wal, dir.join("after-crash.db-wal")).unwrap();
        }
        drop(tx);
        let back = Store::open(&crashed).expect("a crashed library opens");
        assert_eq!(
            back.items(id).unwrap().len(),
            2,
            "the unfinished write is not half there"
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn two_programs_writing_at_once_wait_for_each_other() {
        let dir = temp("busy");
        let path = dir.join("meno.db");
        let mut a = Store::open(&path).unwrap();
        let mut b = Store::open(&path).unwrap();
        a.import_deck(&deck(1)).unwrap();
        let hold = std::thread::spawn(move || {
            let tx = a.conn().unchecked_transaction().unwrap();
            tx.execute("INSERT INTO decks (name) VALUES ('Slow')", [])
                .unwrap();
            std::thread::sleep(std::time::Duration::from_millis(400));
            tx.commit().unwrap();
            a
        });
        std::thread::sleep(std::time::Duration::from_millis(100));
        // The other writer has the lock; this one waits instead of failing.
        let mut other = deck(1);
        other.name = "Fast".into();
        b.import_deck(&other).expect("waited for the lock");
        let a = hold.join().unwrap();
        assert_eq!(a.decks().unwrap().len(), 3);
        std::fs::remove_dir_all(&dir).ok();
    }

    /// Fill the library until SQLite says the disk is full, down to the last
    /// free corner: even a tiny question will not fit afterwards.
    fn fill(s: &mut Store, deck: DeckId) -> StoreError {
        let pages: i64 = s
            .conn()
            .query_row("PRAGMA page_count", [], |r| r.get(0))
            .unwrap();
        s.conn()
            .pragma_update(None, "max_page_count", pages + 6)
            .unwrap();
        let big = "x".repeat(2000);
        for i in 0..10_000 {
            let mut d = parse_deck("Q: q?\nA: a\n").unwrap().items.remove(0);
            d.prompt = format!("{i} {big}");
            if let Err(e) = s.add_item(deck, &d, Source::Human) {
                // Squeeze small ones into what is left until nothing fits.
                for j in 0..5_000 {
                    let mut tiny = parse_deck("Q: q?\nA: a\n").unwrap().items.remove(0);
                    tiny.prompt = format!("t{j}");
                    if s.add_item(deck, &tiny, Source::Human).is_err() {
                        break;
                    }
                }
                return e;
            }
        }
        panic!("the disk never filled");
    }

    #[test]
    fn a_full_disk_is_said_in_words_and_loses_nothing() {
        let mut s = Store::open_in_memory().unwrap();
        let id = s.import_deck(&deck(3)).unwrap();
        let before = s.items(id).unwrap().len();
        let err = fill(&mut s, id);
        let msg = crate::friendly::save_problem(&err);
        assert!(
            msg.contains("disk is full") && msg.contains("safe"),
            "{msg}"
        );
        let after = s.items(id).unwrap().len();
        assert!(after >= before, "nothing already saved was lost");
        // Reading still works, and so does saving once there is room.
        s.conn()
            .pragma_update(None, "max_page_count", 1_000_000)
            .unwrap();
        let mut d = parse_deck("Q: later?\nA: yes\n").unwrap().items.remove(0);
        d.prompt = "later".into();
        s.add_item(id, &d, Source::Human).expect("saves again");
    }

    #[test]
    fn a_review_that_cannot_be_saved_is_an_error_the_session_can_show() {
        use crate::schedule::{Rating, Scheduler};
        use crate::study::{Mode, ReviewInput};
        let mut s = Store::open_in_memory().unwrap();
        let id = s.import_deck(&deck(1)).unwrap();
        let item = s.items(id).unwrap()[0].id;
        let _ = fill(&mut s, id);
        let input = ReviewInput {
            item,
            session: None,
            mode: Mode::Endless,
            rating: Rating::Good,
            correct: true,
            answer: None,
            signals: Default::default(),
        };
        // Some reviews may squeeze into a page that is already there; keep going
        // until one cannot.
        let mut failed = None;
        for _ in 0..2000 {
            if let Err(e) = s.record_review(&input, &Scheduler::default(), chrono::Utc::now()) {
                failed = Some(e);
                break;
            }
        }
        let e = failed.expect("a full disk eventually refuses a review");
        assert!(crate::friendly::save_problem(&e).contains("disk is full"));
    }

    #[test]
    fn rebuilding_never_throws_the_old_questions_away_when_the_new_ones_do_not_save() {
        use crate::session::settle::{settle, Delivery, Generation};
        let mut s = Store::open_in_memory().unwrap();
        let id = s.import_deck(&deck(3)).unwrap();
        let old: Vec<ItemId> = s.items(id).unwrap().iter().map(|i| i.id).collect();
        let _ = fill(&mut s, id);
        let before = s.items(id).unwrap().len();
        let report = crate::generate::Report {
            accepted: parse_deck("Q: fresh?\nA: yes\n\nQ: fresher?\nA: yes\n")
                .unwrap()
                .items,
            ..Default::default()
        };
        let done = Generation {
            deck: id,
            deck_name: "Bio".into(),
            report: Ok(report),
            notes: vec![None, None],
            replacing: old.clone(),
            categories: Vec::new(),
            progress: None,
        };
        let r = settle(&mut s, done, false);
        let after: Vec<ItemId> = s.items(id).unwrap().iter().map(|i| i.id).collect();
        for kept in &old {
            assert!(after.contains(kept), "old question {kept} was thrown away");
        }
        assert!(after.len() >= before, "the deck did not shrink");
        assert!(r.save_failed.is_some(), "and the person is told why");
        assert!(matches!(r.outcome, Delivery::Told { error: true, .. }));
    }
}
