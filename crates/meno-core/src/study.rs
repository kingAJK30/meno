//! Study sessions: recording reviews (endless sessions and flashcards share one memory
//! state per item, see ADR 0004) and building queues of items to study.

use chrono::{DateTime, TimeZone, Utc};
use rusqlite::{params, OptionalExtension};

use crate::schedule::{interleave, MemoryState, Rating, Scheduler};
use crate::store::{DeckId, Item, ItemId, Result, Store};

pub type SessionId = i64;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Flashcard,
    /// An open-ended session: see `endless`.
    Endless,
}

impl Mode {
    fn as_str(self) -> &'static str {
        match self {
            Mode::Flashcard => "flashcard",
            Mode::Endless => "endless",
        }
    }
}

/// One recall attempt to record.
#[derive(Debug, Clone)]
pub struct ReviewInput {
    pub item: ItemId,
    pub session: Option<SessionId>,
    pub mode: Mode,
    pub rating: Rating,
    pub correct: bool,
    pub answer: Option<String>,
    /// How the answer went: timing, whether the explanation was read, and so on.
    pub signals: crate::policy::Signals,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionSummary {
    pub total: usize,
    pub correct: usize,
}

/// Options for [`Store::study_queue`].
#[derive(Debug, Clone)]
pub struct QueueOptions {
    /// Maximum never-seen items to introduce per deck.
    pub new_per_deck: usize,
    /// Mix decks round-robin instead of one deck after another.
    pub interleave: bool,
}

impl Default for QueueOptions {
    fn default() -> Self {
        Self {
            new_per_deck: 10,
            interleave: true,
        }
    }
}

fn ts(t: DateTime<Utc>) -> i64 {
    t.timestamp()
}

fn from_ts(n: i64) -> DateTime<Utc> {
    Utc.timestamp_opt(n, 0).single().unwrap_or_default()
}

impl Store {
    pub fn memory_state(&self, item: ItemId) -> Result<Option<MemoryState>> {
        Ok(self
            .conn()
            .query_row(
                "SELECT due, stability, difficulty, elapsed_days, scheduled_days, reps, lapses, phase, last_review FROM memory_state WHERE item_id = ?1",
                [item],
                |r| {
                    Ok(MemoryState {
                        due: from_ts(r.get(0)?),
                        stability: r.get(1)?,
                        difficulty: r.get(2)?,
                        elapsed_days: r.get(3)?,
                        scheduled_days: r.get(4)?,
                        reps: r.get(5)?,
                        lapses: r.get(6)?,
                        phase: r.get(7)?,
                        last_review: from_ts(r.get(8)?),
                    })
                },
            )
            .optional()?)
    }

    /// Record a review and advance the item's memory state, atomically.
    pub fn record_review(
        &mut self,
        input: &ReviewInput,
        scheduler: &Scheduler,
        now: DateTime<Utc>,
    ) -> Result<MemoryState> {
        let prev = self.memory_state(input.item)?;
        let next = scheduler.review(prev.as_ref(), input.rating, now);
        let tx = self.conn().unchecked_transaction()?;
        tx.execute(
            "INSERT INTO memory_state (item_id, due, stability, difficulty, elapsed_days, scheduled_days, reps, lapses, phase, last_review)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
             ON CONFLICT(item_id) DO UPDATE SET due=?2, stability=?3, difficulty=?4, elapsed_days=?5, scheduled_days=?6,
                 reps=?7, lapses=?8, phase=?9, last_review=?10",
            params![
                input.item,
                ts(next.due),
                next.stability,
                next.difficulty,
                next.elapsed_days,
                next.scheduled_days,
                next.reps,
                next.lapses,
                next.phase,
                ts(next.last_review)
            ],
        )?;
        tx.execute(
            "INSERT INTO reviews (item_id, session_id, mode, rating, correct, answer, confidence, reviewed_at, answer_ms, feedback_ms, viewed_why, followup)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12)",
            params![
                input.item,
                input.session,
                input.mode.as_str(),
                input.rating as i64,
                input.correct,
                input.answer,
                // The column is kept for history; nothing records it now.
                Option::<i64>::None,
                ts(now),
                input.signals.answer_ms.map(|n| n as i64),
                input.signals.feedback_ms.map(|n| n as i64),
                input.signals.viewed_why,
                input.signals.followup
            ],
        )?;
        tx.commit()?;
        // Mastery is a view over the answers; failing to update it must not lose one.
        if let Ok(Some(item)) = self.item(input.item) {
            let _ = self.apply_to_mastery(
                item.deck_id,
                &item.draft,
                input.correct,
                prev.is_some(),
                &input.signals,
                now,
            );
        }
        Ok(next)
    }

