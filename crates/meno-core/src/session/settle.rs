//! Settling a finished generation job: storing what the model wrote and
//! deciding what to tell the person. Both front-ends call this, so the rule
//! that a rebuild never loses questions until new ones are stored lives here.

use crate::generate::Report;
use crate::notes::NoteId;
use crate::store::{DeckId, Item, ItemId, Source, Store};

/// What a finished generation job brought back.
#[derive(Debug)]
pub struct Generation {
    pub deck: DeckId,
    pub deck_name: String,
    pub report: Result<Report, String>,
    /// The note each accepted question was written from, in the same order.
    pub notes: Vec<Option<NoteId>>,
    /// The questions this replaces (a rebuild); empty for plain generation.
    pub replacing: Vec<ItemId>,
    /// Categories proposed for a deck that had none, to be saved with the questions.
    pub categories: Vec<String>,
    /// Set when the job reports group by group: how far it has got.
    pub progress: Option<Progress>,
}

/// How far a job that reports group by group has got.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Progress {
    /// Questions written so far, this group included.
    pub written: usize,
    /// Questions asked for in all.
    pub wanted: usize,
    /// Groups the model was too slow to write.
    pub failed_groups: usize,
    /// This is the closing report: nothing more is coming.
    pub last: bool,
}

/// What happened, and who needs to hear about it.
#[derive(Debug, PartialEq, Eq)]
pub enum Delivery {
    /// Stored; the study session that asked wants these questions.
    ForRun(Vec<Item>),
    /// Nothing written; the study session that asked should carry on without.
    RunFailed(String),
    /// Stored (or not) with no session waiting: say this on the deck screen.
    Told { message: String, error: bool },
}

pub struct Settled {
    pub outcome: Delivery,
    /// Why some question could not be saved, as the sentence to show. The
    /// person is told once.
    pub save_failed: Option<String>,
}

/// Apply `done` to the store. `live` is whether the study session that asked
/// is still on screen (it is handed the questions instead of a message).
pub fn settle(store: &mut Store, done: Generation, live: bool) -> Settled {
    let Generation {
        deck,
        deck_name,
        report,
        notes,
        replacing,
        categories,
        progress,
    } = done;
    let rebuilding = !replacing.is_empty();
    let report = match report {
        Ok(r) => r,
        Err(e) if live => return told(Delivery::RunFailed(e), None),
        Err(e) => {
            let message = if rebuilding {
                format!("Couldn't write new questions, so your deck is unchanged. {e}")
            } else {
                format!("Couldn't write questions: {e}")
            };
            return told(
                Delivery::Told {
                    message,
                    error: true,
                },
                None,
            );
        }
    };
    if !live && rebuilding && report.accepted.is_empty() {
        // Nothing to replace them with: keep what the deck has.
        let message = "Couldn't write new questions, so your deck is unchanged".to_string();
        return told(
            Delivery::Told {
                message,
                error: true,
            },
            None,
        );
    }
    if !categories.is_empty() {
        let _ = store.add_categories(deck, &categories);
        let _ = store.set_categories_stale(deck, false);
    }
    let (added, save_failed) = insert(store, deck, &report.accepted, &notes);
    if live {
        return Settled {
            outcome: Delivery::ForRun(added),
            save_failed,
        };
    }
    if let Some(p) = progress {
        let (message, error) = if !p.last {
            (
                format!(
                    "Wrote {} of {} questions for \"{deck_name}\" so far…",
                    p.written, p.wanted
                ),
                false,
            )
        } else if p.failed_groups > 0 && p.written < p.wanted {
            (
                format!(
                    "Added {} of {} questions to \"{deck_name}\": the model was too slow for the rest. Write more to try again",
                    p.written, p.wanted
                ),
                true,
            )
        } else {
            (
                format!("Added {} questions to \"{deck_name}\"", p.written),
                false,
            )
        };
        return Settled {
            outcome: Delivery::Told {
                message,
                error: error || save_failed.is_some(),
            },
            save_failed,
        };
    }
    let message = if rebuilding && (save_failed.is_some() || added.is_empty()) {
        // The new questions did not all reach the disk. The old ones are the only
        // complete copy, so they stay; the deck may briefly hold both.
        format!(
            "Couldn't save all the new questions, so the old ones were kept in \"{deck_name}\" ({} new ones were saved)",
            added.len()
        )
    } else if rebuilding {
        // The new ones are stored first, so a failure here loses nothing.
        let removed = store.delete_items(&replacing).unwrap_or(0);
        format!(
            "Rebuilt \"{deck_name}\": {removed} questions replaced with {} new ones",
            added.len()
        )
    } else {
        format!("Added {} questions to \"{deck_name}\"", added.len())
    };
    Settled {
        outcome: Delivery::Told {
            message,
            error: save_failed.is_some(),
        },
        save_failed,
    }
}

