//! The engine behind endless sessions: an unbounded stream of questions that
//! mixes the deck's own with generated ones, brings missed questions back
//! until they are answered correctly, and scores the session by how much the
//! learner improved.
//!
//! It is UI-free and does no I/O: callers feed it items (the deck, newly
//! generated items) and report each answer.

use std::collections::{HashMap, HashSet, VecDeque};

use crate::model::ItemDraft;
use crate::store::{Item, ItemId};

/// How many times a missed question is brought back before giving up on it.
pub const MAX_RETRIES: u32 = 3;

/// What the learner's standing with an item was before the session.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Baseline {
    /// Never studied before.
    pub was_new: bool,
    /// Studied before but had lapsed at least once.
    pub was_weak: bool,
}

struct Attempt {
    item: ItemId,
    correct: bool,
}

pub struct Stream {
    premade: VecDeque<Item>,
    generated: VecDeque<Item>,
    /// Every item that can be recycled when the queues run dry.
    all: Vec<Item>,
    /// Missed items waiting to return, with the step at which they are due.
    retry: Vec<(usize, Item)>,
    retry_counts: HashMap<ItemId, u32>,
    excluded: HashSet<ItemId>,
    step: usize,
    retry_gap: usize,
    last_was_premade: bool,
    last_shown: Option<ItemId>,
    attempts: Vec<Attempt>,
    streak: usize,
    best_streak: usize,
    baselines: HashMap<ItemId, Baseline>,
    generated_total: usize,
    rng: fastrand::Rng,
}

impl Stream {
    /// `pool` is the deck's questions in the order they should first appear.
    /// A missed question returns after `retry_gap` more answers.
    pub fn new(pool: Vec<Item>, retry_gap: usize, rng: fastrand::Rng) -> Self {
        Self {
            premade: pool.iter().cloned().collect(),
            generated: VecDeque::new(),
            all: pool,
            retry: Vec::new(),
            retry_counts: HashMap::new(),
            excluded: HashSet::new(),
            step: 0,
            retry_gap: retry_gap.max(1),
            last_was_premade: false,
            last_shown: None,
            attempts: Vec::new(),
            streak: 0,
            best_streak: 0,
            baselines: HashMap::new(),
            generated_total: 0,
            rng,
        }
    }

    /// Number of answers recorded so far.
    pub fn answered(&self) -> usize {
        self.step
    }

    /// The longest run of correct answers so far.
    pub fn best_streak(&self) -> usize {
        self.best_streak
    }

    /// Generated questions waiting to be shown.
    pub fn generated_ready(&self) -> usize {
        self.generated
            .iter()
            .filter(|i| !self.excluded.contains(&i.id))
            .count()
    }

    pub fn generated_total(&self) -> usize {
        self.generated_total
    }

    /// Add freshly generated items to the stream.
    pub fn push_generated(&mut self, items: Vec<Item>) {
        self.generated_total += items.len();
        for it in items {
            // The database reuses the id of a deleted question, so an id that was
            // excluded (or remembered) may now be a different, new question.
            self.excluded.remove(&it.id);
            self.baselines.remove(&it.id);
            self.retry_counts.remove(&it.id);
            self.retry.retain(|(_, r)| r.id != it.id);
            self.all.retain(|a| a.id != it.id);
            self.all.push(it.clone());
            self.generated.push_back(it);
        }
    }

    /// Stop asking this item (deleted).
    pub fn exclude(&mut self, id: ItemId) {
        self.excluded.insert(id);
    }

    pub fn include(&mut self, id: ItemId) {
        self.excluded.remove(&id);
    }

    /// The learner edited this question: every copy still waiting to be asked
    /// takes the new text.
    pub fn replace_draft(&mut self, id: ItemId, draft: &ItemDraft) {
        let items = self
            .premade
            .iter_mut()
            .chain(self.generated.iter_mut())
            .chain(self.all.iter_mut())
            .chain(self.retry.iter_mut().map(|(_, i)| i));
        for item in items.filter(|i| i.id == id) {
            item.draft = draft.clone();
        }
    }

    pub fn has_baseline(&self, id: ItemId) -> bool {
        self.baselines.contains_key(&id)
    }

    pub fn set_baseline(&mut self, id: ItemId, b: Baseline) {
        self.baselines.entry(id).or_insert(b);
    }

    fn pop_valid(q: &mut VecDeque<Item>, excluded: &HashSet<ItemId>) -> Option<Item> {
        while let Some(i) = q.pop_front() {
            if !excluded.contains(&i.id) {
                return Some(i);
            }
        }
        None
    }

