//! Mastery: how well the learner knows each concept of a deck.
//!
//! A concept is a topic of the notes, named by the model when it writes
//! questions (`concept:Name` in an item's tags; a question that combines two
//! concepts has two). Each answer moves the mastery of every concept the
//! question is tagged with. Questions are not equal: an answer to a question
//! the learner has seen before proves little (it may be recognition), a
//! multiple-choice question can be guessed, and a question that combines
//! concepts or asks why proves more.

use chrono::{DateTime, TimeZone, Utc};
use rusqlite::{params, OptionalExtension};

use crate::model::{ItemDraft, Kind};
use crate::policy::{confidence, Signals};
use crate::store::{DeckId, Result, Store};

/// The tag prefix that puts a question under a concept.
pub const TAG: &str = "concept:";
/// Mastery halves in this many days without a correct answer.
pub const HALF_LIFE_DAYS: f64 = 60.0;

/// The concepts a question is under, in order.
pub fn concepts_of(draft: &ItemDraft) -> Vec<String> {
    draft
        .tags
        .iter()
        .filter_map(|t| t.strip_prefix(TAG))
        .map(|c| c.trim().to_string())
        .filter(|c| !c.is_empty())
        .collect()
}

/// How much one answer to this question counts, from about 0.2 to 1.5.
pub fn weight(draft: &ItemDraft, seen_before: bool) -> f64 {
    let mut w = match draft.kind {
        Kind::Cloze => 0.8,
        Kind::Short { .. } => 1.0,
        Kind::Choice { .. } => 0.5,
    };
    if !crate::endless::is_rote(draft) {
        w *= 1.3;
    }
    if concepts_of(draft).len() > 1 {
        w *= 1.2;
    }
    if seen_before {
        w *= 0.25;
    }
    w
}

/// The new mastery after one answer. Mastery stays between 0 and 1.
pub fn updated(mastery: f64, correct: bool, w: f64, s: &Signals) -> f64 {
    if s.unclear {
        return mastery; // the question's fault, not the learner's
    }
    const STEP: f64 = 0.25;
    let c = confidence(correct, s);
    let next = if correct {
        mastery + STEP * w * c * (1.0 - mastery)
    } else {
        let harder = if s.gave_up { 1.4 } else { 1.0 };
        mastery - STEP * w.max(0.5) * harder * mastery
    };
    next.clamp(0.0, 1.0)
}

/// Mastery as it is now: it fades when a concept has not been practised.
pub fn faded(mastery: f64, last: DateTime<Utc>, now: DateTime<Utc>) -> f64 {
    let days = (now - last).num_seconds().max(0) as f64 / 86_400.0;
    mastery * 0.5f64.powf(days / HALF_LIFE_DAYS)
}

/// How one answer moved one concept: shown on the feedback screen.
#[derive(Debug, Clone, PartialEq)]
pub struct MasteryChange {
    pub name: String,
    pub before: f64,
    pub after: f64,
}

/// One concept's standing.
#[derive(Debug, Clone, PartialEq)]
pub struct ConceptMastery {
    pub name: String,
    /// 0 to 1, after fading.
    pub mastery: f64,
    /// Answers that counted towards it.
    pub evidence: u32,
}

/// Overall mastery of a deck: the mean of its concepts, 0 when there are none.
pub fn overall(concepts: &[ConceptMastery]) -> f64 {
    if concepts.is_empty() {
        return 0.0;
    }
    concepts.iter().map(|c| c.mastery).sum::<f64>() / concepts.len() as f64
}

fn from_ts(n: i64) -> DateTime<Utc> {
    Utc.timestamp_opt(n, 0).single().unwrap_or_default()
}

impl Store {
    /// What one answer would do to each concept of `draft`: `(name, before, after)`.
    /// Nothing is written; the answer is recorded later and moves the same way.
    pub fn mastery_change(
        &self,
        deck: DeckId,
        draft: &ItemDraft,
        correct: bool,
        seen_before: bool,
        s: &Signals,
        now: DateTime<Utc>,
    ) -> Result<Vec<MasteryChange>> {
        let w = weight(draft, seen_before);
        let mut out = Vec::new();
        for name in concepts_of(draft) {
            let (before, _) = self.concept_now(deck, &name, now)?;
            out.push(MasteryChange {
                after: updated(before, correct, w, s),
                name,
                before,
            });
        }
        Ok(out)
    }

