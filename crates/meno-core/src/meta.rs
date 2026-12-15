//! What is known about a question beyond its text: which fact it tests, whether
//! the learner called it unclear, and per-deck choices.
//!
//! A *fact* is identified by the first question written about it; a *variant* is
//! a later question about the same fact in other words (see ADR 0014). Questions
//! with no fact are their own.

use std::collections::HashMap;

use rusqlite::{params, OptionalExtension};

use crate::model::ItemDraft;
use crate::store::{DeckId, Item, ItemId, Result, Store};

/// Questions at least this alike (trigram overlap) are taken to test one fact.
pub const SAME_FACT: f64 = 0.28;

/// The tag that says a question may be asked word for word again.
pub const EXACT: &str = "repeat:exactly";
/// The tag that says a question must be reworded each time.
pub const REWORD: &str = "repeat:reworded";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ItemMeta {
    /// The question that began the fact this one tests (itself if it began it).
    pub fact: ItemId,
    pub unclear: bool,
}

impl Store {
    /// The fact and unclear mark of every question in a deck.
    pub fn metas(&self, deck: DeckId) -> Result<HashMap<ItemId, ItemMeta>> {
        let mut stmt = self
            .conn()
            .prepare("SELECT id, fact_id, unclear FROM items WHERE deck_id = ?1")?;
        let rows = stmt.query_map([deck], |r| {
            let id: ItemId = r.get(0)?;
            let fact: Option<ItemId> = r.get(1)?;
            let unclear: i64 = r.get(2)?;
            Ok((
                id,
                ItemMeta {
                    fact: fact.unwrap_or(id),
                    unclear: unclear != 0,
                },
            ))
        })?;
        rows.collect::<std::result::Result<_, _>>()
            .map_err(Into::into)
    }

    pub fn set_fact(&self, item: ItemId, fact: ItemId) -> Result<()> {
        self.conn().execute(
            "UPDATE items SET fact_id = ?1 WHERE id = ?2",
            params![fact, item],
        )?;
        Ok(())
    }

    pub fn set_unclear(&self, item: ItemId, unclear: bool) -> Result<()> {
        self.conn().execute(
            "UPDATE items SET unclear = ?1 WHERE id = ?2",
            params![unclear as i64, item],
        )?;
        Ok(())
    }

    /// Link newly written questions to the facts of the questions they most
    /// resemble, so a variant is known for what it is. `others` are the deck's
    /// questions that were there before; a new question like none of them
    /// starts a fact of its own.
    pub fn link_variants(
        &self,
        new: &[Item],
        others: &[Item],
        metas: &HashMap<ItemId, ItemMeta>,
    ) -> Result<()> {
        for item in new {
            let best = others
                .iter()
                .filter(|o| o.id != item.id)
                .map(|o| (o, crate::generate::similarity(&item.draft, &o.draft)))
                .filter(|(_, s)| *s >= SAME_FACT)
                .max_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal));
            if let Some((o, _)) = best {
                let fact = metas.get(&o.id).map_or(o.id, |m| m.fact);
                self.set_fact(item.id, fact)?;
            }
        }
        Ok(())
    }

    /// Whether this deck writes new questions as you study: `None` follows the
    /// global setting.
    pub fn deck_generates(&self, deck: DeckId) -> Result<Option<bool>> {
        let v: Option<Option<i64>> = self
            .conn()
            .query_row("SELECT generate FROM decks WHERE id = ?1", [deck], |r| {
                r.get(0)
            })
            .optional()?;
        Ok(v.flatten().map(|n| n != 0))
    }

    pub fn set_deck_generates(&self, deck: DeckId, on: Option<bool>) -> Result<()> {
        self.conn().execute(
            "UPDATE decks SET generate = ?1 WHERE id = ?2",
            params![on.map(|b| b as i64), deck],
        )?;
        Ok(())
    }
}

/// Whether the learner (or the model, when it wrote the question) said how it
/// may be repeated: `Some(true)` exactly, `Some(false)` reworded.
pub fn repeat_choice(draft: &ItemDraft) -> Option<bool> {
    if draft.tags.iter().any(|t| t == REWORD) {
        Some(false)
    } else if draft.tags.iter().any(|t| t == EXACT) {
        Some(true)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::format::parse_deck;
    use crate::store::Source;

    #[test]
    fn a_new_question_like_an_old_one_joins_its_fact() {
        let mut s = Store::open_in_memory().unwrap();
        let d = s
            .import_deck(
                &parse_deck(
                    "# Deck: D\n\nQ: Which organelle makes ATP in the cell?\nA: Mitochondria\n\nQ: Who wrote Hamlet?\nA: Shakespeare\n",
                )
                .unwrap(),
            )
            .unwrap();
        let before = s.items(d).unwrap();
        let var = ItemDraft {
            prompt: "Which organelle in the cell makes the ATP?".into(),
            kind: crate::model::Kind::Short {
                answers: vec!["Mitochondria".into()],
            },
            explanation: None,
            tags: vec![],
        };
        let other = ItemDraft {
            prompt: "What is the boiling point of water?".into(),
            kind: crate::model::Kind::Short {
                answers: vec!["100".into()],
            },
            explanation: None,
            tags: vec![],
        };
        let v = s.add_item(d, &var, Source::Ai).unwrap();
        let o = s.add_item(d, &other, Source::Ai).unwrap();
        let new = s.items_by_ids(&[v, o]).unwrap();
        let metas = s.metas(d).unwrap();
        s.link_variants(&new, &before, &metas).unwrap();
        let metas = s.metas(d).unwrap();
        assert_eq!(metas[&v].fact, before[0].id);
        assert_eq!(metas[&o].fact, o, "a different fact stands alone");
    }

    #[test]
    fn unclear_and_the_deck_switch_are_kept() {
        let mut s = Store::open_in_memory().unwrap();
        let d = s
            .import_deck(&parse_deck("# Deck: D\n\nQ: q?\nA: a\n").unwrap())
            .unwrap();
        let id = s.items(d).unwrap()[0].id;
        assert!(!s.metas(d).unwrap()[&id].unclear);
        s.set_unclear(id, true).unwrap();
        assert!(s.metas(d).unwrap()[&id].unclear);
        assert_eq!(s.deck_generates(d).unwrap(), None);
        s.set_deck_generates(d, Some(false)).unwrap();
        assert_eq!(s.deck_generates(d).unwrap(), Some(false));
        s.set_deck_generates(d, None).unwrap();
        assert_eq!(s.deck_generates(d).unwrap(), None);
    }

    #[test]
    fn the_editor_tags_decide_how_a_question_repeats() {
        let mut d = ItemDraft {
            prompt: "p".into(),
            kind: crate::model::Kind::Cloze,
            explanation: None,
            tags: vec![],
        };
        assert_eq!(repeat_choice(&d), None);
        d.tags = vec![EXACT.into()];
        assert_eq!(repeat_choice(&d), Some(true));
        d.tags = vec![REWORD.into()];
        assert_eq!(repeat_choice(&d), Some(false));
    }
}