    /// The next question, or `None` if there is nothing to ask right now
    /// (the deck is empty and generation has not delivered yet).
    pub fn next_question(&mut self) -> Option<Item> {
        let shown = |s: &mut Self, i: Item| {
            s.last_shown = Some(i.id);
            Some(i)
        };

        // 1. A missed question whose time has come.
        self.retry.retain(|(_, i)| !self.excluded.contains(&i.id));
        if let Some(pos) = self.retry.iter().position(|(due, _)| *due <= self.step) {
            let (_, item) = self.retry.remove(pos);
            return shown(self, item);
        }

        // 2. Alternate premade and generated; either alone if the other is empty.
        let prefer_generated = self.last_was_premade;
        if prefer_generated || self.premade.is_empty() {
            if let Some(i) = Self::pop_valid(&mut self.generated, &self.excluded) {
                self.last_was_premade = false;
                return shown(self, i);
            }
        }
        if let Some(i) = Self::pop_valid(&mut self.premade, &self.excluded) {
            self.last_was_premade = true;
            return shown(self, i);
        }
        if let Some(i) = Self::pop_valid(&mut self.generated, &self.excluded) {
            self.last_was_premade = false;
            return shown(self, i);
        }

        // 3. Everything has been asked: go around again, shuffled, skipping
        // questions still waiting to return and not repeating the last one.
        let pending: HashSet<ItemId> = self.retry.iter().map(|(_, i)| i.id).collect();
        let mut again: Vec<Item> = self
            .all
            .iter()
            .filter(|i| !self.excluded.contains(&i.id) && !pending.contains(&i.id))
            .cloned()
            .collect();
        self.rng.shuffle(&mut again);
        if again.len() > 1 && Some(again[0].id) == self.last_shown {
            again.swap(0, 1);
        }
        self.premade = again.into();
        if let Some(i) = Self::pop_valid(&mut self.premade, &self.excluded) {
            self.last_was_premade = true;
            return shown(self, i);
        }

        // 4. Only waiting-to-return questions remain: bring the soonest back early.
        if let Some(pos) = self
            .retry
            .iter()
            .enumerate()
            .min_by_key(|(_, (due, _))| *due)
            .map(|(p, _)| p)
        {
            let (_, item) = self.retry.remove(pos);
            return shown(self, item);
        }
        None
    }

    /// Record an answer. A miss schedules the question to return; a correct
    /// answer clears it.
    pub fn record(&mut self, item: &Item, correct: bool) {
        self.attempts.push(Attempt {
            item: item.id,
            correct,
        });
        self.step += 1;
        self.streak = if correct { self.streak + 1 } else { 0 };
        self.best_streak = self.best_streak.max(self.streak);
        if correct {
            self.retry_counts.remove(&item.id);
            self.retry.retain(|(_, i)| i.id != item.id);
        } else {
            let n = self.retry_counts.entry(item.id).or_insert(0);
            *n += 1;
            if *n <= MAX_RETRIES {
                self.retry.retain(|(_, i)| i.id != item.id);
                self.retry.push((self.step + self.retry_gap, item.clone()));
            }
        }
    }

    /// Distinct questions answered wrongly, most recent first, for seeding generation.
    pub fn recent_misses(&self, n: usize) -> Vec<ItemDraft> {
        let by_id: HashMap<ItemId, &Item> = self.all.iter().map(|i| (i.id, i)).collect();
        let mut seen = HashSet::new();
        let mut out = Vec::new();
        for a in self.attempts.iter().rev().filter(|a| !a.correct) {
            if seen.insert(a.item) {
                if let Some(it) = by_id.get(&a.item) {
                    out.push(it.draft.clone());
                }
            }
            if out.len() >= n {
                break;
            }
        }
        out
    }

    pub fn improvement(&self) -> Improvement {
        let mut seqs: HashMap<ItemId, Vec<bool>> = HashMap::new();
        let mut order: Vec<ItemId> = Vec::new();
        for a in &self.attempts {
            let e = seqs.entry(a.item).or_default();
            if e.is_empty() {
                order.push(a.item);
            }
            e.push(a.correct);
        }
        let mut imp = Improvement {
            attempts: self.attempts.len(),
            correct: self.attempts.iter().filter(|a| a.correct).count(),
            items_seen: order.len(),
            ..Default::default()
        };
        for id in &order {
            let seq = &seqs[id];
            let last = *seq.last().unwrap();
            let base = self.baselines.get(id).copied().unwrap_or_default();
            if seq[0] {
                imp.first_try_correct += 1;
            }
            if seq.iter().any(|c| !c) {
                imp.missed_items += 1;
                if last {
                    imp.recovered += 1;
                }
            }
            if !last {
                imp.still_wrong.push(*id);
            } else if base.was_new {
                imp.newly_learned += 1;
            } else if base.was_weak {
                imp.strengthened += 1;
            }
        }
        imp.best_streak = self.best_streak;
        imp
    }
}

