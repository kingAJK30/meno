//! Notes: the user's own source material for a deck. Only extracted text is
//! stored, split into chunks so that each generation call can draw on the
//! parts of the notes it has used least.

use rusqlite::params;

use crate::store::{DeckId, ItemId, Result, Store};

pub type NoteId = i64;

/// One stored note, without its text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NoteInfo {
    pub id: NoteId,
    pub filename: String,
    pub added_at: i64,
    pub chars: usize,
    pub chunks: usize,
}

/// A piece of a note, as sampled for generation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chunk {
    pub note_id: NoteId,
    pub text: String,
}

impl Store {
    /// Add a note to a deck. A note with the same filename already in the deck
    /// is replaced, along with its chunks; items written from the old copy
    /// keep existing but lose their link.
    pub fn add_note(
        &mut self,
        deck: DeckId,
        filename: &str,
        text: &str,
        chunks: &[String],
    ) -> Result<NoteId> {
        let tx = self.conn().unchecked_transaction()?;
        tx.execute(
            "DELETE FROM notes WHERE deck_id = ?1 AND filename = ?2",
            params![deck, filename],
        )?;
        tx.execute(
            "INSERT INTO notes (deck_id, filename, text) VALUES (?1, ?2, ?3)",
            params![deck, filename, text],
        )?;
        let id = tx.last_insert_rowid();
        for (pos, c) in chunks.iter().enumerate() {
            tx.execute(
                "INSERT INTO chunks (note_id, position, text) VALUES (?1, ?2, ?3)",
                params![id, pos as i64, c],
            )?;
        }
        tx.commit()?;
        Ok(id)
    }

    pub fn notes(&self, deck: DeckId) -> Result<Vec<NoteInfo>> {
        let mut stmt = self.conn().prepare(
            "SELECT n.id, n.filename, n.added_at, LENGTH(n.text),
                    (SELECT COUNT(*) FROM chunks c WHERE c.note_id = n.id)
             FROM notes n WHERE n.deck_id = ?1 ORDER BY n.added_at, n.id",
        )?;
        let rows = stmt.query_map([deck], |r| {
            Ok(NoteInfo {
                id: r.get(0)?,
                filename: r.get(1)?,
                added_at: r.get(2)?,
                chars: r.get::<_, i64>(3)? as usize,
                chunks: r.get::<_, i64>(4)? as usize,
            })
        })?;
        Ok(rows.collect::<std::result::Result<_, _>>()?)
    }

    /// The full extracted text of a note.
    pub fn note_text(&self, id: NoteId) -> Result<Option<String>> {
        use rusqlite::OptionalExtension;
        Ok(self
            .conn()
            .query_row("SELECT text FROM notes WHERE id = ?1", [id], |r| r.get(0))
            .optional()?)
    }

    /// Delete a note. Its items stay; their link is cleared.
    pub fn delete_note(&mut self, id: NoteId) -> Result<()> {
        self.conn()
            .execute("DELETE FROM notes WHERE id = ?1", [id])?;
        Ok(())
    }

    /// Up to `n` chunks of the deck's notes, least used first (ties broken at
    /// random), each counted as used once more.
    pub fn sample_chunks(&self, deck: DeckId, n: usize) -> Result<Vec<Chunk>> {
        let mut stmt = self.conn().prepare(
            "SELECT c.id, c.note_id, c.text FROM chunks c
             JOIN notes n ON n.id = c.note_id
             WHERE n.deck_id = ?1 ORDER BY c.used, RANDOM() LIMIT ?2",
        )?;
        let rows: Vec<(i64, Chunk)> = stmt
            .query_map(params![deck, n as i64], |r| {
                Ok((
                    r.get(0)?,
                    Chunk {
                        note_id: r.get(1)?,
                        text: r.get(2)?,
                    },
                ))
            })?
            .collect::<std::result::Result<_, _>>()?;
        for (id, _) in &rows {
            self.conn()
                .execute("UPDATE chunks SET used = used + 1 WHERE id = ?1", [id])?;
        }
        Ok(rows.into_iter().map(|(_, c)| c).collect())
    }