    /// Items to study now: due items (oldest first), then new items, per deck.
    pub fn study_queue(
        &self,
        decks: &[DeckId],
        now: DateTime<Utc>,
        opts: &QueueOptions,
    ) -> Result<Vec<Item>> {
        let mut groups = Vec::new();
        for &deck in decks {
            let mut items = self.query_items(
                "JOIN memory_state m ON m.item_id = i.id
                 WHERE i.deck_id = ?1 AND m.due <= ?2 ORDER BY m.due, i.id",
                params![deck, ts(now)],
            )?;
            items.extend(self.query_items(
                "WHERE i.deck_id = ?1
                 AND NOT EXISTS (SELECT 1 FROM memory_state m WHERE m.item_id = i.id)
                 ORDER BY i.position, i.id LIMIT ?2",
                params![deck, opts.new_per_deck as i64],
            )?);
            groups.push(items);
        }
        Ok(if opts.interleave {
            interleave(groups)
        } else {
            groups.into_iter().flatten().collect()
        })
    }

    pub fn start_session(
        &mut self,
        mode: Mode,
        decks: &[DeckId],
        now: DateTime<Utc>,
    ) -> Result<SessionId> {
        self.conn().execute(
            "INSERT INTO sessions (mode, deck_ids, started_at) VALUES (?1, ?2, ?3)",
            params![mode.as_str(), serde_json::to_string(decks)?, ts(now)],
        )?;
        Ok(self.conn().last_insert_rowid())
    }

    pub fn finish_session(&mut self, id: SessionId, now: DateTime<Utc>) -> Result<SessionSummary> {
        self.conn().execute(
            "UPDATE sessions SET finished_at = ?1 WHERE id = ?2",
            params![ts(now), id],
        )?;
        self.session_summary(id)
    }