/// How the learner did, measured by recovery from mistakes.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Improvement {
    pub attempts: usize,
    pub correct: usize,
    /// Distinct questions asked.
    pub items_seen: usize,
    /// Questions answered right on their first appearance.
    pub first_try_correct: usize,
    /// Questions answered wrongly at least once.
    pub missed_items: usize,
    /// Of those, the ones whose last answer was right: wrong, then right.
    pub recovered: usize,
    /// Questions whose last answer was wrong.
    pub still_wrong: Vec<ItemId>,
    /// Never-studied questions that ended the session answered correctly.
    pub newly_learned: usize,
    /// Previously lapsed questions that ended the session answered correctly.
    pub strengthened: usize,
    pub best_streak: usize,
}

impl Improvement {
    /// The headline score: percent of missed questions that were recovered.
    /// `None` when nothing was missed, so there was nothing to improve.
    pub fn recovery_percent(&self) -> Option<u32> {
        (self.recovered * 100)
            .checked_div(self.missed_items)
            .map(|p| p as u32)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Kind;

    fn item(id: i64, q: &str) -> Item {
        Item {
            id,
            deck_id: 1,
            draft: ItemDraft {
                prompt: q.into(),
                kind: Kind::Short {
                    answers: vec!["a".into()],
                },
                explanation: None,
                tags: vec![],
            },
        }
    }

    fn stream(n: i64, gap: usize) -> Stream {
        Stream::new(
            (1..=n).map(|i| item(i, &format!("q{i}"))).collect(),
            gap,
            fastrand::Rng::with_seed(3),
        )
    }

    fn ids(s: &mut Stream, answers: &[bool]) -> Vec<i64> {
        let mut out = Vec::new();
        for &ok in answers {
            let it = s.next_question().unwrap();
            out.push(it.id);
            s.record(&it, ok);
        }
        out
    }

    #[test]
    fn asks_the_deck_in_order_then_goes_around_again_forever() {
        let mut s = stream(3, 4);
        let first = ids(&mut s, &[true; 3]);
        assert_eq!(first, vec![1, 2, 3]);
        let second = ids(&mut s, &[true; 7]);
        assert_eq!(second.len(), 7, "never runs out");
        let mut again = second[..3].to_vec();
        again.sort();
        assert_eq!(
            again,
            vec![1, 2, 3],
            "each question comes round again before any repeats"
        );
        assert_ne!(
            second[0], 3,
            "the last question is not repeated back to back"
        );
    }

    #[test]
    fn a_missed_question_returns_after_the_gap_until_answered_correctly() {
        let mut s = stream(10, 3);
        // Miss q1, then answer three more: q1 is due again.
        let seq = ids(&mut s, &[false, true, true, true, true]);
        assert_eq!(&seq[..4], &[1, 2, 3, 4]);
        assert_eq!(seq[4], 1, "q1 comes back after 3 others: {seq:?}");
        // It is now answered correctly (the 5th answer), so it should not return.
        let rest = ids(&mut s, &[true; 8]);
        assert!(
            !rest.contains(&1),
            "recovered question is not retried: {rest:?}"
        );
    }

    #[test]
    fn retries_stop_after_the_limit() {
        let mut s = stream(20, 1);
        let seq = ids(&mut s, &[false; 8]);
        let count_q1 = seq.iter().filter(|&&i| i == 1).count();
        assert_eq!(
            count_q1 as u32,
            1 + MAX_RETRIES,
            "first ask plus {MAX_RETRIES} retries: {seq:?}"
        );
    }

    #[test]
    fn alternates_premade_and_generated_when_both_are_available() {
        let mut s = stream(4, 4);
        s.push_generated(vec![item(100, "g1"), item(101, "g2")]);
        let seq = ids(&mut s, &[true; 5]);
        // premade first (last_was_premade starts false), then they alternate.
        assert_eq!(seq, vec![1, 100, 2, 101, 3], "{seq:?}");
        assert_eq!(s.generated_total(), 2);
        assert_eq!(s.generated_ready(), 0);
    }

    #[test]
    fn generated_questions_are_recycled_too() {
        let mut s = stream(1, 4);
        s.push_generated(vec![item(100, "g1")]);
        let seq = ids(&mut s, &[true; 6]);
        assert!(
            seq.iter().filter(|&&i| i == 100).count() >= 2,
            "generated item comes round again: {seq:?}"
        );
    }

    #[test]
    fn only_generated_when_the_deck_is_empty_and_none_when_nothing_exists() {
        let mut s = Stream::new(vec![], 4, fastrand::Rng::with_seed(1));
        assert!(s.next_question().is_none());
        s.push_generated(vec![item(5, "g")]);
        assert_eq!(s.next_question().unwrap().id, 5);
    }

    #[test]
    fn excluded_items_disappear_everywhere() {
        let mut s = stream(3, 1);
        let it = s.next_question().unwrap();
        s.record(&it, false); // q1 queued for retry
        s.exclude(1);
        let seq = ids(&mut s, &[true; 8]);
        assert!(
            !seq.contains(&1),
            "a deleted question never returns: {seq:?}"
        );
        s.include(1);
        let seq = ids(&mut s, &[true; 6]);
        assert!(seq.contains(&1));
    }

    #[test]
    fn a_new_question_may_reuse_the_id_of_one_that_was_deleted() {
        let mut s = Stream::new(vec![item(1, "old")], 4, fastrand::Rng::with_seed(1));
        let old = s.next_question().unwrap();
        s.record(&old, false); // queued to come back
        s.exclude(1); // the learner deleted it
        assert!(s.next_question().is_none());
        // The database hands the next new question the same id.
        s.push_generated(vec![item(1, "new")]);
        let got = s.next_question().expect("the new question is asked");
        assert_eq!(got.draft.prompt, "new");
    }

    #[test]
    fn recent_misses_are_distinct_and_most_recent_first() {
        let mut s = stream(5, 9);
        ids(&mut s, &[false, true, false, false]); // misses q1, q3, q4
        let m: Vec<String> = s.recent_misses(2).into_iter().map(|d| d.prompt).collect();
        assert_eq!(m, vec!["q4", "q3"]);
    }

    #[test]
    fn improvement_counts_recovery_baselines_and_streaks() {
        let mut s = stream(4, 1);
        s.set_baseline(
            1,
            Baseline {
                was_new: true,
                was_weak: false,
            },
        );
        s.set_baseline(
            2,
            Baseline {
                was_new: false,
                was_weak: true,
            },
        );
        s.set_baseline(
            3,
            Baseline {
                was_new: false,
                was_weak: false,
            },
        );
        // q1 wrong -> (retry) right; q2 right; q3 wrong -> retry wrong -> retries exhausted later; q4 right
        let a = s.next_question().unwrap(); // q1
        s.record(&a, false);
        let b = s.next_question().unwrap(); // gap 1: q1 due again immediately? step=1, due=2 -> not yet, so q2
        assert_eq!(b.id, 2);
        s.record(&b, true);
        let c = s.next_question().unwrap(); // q1 retry (due 2)
        assert_eq!(c.id, 1);
        s.record(&c, true);
        let d = s.next_question().unwrap(); // q3
        assert_eq!(d.id, 3);
        s.record(&d, false);
        let e = s.next_question().unwrap(); // q4 (q3 due at step 4)
        assert_eq!(e.id, 4);
        s.record(&e, true);
        let imp = s.improvement();
        assert_eq!((imp.attempts, imp.correct, imp.items_seen), (5, 3, 4));
        assert_eq!(imp.first_try_correct, 2, "q2 and q4");
        assert_eq!(
            (imp.missed_items, imp.recovered),
            (2, 1),
            "q1 recovered, q3 not"
        );
        assert_eq!(imp.still_wrong, vec![3]);
        assert_eq!(imp.newly_learned, 1, "q1 was new and ended correct");
        assert_eq!(imp.strengthened, 1, "q2 was weak and ended correct");
        assert_eq!(imp.recovery_percent(), Some(50));
        assert_eq!(imp.best_streak, 2);
    }

    #[test]
    fn no_misses_means_no_recovery_score() {
        let mut s = stream(2, 4);
        ids(&mut s, &[true, true]);
        assert_eq!(s.improvement().recovery_percent(), None);
    }
}
