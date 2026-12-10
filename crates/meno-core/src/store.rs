//! SQLite persistence. The database is canonical (see ADR 0002).

use std::path::Path;

use rusqlite::{params, Connection, OptionalExtension};

use crate::model::{DeckDraft, ItemDraft, Kind};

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
}

pub type Result<T> = std::result::Result<T, StoreError>;

pub type DeckId = i64;
pub type ItemId = i64;

/// Where an item came from.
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
    pub source: Source,
    pub flagged: bool,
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
];

pub struct Store {
    conn: Connection,
}

impl Store {
    pub(crate) fn conn(&self) -> &Connection {
        &self.conn
    }

    pub fn open(path: &Path) -> Result<Self> {
        Self::init(Connection::open(path)?)
    }

    pub fn open_in_memory() -> Result<Self> {
        Self::init(Connection::open_in_memory()?)
    }

    fn init(conn: Connection) -> Result<Self> {
        conn.pragma_update(None, "foreign_keys", true)?;
        let _: String = conn.query_row("PRAGMA journal_mode = WAL", [], |r| r.get(0))?;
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

    pub fn decks(&self) -> Result<Vec<DeckSummary>> {
        let mut stmt = self.conn.prepare(
            "SELECT d.id, d.name, d.tags, (SELECT COUNT(*) FROM items i WHERE i.deck_id = d.id) FROM decks d ORDER BY d.name",
        )?;
        let rows = stmt.query_map([], |r| {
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

    pub fn delete_deck(&mut self, id: DeckId) -> Result<()> {
        self.conn.execute("DELETE FROM decks WHERE id = ?1", [id])?;
        Ok(())
    }

    pub fn items(&self, deck: DeckId) -> Result<Vec<Item>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, deck_id, prompt, kind, explanation, tags, source, flagged FROM items WHERE deck_id = ?1 ORDER BY position, id",
        )?;
        let rows = stmt.query_map([deck], row_to_raw)?;
        rows.map(|r| raw_to_item(r?)).collect()
    }

    pub fn item(&self, id: ItemId) -> Result<Option<Item>> {
        let raw = self
            .conn
            .query_row("SELECT id, deck_id, prompt, kind, explanation, tags, source, flagged FROM items WHERE id = ?1", [id], row_to_raw)
            .optional()?;
        raw.map(raw_to_item).transpose()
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

    pub fn update_item(&mut self, id: ItemId, item: &ItemDraft) -> Result<()> {
        let kind = kind_to_json(&item.kind)?;
        self.conn.execute(
            "UPDATE items SET prompt = ?1, kind = ?2, explanation = ?3, tags = ?4 WHERE id = ?5",
            params![
                item.prompt,
                kind,
                item.explanation,
                serde_json::to_string(&item.tags)?,
                id
            ],
        )?;
        Ok(())
    }

    pub fn set_flagged(&mut self, id: ItemId, flagged: bool) -> Result<()> {
        self.conn.execute(
            "UPDATE items SET flagged = ?1 WHERE id = ?2",
            params![flagged, id],
        )?;
        Ok(())
    }

    pub fn delete_item(&mut self, id: ItemId) -> Result<()> {
        self.conn.execute("DELETE FROM items WHERE id = ?1", [id])?;
        Ok(())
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

fn kind_to_json(kind: &Kind) -> Result<String> {
    Ok(serde_json::to_string(kind)?)
}

fn insert_item(
    tx: &rusqlite::Transaction,
    deck: DeckId,
    pos: i64,
    item: &ItemDraft,
    source: Source,
) -> Result<ItemId> {
    let kind = kind_to_json(&item.kind)?;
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

type Raw = (
    i64,
    i64,
    String,
    String,
    Option<String>,
    String,
    String,
    bool,
);

fn row_to_raw(r: &rusqlite::Row) -> rusqlite::Result<Raw> {
    Ok((
        r.get(0)?,
        r.get(1)?,
        r.get(2)?,
        r.get(3)?,
        r.get(4)?,
        r.get(5)?,
        r.get(6)?,
        r.get(7)?,
    ))
}

fn raw_to_item(
    (id, deck_id, prompt, kind, explanation, tags, source, flagged): Raw,
) -> Result<Item> {
    Ok(Item {
        id,
        deck_id,
        draft: ItemDraft {
            prompt,
            kind: serde_json::from_str(&kind)?,
            explanation,
            tags: serde_json::from_str(&tags)?,
        },
        source: if source == "ai" {
            Source::Ai
        } else {
            Source::Human
        },
        flagged,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::format::parse_deck;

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
    fn ai_items_flag_edit_delete() {
        let mut s = Store::open_in_memory().unwrap();
        let d = s.import_deck(&deck()).unwrap();
        let mut draft = deck().items[0].clone();
        draft.prompt = "generated?".into();
        let id = s.add_item(d, &draft, Source::Ai).unwrap();
        let it = s.item(id).unwrap().unwrap();
        assert_eq!(it.source, Source::Ai);
        assert!(!it.flagged);
        s.set_flagged(id, true).unwrap();
        assert!(s.item(id).unwrap().unwrap().flagged);
        draft.prompt = "edited?".into();
        s.update_item(id, &draft).unwrap();
        assert_eq!(s.item(id).unwrap().unwrap().draft.prompt, "edited?");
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