    pub fn session_summary(&self, id: SessionId) -> Result<SessionSummary> {
        let (total, correct): (i64, Option<i64>) = self.conn().query_row(
            "SELECT COUNT(*), SUM(correct) FROM reviews WHERE session_id = ?1",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        Ok(SessionSummary {
            total: total as usize,
            correct: correct.unwrap_or(0) as usize,
        })
    }

    /// Items answered wrongly in a session, each once, in the order first missed.
    pub fn missed_items(&self, session: SessionId) -> Result<Vec<Item>> {
        self.query_items(
            "JOIN (SELECT item_id, MIN(id) AS first_miss FROM reviews
                   WHERE session_id = ?1 AND correct = 0 GROUP BY item_id) r ON r.item_id = i.id
             ORDER BY r.first_miss",
            [session],
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::format::parse_deck;
    use chrono::Duration;

    fn setup() -> (Store, DeckId, Vec<Item>) {
        let mut s = Store::open_in_memory().unwrap();
        let d = s
            .import_deck(
                &parse_deck(
                    "# Deck: A\nTags: bio\n\nQ: 1?\nA: 1\nTags: x\n\nQ: 2?\nA: 2\n\nQ: 3?\nA: 3\n",
                )
                .unwrap(),
            )
            .unwrap();
        let items = s.items(d).unwrap();
        (s, d, items)
    }

    fn input(
        item: ItemId,
        session: Option<SessionId>,
        mode: Mode,
        rating: Rating,
        correct: bool,
    ) -> ReviewInput {
        ReviewInput {
            item,
            session,
            mode,
            rating,
            correct,
            answer: Some("x".into()),
            signals: Default::default(),
        }
    }

    #[test]
    fn reviewing_removes_an_item_from_the_queue_until_due() {
        let (mut s, d, items) = setup();
        let now = Utc::now();
        let sched = Scheduler::default();
        let opts = QueueOptions::default();
        assert_eq!(s.study_queue(&[d], now, &opts).unwrap().len(), 3);
        let st = s
            .record_review(
                &input(items[0].id, None, Mode::Flashcard, Rating::Good, true),
                &sched,
                now,
            )
            .unwrap();
        assert_eq!(s.study_queue(&[d], now, &opts).unwrap().len(), 2);
        let later = st.due + Duration::seconds(1);
        let q = s.study_queue(&[d], later, &opts).unwrap();
        assert_eq!(q.len(), 3);
        assert_eq!(q[0].id, items[0].id, "due items come before new ones");
    }

    #[test]
    fn endless_and_flashcards_share_one_memory_state() {
        let (mut s, _, items) = setup();
        let sched = Scheduler::default();
        let now = Utc::now();
        s.record_review(
            &input(items[0].id, None, Mode::Endless, Rating::Good, true),
            &sched,
            now,
        )
        .unwrap();
        let st = s
            .record_review(
                &input(items[0].id, None, Mode::Flashcard, Rating::Good, true),
                &sched,
                now + Duration::days(1),
            )
            .unwrap();
        assert_eq!(st.reps, 2);
        assert_eq!(s.memory_state(items[0].id).unwrap().unwrap().reps, 2);
    }

    #[test]
    fn new_per_deck_limit_and_deleted_items_are_respected() {
        let (mut s, d, items) = setup();
        s.delete_item(items[1].id).unwrap();
        let q = s
            .study_queue(
                &[d],
                Utc::now(),
                &QueueOptions {
                    new_per_deck: 1,
                    interleave: false,
                },
            )
            .unwrap();
        assert_eq!(q.len(), 1);
        let q = s
            .study_queue(&[d], Utc::now(), &QueueOptions::default())
            .unwrap();
        assert_eq!(
            q.iter().map(|i| i.id).collect::<Vec<_>>(),
            vec![items[0].id, items[2].id]
        );
    }

    #[test]
    fn interleaving_alternates_decks() {
        let (mut s, d1, _) = setup();
        let d2 = s
            .import_deck(&parse_deck("# Deck: B\nQ: b1?\nA: 1\n\nQ: b2?\nA: 2\n").unwrap())
            .unwrap();
        let q = s
            .study_queue(&[d1, d2], Utc::now(), &QueueOptions::default())
            .unwrap();
        let decks: Vec<_> = q.iter().map(|i| i.deck_id).collect();
        assert_eq!(decks, vec![d1, d2, d1, d2, d1]);
    }

    #[test]
    fn session_summary_and_missed_items() {
        let (mut s, d, items) = setup();
        let sched = Scheduler::default();
        let now = Utc::now();
        let sid = s.start_session(Mode::Endless, &[d], now).unwrap();
        s.record_review(
            &input(items[0].id, Some(sid), Mode::Endless, Rating::Good, true),
            &sched,
            now,
        )
        .unwrap();
        s.record_review(
            &input(items[1].id, Some(sid), Mode::Endless, Rating::Again, false),
            &sched,
            now,
        )
        .unwrap();
        let sum = s.finish_session(sid, now).unwrap();
        assert_eq!(
            sum,
            SessionSummary {
                total: 2,
                correct: 1
            }
        );
        let missed = s.missed_items(sid).unwrap();
        assert_eq!(missed.len(), 1);
        assert_eq!(missed[0].id, items[1].id);
    }

    #[test]
    fn deleting_an_item_removes_its_history() {
        let (mut s, _, items) = setup();
        s.record_review(
            &input(items[0].id, None, Mode::Endless, Rating::Good, true),
            &Scheduler::default(),
            Utc::now(),
        )
        .unwrap();
        s.delete_item(items[0].id).unwrap();
        assert!(s.memory_state(items[0].id).unwrap().is_none());
    }
}

/// How much of a deck is waiting for study.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct DeckProgress {
    pub total: usize,
    /// Never studied.
    pub new: usize,
    /// Studied and due now.
    pub due: usize,
}

impl Store {
    pub fn deck_progress(&self, deck: DeckId, now: DateTime<Utc>) -> Result<DeckProgress> {
        let (total, new, due): (i64, i64, i64) = self.conn().query_row(
            "SELECT COUNT(*),
                    COALESCE(SUM(m.item_id IS NULL), 0),
                    COALESCE(SUM(m.item_id IS NOT NULL AND m.due <= ?2), 0)
             FROM items i LEFT JOIN memory_state m ON m.item_id = i.id
             WHERE i.deck_id = ?1",
            params![deck, ts(now)],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )?;
        Ok(DeckProgress {
            total: total as usize,
            new: new as usize,
            due: due as usize,
        })
    }
}

#[cfg(test)]
mod progress_tests {
    use super::*;
    use crate::format::parse_deck;