    /// The deck a note belongs to.
    pub fn notes_deck(&self, note: NoteId) -> Result<Option<DeckId>> {
        use rusqlite::OptionalExtension;
        Ok(self
            .conn()
            .query_row("SELECT deck_id FROM notes WHERE id = ?1", [note], |r| {
                r.get(0)
            })
            .optional()?)
    }

    /// Record which note an item was written from.
    pub fn link_item_to_note(&self, item: ItemId, note: Option<NoteId>) -> Result<()> {
        self.conn().execute(
            "UPDATE items SET note_id = ?1 WHERE id = ?2",
            params![note, item],
        )?;
        Ok(())
    }

    /// The note an item was written from, if it still exists.
    pub fn item_note(&self, item: ItemId) -> Result<Option<NoteId>> {
        use rusqlite::OptionalExtension;
        Ok(self
            .conn()
            .query_row("SELECT note_id FROM items WHERE id = ?1", [item], |r| {
                r.get::<_, Option<i64>>(0)
            })
            .optional()?
            .flatten())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::format::parse_deck;
    use crate::model::DeckDraft;
    use crate::store::Source;

    fn store_with_deck() -> (Store, DeckId) {
        let mut s = Store::open_in_memory().unwrap();
        let d = s
            .import_deck(&DeckDraft {
                name: "D".into(),
                ..Default::default()
            })
            .unwrap();
        (s, d)
    }

    fn chunks(n: usize) -> Vec<String> {
        (0..n).map(|i| format!("chunk {i}")).collect()
    }

    #[test]
    fn a_note_is_stored_listed_and_deleted() {
        let (mut s, d) = store_with_deck();
        let id = s.add_note(d, "a.md", "hello world", &chunks(2)).unwrap();
        let list = s.notes(d).unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(
            (list[0].filename.as_str(), list[0].chars, list[0].chunks),
            ("a.md", 11, 2)
        );
        assert_eq!(s.note_text(id).unwrap().as_deref(), Some("hello world"));
        s.delete_note(id).unwrap();
        assert!(s.notes(d).unwrap().is_empty());
        assert!(
            s.sample_chunks(d, 5).unwrap().is_empty(),
            "chunks go with the note"
        );
    }

    #[test]
    fn re_adding_a_file_replaces_the_old_copy() {
        let (mut s, d) = store_with_deck();
        s.add_note(d, "a.md", "old", &chunks(3)).unwrap();
        let new = s.add_note(d, "a.md", "newer text", &chunks(1)).unwrap();
        let list = s.notes(d).unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].id, new);
        assert_eq!(list[0].chunks, 1);
    }

    #[test]
    fn sampling_prefers_the_least_used_chunks() {
        let (mut s, d) = store_with_deck();
        s.add_note(d, "a.md", "x", &chunks(6)).unwrap();
        let first: Vec<_> = s
            .sample_chunks(d, 3)
            .unwrap()
            .into_iter()
            .map(|c| c.text)
            .collect();
        let second: Vec<_> = s
            .sample_chunks(d, 3)
            .unwrap()
            .into_iter()
            .map(|c| c.text)
            .collect();
        assert!(
            first.iter().all(|c| !second.contains(c)),
            "the second sample covers what the first did not: {first:?} {second:?}"
        );
        assert_eq!(
            s.sample_chunks(d, 100).unwrap().len(),
            6,
            "never more than exist"
        );
    }

    #[test]
    fn deleting_a_note_keeps_its_items_and_clears_the_link() {
        let (mut s, d) = store_with_deck();
        let note = s.add_note(d, "a.md", "x", &chunks(1)).unwrap();
        let item = parse_deck("Q: q?\nA: a\n").unwrap().items.remove(0);
        let id = s.add_item(d, &item, Source::Ai).unwrap();
        s.link_item_to_note(id, Some(note)).unwrap();
        assert_eq!(s.item_note(id).unwrap(), Some(note));
        s.delete_note(note).unwrap();
        assert!(s.item(id).unwrap().is_some());
        assert_eq!(s.item_note(id).unwrap(), None);
    }

    #[test]
    fn deleting_a_deck_removes_its_notes() {
        let (mut s, d) = store_with_deck();
        s.add_note(d, "a.md", "x", &chunks(1)).unwrap();
        s.delete_deck(d).unwrap();
        let n: i64 = s
            .conn()
            .query_row("SELECT COUNT(*) FROM chunks", [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 0);
    }
}