    /// A concept's mastery now (after fading) and how many answers back it.
    fn concept_now(&self, deck: DeckId, name: &str, now: DateTime<Utc>) -> Result<(f64, i64)> {
        let row: Option<(f64, i64, i64)> = self
            .conn()
            .query_row(
                "SELECT mastery, evidence, updated_at FROM concept_state WHERE deck_id = ?1 AND name = ?2",
                params![deck, name],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()?;
        Ok(match row {
            Some((m, n, at)) => (faded(m, from_ts(at), now), n),
            None => (0.0, 0),
        })
    }

    /// Move the mastery of each concept of `draft` after an answer.
    pub fn apply_to_mastery(
        &self,
        deck: DeckId,
        draft: &ItemDraft,
        correct: bool,
        seen_before: bool,
        s: &Signals,
        now: DateTime<Utc>,
    ) -> Result<()> {
        let w = weight(draft, seen_before);
        for name in concepts_of(draft) {
            let row: Option<(f64, i64, i64)> = self
                .conn()
                .query_row(
                    "SELECT mastery, evidence, updated_at FROM concept_state WHERE deck_id = ?1 AND name = ?2",
                    params![deck, name],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )
                .optional()?;
            let (m, n) = match row {
                Some((m, n, at)) => (faded(m, from_ts(at), now), n),
                None => (0.0, 0),
            };
            let m = updated(m, correct, w, s);
            self.conn().execute(
                "INSERT INTO concept_state (deck_id, name, mastery, evidence, updated_at) VALUES (?1,?2,?3,?4,?5)
                 ON CONFLICT(deck_id, name) DO UPDATE SET mastery = ?3, evidence = ?4, updated_at = ?5",
                params![deck, name, m, n + 1, now.timestamp()],
            )?;
        }
        Ok(())
    }

    /// Every concept of the deck, weakest first. A concept the deck's questions
    /// are tagged with but that has no answers yet counts as 0.
    pub fn mastery(&self, deck: DeckId, now: DateTime<Utc>) -> Result<Vec<ConceptMastery>> {
        let mut out: Vec<ConceptMastery> = Vec::new();
        let mut stmt = self.conn().prepare(
            "SELECT name, mastery, evidence, updated_at FROM concept_state WHERE deck_id = ?1",
        )?;
        let rows = stmt.query_map([deck], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, f64>(1)?,
                r.get::<_, i64>(2)?,
                r.get::<_, i64>(3)?,
            ))
        })?;
        for row in rows {
            let (name, m, n, at) = row?;
            out.push(ConceptMastery {
                name,
                mastery: faded(m, from_ts(at), now),
                evidence: n as u32,
            });
        }
        for item in self.items(deck)? {
            for name in concepts_of(&item.draft) {
                if !out.iter().any(|c| c.name == name) {
                    out.push(ConceptMastery {
                        name,
                        mastery: 0.0,
                        evidence: 0,
                    });
                }
            }
        }
        out.sort_by(|a, b| {
            a.mastery
                .partial_cmp(&b.mastery)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then(a.name.cmp(&b.name))
        });
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn draft(prompt: &str, tags: &[&str], kind: Kind) -> ItemDraft {
        ItemDraft {
            prompt: prompt.into(),
            kind,
            explanation: None,
            tags: tags.iter().map(|t| t.to_string()).collect(),
        }
    }

    fn short(prompt: &str, tags: &[&str]) -> ItemDraft {
        draft(
            prompt,
            tags,
            Kind::Short {
                answers: vec!["a".into()],
            },
        )
    }

    #[test]
    fn concepts_come_from_tags() {
        let d = short("q", &["concept:Cells", "x", "concept: Energy "]);
        assert_eq!(concepts_of(&d), vec!["Cells", "Energy"]);
    }

    #[test]
    fn not_every_question_counts_the_same() {
        let rote = short("Capital?", &["concept:A"]);
        let why = short("Why does it float?", &["concept:A"]);
        let combined = short("Why does it float?", &["concept:A", "concept:B"]);
        assert!(weight(&why, false) > weight(&rote, false));
        assert!(weight(&combined, false) > weight(&why, false));
        assert!(
            weight(&rote, true) < weight(&rote, false) / 2.0,
            "a repeat proves little"
        );
    }

    #[test]
    fn correct_answers_raise_mastery_and_wrong_ones_lower_it() {
        let s = Signals::default();
        assert!(updated(0.2, true, 1.0, &s) > 0.2);
        assert!(updated(0.8, false, 1.0, &s) < 0.8);
        let idk = Signals { gave_up: true, ..s };
        assert!(updated(0.8, false, 1.0, &idk) < updated(0.8, false, 1.0, &s));
        let unclear = Signals { unclear: true, ..s };
        assert_eq!(updated(0.8, false, 1.0, &unclear), 0.8);
        let fast = Signals {
            answer_ms: Some(2_000),
            ..s
        };
        let slow = Signals {
            answer_ms: Some(60_000),
            ..s
        };
        assert!(updated(0.2, true, 1.0, &fast) > updated(0.2, true, 1.0, &slow));
    }

    #[test]
    fn mastery_converges_up_with_new_variants_and_barely_moves_on_repeats() {
        let s = Signals::default();
        let d = short("Why?", &["concept:A"]);
        let mut fresh = 0.0;
        let mut repeat = 0.0;
        for _ in 0..8 {
            fresh = updated(fresh, true, weight(&d, false), &s);
            repeat = updated(repeat, true, weight(&d, true), &s);
        }
        assert!(fresh > 0.8, "{fresh}");
        assert!(repeat < fresh / 2.0, "{repeat} vs {fresh}");
    }

    #[test]
    fn mastery_fades_without_practice() {
        let now = Utc::now();
        let later = now + chrono::Duration::days(60);
        assert!((faded(0.8, now, later) - 0.4).abs() < 0.01);
        assert_eq!(faded(0.8, now, now), 0.8);
    }

    #[test]
    fn the_store_keeps_concept_mastery_weakest_first() {
        let mut s = Store::open_in_memory().unwrap();
        let deck = s.import_deck(&Default::default()).unwrap();
        let now = Utc::now();
        let a = short("Why a?", &["concept:Alpha"]);
        let b = short("Why b?", &["concept:Beta"]);
        s.add_item(deck, &b, crate::store::Source::Ai).unwrap();
        let sig = Signals::default();
        for _ in 0..3 {
            s.apply_to_mastery(deck, &a, true, false, &sig, now)
                .unwrap();
        }
        s.apply_to_mastery(deck, &b, false, false, &sig, now)
            .unwrap();
        let m = s.mastery(deck, now).unwrap();
        assert_eq!(
            m.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(),
            ["Beta", "Alpha"]
        );
        assert!(m[1].mastery > m[0].mastery);
        assert_eq!(m[1].evidence, 3);
        assert!(overall(&m) > 0.0);
    }

    #[test]
    fn a_preview_shows_the_move_and_writes_nothing() {
        let mut s = Store::open_in_memory().unwrap();
        let deck = s.import_deck(&Default::default()).unwrap();
        let now = Utc::now();
        let a = short("Why a?", &["concept:Alpha"]);
        let sig = Signals::default();
        let up = s.mastery_change(deck, &a, true, false, &sig, now).unwrap();
        assert_eq!(up.len(), 1);
        assert_eq!(up[0].before, 0.0);
        assert!(up[0].after > 0.0);
        assert!(
            s.mastery(deck, now).unwrap().is_empty(),
            "nothing was recorded"
        );
        s.apply_to_mastery(deck, &a, true, false, &sig, now)
            .unwrap();
        let down = s.mastery_change(deck, &a, false, false, &sig, now).unwrap();
        assert!(down[0].after < down[0].before);
    }
}