    #[test]
    fn counts_new_due_and_ignores_deleted() {
        let mut s = Store::open_in_memory().unwrap();
        let d = s
            .import_deck(
                &parse_deck("# Deck: A\n\nQ: 1?\nA: 1\n\nQ: 2?\nA: 2\n\nQ: 3?\nA: 3\n").unwrap(),
            )
            .unwrap();
        let items = s.items(d).unwrap();
        let now = Utc::now();
        assert_eq!(
            s.deck_progress(d, now).unwrap(),
            DeckProgress {
                total: 3,
                new: 3,
                due: 0
            }
        );
        let input = |id| ReviewInput {
            item: id,
            session: None,
            mode: Mode::Flashcard,
            rating: Rating::Again,
            correct: false,
            answer: None,
            signals: Default::default(),
        };
        let st = s
            .record_review(&input(items[0].id), &Scheduler::default(), now)
            .unwrap();
        s.delete_item(items[2].id).unwrap();
        assert_eq!(
            s.deck_progress(d, now).unwrap(),
            DeckProgress {
                total: 2,
                new: 1,
                due: 0
            }
        );
        let later = st.due + chrono::Duration::seconds(1);
        assert_eq!(
            s.deck_progress(d, later).unwrap(),
            DeckProgress {
                total: 2,
                new: 1,
                due: 1
            }
        );
    }
}

impl Store {
    /// Everything a deck can ask in an endless session, best candidates first:
    /// due items, then never-seen items, then the rest shuffled.
    pub fn endless_pool(
        &self,
        decks: &[DeckId],
        now: DateTime<Utc>,
        rng: &mut fastrand::Rng,
    ) -> Result<Vec<Item>> {
        let opts = QueueOptions {
            new_per_deck: i32::MAX as usize,
            interleave: true,
        };
        let mut pool = self.study_queue(decks, now, &opts)?;
        let taken: std::collections::HashSet<ItemId> = pool.iter().map(|i| i.id).collect();
        let mut rest = Vec::new();
        for &d in decks {
            rest.extend(
                self.items(d)?
                    .into_iter()
                    .filter(|i| !taken.contains(&i.id)),
            );
        }
        rng.shuffle(&mut rest);
        pool.extend(rest);
        Ok(pool)
    }
}

#[cfg(test)]
mod endless_pool_tests {
    use super::*;
    use crate::format::parse_deck;