fn told(outcome: Delivery, save_failed: Option<String>) -> Settled {
    Settled {
        outcome,
        save_failed,
    }
}

/// Save accepted questions into the deck, linked to their notes. Returns the
/// stored items and why any could not be saved.
fn insert(
    store: &mut Store,
    deck: DeckId,
    accepted: &[crate::model::ItemDraft],
    notes: &[Option<NoteId>],
) -> (Vec<Item>, Option<String>) {
    let mut added = Vec::new();
    let mut failed = None;
    let before = store.items(deck).unwrap_or_default();
    let metas = store.metas(deck).unwrap_or_default();
    for (i, draft) in accepted.iter().enumerate() {
        let note = notes.get(i).copied().flatten();
        let stored = store.add_item(deck, draft, Source::Ai).and_then(|id| {
            store.link_item_to_note(id, note)?;
            store.item(id)
        });
        match stored {
            Ok(Some(item)) => added.push(item),
            Ok(None) => {}
            Err(e) => failed = failed.or_else(|| Some(crate::friendly::save_problem(&e))),
        }
    }
    // Note which fact each new question tests, so variants are known as such.
    let _ = store.link_variants(&added, &before, &metas);
    (added, failed)
}

/// An unclear question came back reworded: save it in place (its study history
/// stays, since the answer is the same) and clear the unclear mark. When the
/// model could not reword it the mark stays, so the question is not asked again
/// until the learner looks at it.
pub fn apply_reword(
    store: &mut Store,
    item: crate::store::ItemId,
    draft: Result<crate::model::ItemDraft, String>,
) -> Result<Option<crate::model::ItemDraft>, String> {
    let draft = draft?;
    store.update_item(item, &draft).map_err(|e| e.to_string())?;
    store.set_unclear(item, false).map_err(|e| e.to_string())?;
    Ok(Some(draft))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::format::parse_deck;

    fn store() -> (Store, DeckId) {
        let mut s = Store::open_in_memory().unwrap();
        let d = s
            .import_deck(&parse_deck("# Deck: D\n\nQ: old?\nA: a\n\nQ: kept?\nA: b\n").unwrap())
            .unwrap();
        (s, d)
    }

    fn report(n: usize) -> Report {
        let text: String = (0..n).map(|i| format!("Q: new{i}?\nA: x{i}\n\n")).collect();
        Report {
            accepted: parse_deck(&text).unwrap().items,
            rejected: vec![],
            malformed: 0,
        }
    }

    fn done(deck: DeckId, report: Result<Report, String>, replacing: Vec<ItemId>) -> Generation {
        Generation {
            deck,
            deck_name: "D".into(),
            report,
            notes: vec![],
            replacing,
            categories: Vec::new(),
            progress: None,
        }
    }

    #[test]
    fn plain_generation_adds_and_says_how_many() {
        let (mut s, d) = store();
        let r = settle(&mut s, done(d, Ok(report(2)), vec![]), false);
        assert_eq!(
            r.outcome,
            Delivery::Told {
                message: "Added 2 questions to \"D\"".into(),
                error: false
            }
        );
        assert_eq!(s.items(d).unwrap().len(), 4);
    }

    #[test]
    fn a_rebuild_stores_new_questions_first_then_removes_the_old_ones() {
        let (mut s, d) = store();
        let old: Vec<ItemId> = s.items(d).unwrap().iter().map(|i| i.id).collect();
        let r = settle(&mut s, done(d, Ok(report(1)), old), false);
        assert!(matches!(r.outcome, Delivery::Told { error: false, .. }));
        let prompts: Vec<String> = s
            .items(d)
            .unwrap()
            .into_iter()
            .map(|i| i.draft.prompt)
            .collect();
        assert_eq!(prompts, ["new0?"]);
    }

    #[test]
    fn a_rebuild_that_writes_nothing_changes_nothing() {
        let (mut s, d) = store();
        let old: Vec<ItemId> = s.items(d).unwrap().iter().map(|i| i.id).collect();
        let r = settle(&mut s, done(d, Ok(report(0)), old.clone()), false);
        assert!(matches!(r.outcome, Delivery::Told { error: true, .. }));
        assert_eq!(s.items(d).unwrap().len(), 2);
        let r = settle(&mut s, done(d, Err("down".into()), old), false);
        assert!(matches!(r.outcome, Delivery::Told { error: true, .. }));
        assert_eq!(s.items(d).unwrap().len(), 2);
    }

    #[test]
    fn a_waiting_session_gets_the_questions_or_the_failure() {
        let (mut s, d) = store();
        let r = settle(&mut s, done(d, Ok(report(1)), vec![]), true);
        assert!(matches!(&r.outcome, Delivery::ForRun(items) if items.len() == 1));
        let r = settle(&mut s, done(d, Err("down".into()), vec![]), true);
        assert_eq!(r.outcome, Delivery::RunFailed("down".into()));
    }
}