    #[test]
    fn orders_due_then_new_then_the_rest() {
        let mut s = Store::open_in_memory().unwrap();
        let d = s
            .import_deck(
                &parse_deck(
                    "# Deck: A\n\nQ: 1?\nA: 1\n\nQ: 2?\nA: 2\n\nQ: 3?\nA: 3\n\nQ: 4?\nA: 4\n",
                )
                .unwrap(),
            )
            .unwrap();
        let items = s.items(d).unwrap();
        let now = Utc::now();
        let sched = Scheduler::default();
        let rev = |s: &mut Store, id, r| {
            let i = ReviewInput {
                item: id,
                session: None,
                mode: Mode::Flashcard,
                rating: r,
                correct: true,
                answer: None,
                signals: Default::default(),
            };
            s.record_review(&i, &sched, now - chrono::Duration::days(30))
                .unwrap()
        };
        rev(&mut s, items[0].id, Rating::Again); // reviewed long ago and due now
        rev(&mut s, items[1].id, Rating::Easy); // reviewed long ago, easy, so due later... may also be due
        s.delete_item(items[3].id).unwrap();
        let pool = s
            .endless_pool(&[d], now, &mut fastrand::Rng::with_seed(1))
            .unwrap();
        let ids: Vec<_> = pool.iter().map(|i| i.id).collect();
        assert_eq!(
            ids,
            vec![items[0].id, items[1].id, items[2].id],
            "due first (oldest due first), then never-seen"
        );
    }
}

#[cfg(test)]
mod mastery_tests {
    use super::*;
    use crate::model::{ItemDraft, Kind};
    use crate::policy::Signals;
    use crate::store::Source;

    fn tagged(prompt: &str, tag: &str) -> ItemDraft {
        ItemDraft {
            prompt: prompt.into(),
            kind: Kind::Short {
                answers: vec!["a".into()],
            },
            explanation: None,
            tags: vec![tag.into()],
        }
    }

    #[test]
    fn answers_move_the_mastery_of_their_topic_and_a_repeat_barely_counts() {
        let mut s = Store::open_in_memory().unwrap();
        let d = s.import_deck(&Default::default()).unwrap();
        let a = s
            .add_item(d, &tagged("Why a?", "concept:Alpha"), Source::Ai)
            .unwrap();
        let sched = Scheduler::new(0.9);
        let now = Utc::now();
        let input = |correct: bool| ReviewInput {
            item: a,
            session: None,
            mode: Mode::Endless,
            rating: if correct { Rating::Good } else { Rating::Again },
            correct,
            answer: None,
            signals: Signals {
                answer_ms: Some(3_000),
                ..Default::default()
            },
        };
        s.record_review(&input(true), &sched, now).unwrap();
        let first = s.mastery(d, now).unwrap()[0].mastery;
        assert!(first > 0.1, "{first}");
        s.record_review(&input(true), &sched, now).unwrap();
        let second = s.mastery(d, now).unwrap()[0].mastery;
        assert!(
            second - first < first,
            "a repeat of the same question adds less than the first answer: {first} then {second}"
        );
        s.record_review(&input(false), &sched, now).unwrap();
        assert!(s.mastery(d, now).unwrap()[0].mastery < second);
    }

    #[test]
    fn how_long_an_answer_took_is_kept_with_the_review() {
        let mut s = Store::open_in_memory().unwrap();
        let d = s.import_deck(&Default::default()).unwrap();
        let a = s
            .add_item(d, &tagged("Q?", "concept:Alpha"), Source::Ai)
            .unwrap();
        let input = ReviewInput {
            item: a,
            session: None,
            mode: Mode::Endless,
            rating: Rating::Good,
            correct: true,
            answer: None,
            signals: Signals {
                answer_ms: Some(1234),
                feedback_ms: Some(777),
                viewed_why: true,
                followup: true,
                ..Default::default()
            },
        };
        s.record_review(&input, &Scheduler::new(0.9), Utc::now())
            .unwrap();
        let row: (i64, i64, i64, i64) = s
            .conn()
            .query_row(
                "SELECT answer_ms, feedback_ms, viewed_why, followup FROM reviews",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .unwrap();
        assert_eq!(row, (1234, 777, 1, 1));
    }
}
