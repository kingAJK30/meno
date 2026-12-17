//! The engine behind endless sessions: an unbounded stream of questions that
//! mixes the deck's own with generated ones and is built to keep the learner
//! from simply recognising a prompt.
//!
//! - New questions come first. A question that was answered right the first
//!   time is not asked again while anything else is left.
//! - A miss is followed by a *new, similar* question (a generated variant)
//!   after a few answers. Only a rote question (a term, a date, a formula) is
//!   also asked verbatim again, once, after a longer gap; a conceptual one is
//!   never re-asked word for word while there is anything else.
//! - The same question, or the same words, never come back to back or within
//!   the last few answers unless the deck is too small to avoid it.
//! - When nothing new is left (the model is offline, the deck is small) the
//!   fallback recycles old questions, the ones most in need first, spaced.
//!
//! It is UI-free and does no I/O: callers feed it items (the deck, newly
//! generated items) and report each answer.

use std::collections::{HashMap, HashSet, VecDeque};

use crate::model::{ItemDraft, Kind};
use crate::store::{Item, ItemId};

/// How many times a missed question is brought back word for word before
/// giving up on it. Only rote questions are brought back at all.
pub const MAX_RETRIES: u32 = 1;

/// Questions that must pass before a question or its wording may be asked again.
pub const NO_REPEAT_WINDOW: usize = 5;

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

/// What the session has seen of one item.
#[derive(Default, Clone, Copy)]
struct Seen {
    asked: u32,
    missed: u32,
    /// Answered right the first time it was asked.
    known: bool,
    last_step: usize,
}

/// Whether a question is memorised rather than understood: a cloze, or a short
/// answer of a few words that is not asking why or how. Rote questions may be
/// asked word for word again; conceptual ones are reworded instead.
pub fn is_rote(draft: &ItemDraft) -> bool {
    if let Some(chosen) = crate::meta::repeat_choice(draft) {
        return chosen;
    }
    const CONCEPTUAL: [&str; 11] = [
        "why",
        "how ",
        "explain",
        "compare",
        "what would",
        "what happens",
        "predict",
        "apply",
        "difference between",
        "contrast",
        "which best",
    ];
    let p = draft.prompt.to_lowercase();
    if CONCEPTUAL.iter().any(|w| p.contains(w)) {
        return false;
    }
    match &draft.kind {
        Kind::Cloze => true,
        Kind::Choice { .. } => true,
        Kind::Short { answers } => answers
            .first()
            .is_some_and(|a| a.split_whitespace().count() <= 3),
    }
}

/// The words of a prompt, for noticing the same question in a new id.
fn wording(prompt: &str) -> String {
    prompt
        .to_lowercase()
        .chars()
        .map(|c| if c.is_alphanumeric() { c } else { ' ' })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

pub struct Stream {
    premade: VecDeque<Item>,
    generated: VecDeque<Item>,
    /// Every item that can be recycled when the queues run dry.
    all: Vec<Item>,
    /// Missed rote items waiting to be asked word for word again, with the step they are due.
    retry: Vec<(usize, Item)>,
    /// Questions owed a new, similar one: the step it is due and the question.
    variant_due: Vec<(usize, Item)>,
    /// The fact each question tests (the first question written about it).
    fact_of: HashMap<ItemId, ItemId>,
    /// Facts answered right, quickly, the first time: not asked about again
    /// while anything else is left.
    solid_facts: HashSet<ItemId>,
    /// How well each concept is known, 0 to 1; weakest are asked about first.
    concept_mastery: HashMap<String, f64>,
    /// How many questions of each concept this run has asked, so that all of a
    /// deck's categories get their turn before the weakest is pressed again.
    concept_asked: HashMap<String, usize>,
    seen: HashMap<ItemId, Seen>,
    excluded: HashSet<ItemId>,
    step: usize,
    retry_gap: usize,
    last_was_premade: bool,
    /// The last few questions asked: id and wording, newest last.
    recent: VecDeque<(ItemId, String)>,
    attempts: Vec<Attempt>,
    streak: usize,
    best_streak: usize,
    baselines: HashMap<ItemId, Baseline>,
    generated_total: usize,
    recycling: bool,
    rng: fastrand::Rng,
}

impl Stream {
    /// `pool` is the deck's questions in the order they should first appear.
    /// A miss is followed by a similar new question after `retry_gap` more
    /// answers, and a rote one by itself after twice that.
    pub fn new(pool: Vec<Item>, retry_gap: usize, rng: fastrand::Rng) -> Self {
        Self {
            premade: pool.iter().cloned().collect(),
            generated: VecDeque::new(),
            all: pool,
            retry: Vec::new(),
            variant_due: Vec::new(),
            fact_of: HashMap::new(),
            solid_facts: HashSet::new(),
            concept_mastery: HashMap::new(),
            concept_asked: HashMap::new(),
            seen: HashMap::new(),
            excluded: HashSet::new(),
            step: 0,
            retry_gap: retry_gap.max(1),
            last_was_premade: false,
            recent: VecDeque::new(),
            attempts: Vec::new(),
            streak: 0,
            best_streak: 0,
            baselines: HashMap::new(),
            generated_total: 0,
            recycling: false,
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

    /// Whether the last question was an old one asked again for want of new ones.
    pub fn recycling(&self) -> bool {
        self.recycling
    }

    /// Add freshly generated items to the stream.
    pub fn push_generated(&mut self, items: Vec<Item>) {
        self.generated_total += items.len();
        for it in items {
            // The database reuses the id of a deleted question, so an id that was
            // excluded (or remembered) may now be a different, new question.
            self.excluded.remove(&it.id);
            self.baselines.remove(&it.id);
            self.seen.remove(&it.id);
            self.retry.retain(|(_, r)| r.id != it.id);
            self.recent.retain(|(id, _)| *id != it.id);
            let fact = self
                .all
                .iter()
                .filter(|a| a.id != it.id)
                .map(|a| (a, crate::generate::similarity(&it.draft, &a.draft)))
                .filter(|(_, s)| *s >= crate::meta::SAME_FACT)
                .max_by(|x, y| x.1.partial_cmp(&y.1).unwrap_or(std::cmp::Ordering::Equal))
                .map(|(a, _)| self.fact(a.id));
            self.fact_of.insert(it.id, fact.unwrap_or(it.id));
            self.solid_facts.remove(&it.id);
            self.all.retain(|a| a.id != it.id);
            self.all.push(it.clone());
            self.generated.push_back(it);
        }
    }

    /// Stop asking this item (it was deleted).
    pub fn exclude(&mut self, id: ItemId) {
        self.excluded.insert(id);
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

    /// What the database knows beyond the questions' text: which fact each tests,
    /// which the learner called unclear (never asked), and how well each concept
    /// is known.
    pub fn set_meta(
        &mut self,
        metas: &HashMap<ItemId, crate::meta::ItemMeta>,
        mastery: HashMap<String, f64>,
    ) {
        for (id, m) in metas {
            self.fact_of.insert(*id, m.fact);
            if m.unclear {
                self.excluded.insert(*id);
            }
        }
        self.concept_mastery = mastery;
    }

    fn fact(&self, id: ItemId) -> ItemId {
        self.fact_of.get(&id).copied().unwrap_or(id)
    }

    /// How well the learner knows what a question is about: the weakest of its
    /// concepts, or middling when it has none.
    fn mastery_of(&self, draft: &ItemDraft) -> f64 {
        crate::mastery::concepts_of(draft)
            .iter()
            .map(|c| self.concept_mastery.get(c).copied().unwrap_or(0.0))
            .fold(None, |lo: Option<f64>, m| Some(lo.map_or(m, |l| l.min(m))))
            .unwrap_or(0.5)
    }

    /// How many questions of the question's categories this run has asked (the
    /// least of them; none for a question without a category).
    fn asked_of(&self, draft: &ItemDraft) -> usize {
        crate::mastery::concepts_of(draft)
            .iter()
            .map(|c| self.concept_asked.get(c).copied().unwrap_or(0))
            .min()
            .unwrap_or(0)
    }

    pub fn has_baseline(&self, id: ItemId) -> bool {
        self.baselines.contains_key(&id)
    }

    pub fn set_baseline(&mut self, id: ItemId, b: Baseline) {
        self.baselines.entry(id).or_insert(b);
    }

    /// Whether `item` is clear of the last `window` questions asked, by id and by wording.
    fn clear_of_recent(&self, item: &Item, window: usize) -> bool {
        let w = wording(&item.draft.prompt);
        self.recent
            .iter()
            .rev()
            .take(window)
            .all(|(id, words)| *id != item.id && *words != w)
    }

    /// Take the first item of `q` that has not been deleted and is clear of the
    /// last `window` questions. Deleted ones are dropped; the rest stay queued.
    fn take(&mut self, from_generated: bool, window: usize) -> Option<Item> {
        let mut q = std::mem::take(if from_generated {
            &mut self.generated
        } else {
            &mut self.premade
        });
        q.retain(|i| !self.excluded.contains(&i.id));
        let pos = self.choose(&q, window);
        let found = pos.and_then(|p| q.remove(p));
        if from_generated {
            self.generated = q;
        } else {
            self.premade = q;
        }
        found
    }

    /// Of the first few questions in `q` that are clear of the recent ones, the
    /// one on the weakest concept; questions of a fact the learner has solidly
    /// got are left unless nothing else is clear.
    fn choose(&self, q: &VecDeque<Item>, window: usize) -> Option<usize> {
        let clear: Vec<usize> = (0..q.len())
            .filter(|&p| self.clear_of_recent(&q[p], window))
            .collect();
        let fresh: Vec<usize> = clear
            .iter()
            .copied()
            .filter(|&p| !self.solid_facts.contains(&self.fact(q[p].id)))
            .collect();
        let from = if fresh.is_empty() { clear } else { fresh };
        // Coverage first: the category asked least so far, and of those the
        // weakest.
        from.into_iter().take(12).min_by(|&a, &b| {
            self.asked_of(&q[a].draft)
                .cmp(&self.asked_of(&q[b].draft))
                .then(
                    self.mastery_of(&q[a].draft)
                        .partial_cmp(&self.mastery_of(&q[b].draft))
                        .unwrap_or(std::cmp::Ordering::Equal),
                )
        })
    }

    /// The next question, or `None` if there is nothing to ask right now
    /// (the deck is empty and generation has not delivered yet).
    pub fn next_question(&mut self) -> Option<Item> {
        // Keep the no-repeat window if there is any way to; shrink it only when
        // the deck is too small to keep it.
        for window in [NO_REPEAT_WINDOW, 1, 0] {
            if let Some(item) = self.pick(window) {
                for c in crate::mastery::concepts_of(&item.draft) {
                    *self.concept_asked.entry(c).or_insert(0) += 1;
                }
                let w = wording(&item.draft.prompt);
                self.recent.push_back((item.id, w));
                while self.recent.len() > NO_REPEAT_WINDOW {
                    self.recent.pop_front();
                }
                return Some(item);
            }
        }
        None
    }

    fn pick(&mut self, window: usize) -> Option<Item> {
        self.recycling = false;
        self.retry.retain(|(_, i)| !self.excluded.contains(&i.id));

        // 1. A missed question is owed a new, similar one: the generated question
        // most like it, or any generated one if none is.
        if let Some(p) = self.variant_due.iter().position(|(d, _)| *d <= self.step) {
            let owed = self.variant_due[p].1.clone();
            if let Some(i) = self.take_variant(&owed, window) {
                self.variant_due.remove(p);
                self.last_was_premade = false;
                return Some(i);
            }
        }

        // 2. A missed rote question, word for word, once its longer gap is over.
        let due = self
            .retry
            .iter()
            .position(|(d, i)| *d <= self.step && self.clear_of_recent(i, window));
        if let Some(pos) = due {
            return Some(self.retry.remove(pos).1);
        }

        // 3. Something never asked: generated and the deck's own, alternating.
        let generated_first = self.last_was_premade || self.premade.is_empty();
        let order = if generated_first {
            [true, false]
        } else {
            [false, true]
        };
        for from_generated in order {
            if let Some(i) = self.take(from_generated, window) {
                self.last_was_premade = !from_generated;
                return Some(i);
            }
        }

        // 4. Nothing new: go back over old questions. Ones the learner has
        // missed or only got right after trying again come before ones they got
        // right first time; the least recently asked first among equals.
        self.recycle(window)
    }

    fn take_variant(&mut self, owed: &Item, window: usize) -> Option<Item> {
        self.generated.retain(|i| !self.excluded.contains(&i.id));
        let best = self
            .generated
            .iter()
            .enumerate()
            .filter(|(_, i)| self.clear_of_recent(i, window))
            .map(|(p, i)| (p, crate::generate::similarity(&i.draft, &owed.draft)))
            .max_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal))
            .map(|(p, _)| p)?;
        self.generated.remove(best)
    }

    fn recycle(&mut self, window: usize) -> Option<Item> {
        let mut pool: Vec<&Item> = self
            .all
            .iter()
            .filter(|i| !self.excluded.contains(&i.id) && self.clear_of_recent(i, window))
            .collect();
        self.rng.shuffle(&mut pool);
        pool.sort_by(|a, b| {
            let key = |i: &Item| {
                let s = self.seen.get(&i.id).copied().unwrap_or_default();
                (
                    self.solid_facts.contains(&self.fact(i.id)),
                    s.known,
                    std::cmp::Reverse(s.missed),
                    s.last_step,
                )
            };
            key(a).cmp(&key(b)).then(
                self.mastery_of(&a.draft)
                    .partial_cmp(&self.mastery_of(&b.draft))
                    .unwrap_or(std::cmp::Ordering::Equal),
            )
        });
        let chosen = pool.first().map(|i| (*i).clone())?;
        self.recycling = true;
        self.retry.retain(|(_, i)| i.id != chosen.id);
        Some(chosen)
    }

    /// Record an answer. A miss owes the learner a new, similar question; a
    /// rote miss is also asked again as it was, once.
    pub fn record(&mut self, item: &Item, correct: bool, signals: &crate::policy::Signals) {
        self.attempts.push(Attempt {
            item: item.id,
            correct,
        });
        self.step += 1;
        self.streak = if correct { self.streak + 1 } else { 0 };
        self.best_streak = self.best_streak.max(self.streak);
        let seen = self.seen.entry(item.id).or_default();
        seen.asked += 1;
        seen.last_step = self.step;
        let solid = crate::policy::is_solid(correct, signals);
        if correct {
            if seen.asked == 1 && solid {
                seen.known = true;
                let fact = self.fact_of.get(&item.id).copied().unwrap_or(item.id);
                self.solid_facts.insert(fact);
            }
            self.retry.retain(|(_, i)| i.id != item.id);
            // A right answer that was slow gets a checking variant, further out.
            if let Some(gap) = crate::policy::variant_gap(self.retry_gap, true, signals) {
                self.variant_due.push((self.step + gap, item.clone()));
            }
        } else {
            seen.missed += 1;
            let missed = seen.missed;
            let fact = self.fact_of.get(&item.id).copied().unwrap_or(item.id);
            self.solid_facts.remove(&fact);
            if let Some(gap) = crate::policy::variant_gap(self.retry_gap, false, signals) {
                self.variant_due.push((self.step + gap, item.clone()));
            }
            self.retry.retain(|(_, i)| i.id != item.id);
            if is_rote(&item.draft) && missed <= MAX_RETRIES {
                self.retry
                    .push((self.step + 2 * self.retry_gap, item.clone()));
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

    fn short(id: i64, q: &str, answer: &str) -> Item {
        Item {
            id,
            deck_id: 1,
            draft: ItemDraft {
                prompt: q.into(),
                kind: Kind::Short {
                    answers: vec![answer.into()],
                },
                explanation: None,
                tags: vec![],
            },
        }
    }

    fn item(id: i64, q: &str) -> Item {
        short(id, q, "a")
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
            s.record(&it, ok, &Default::default());
        }
        out
    }

    #[test]
    fn short_facts_are_rote_and_why_questions_are_not() {
        assert!(is_rote(&item(1, "Capital of France?").draft));
        assert!(!is_rote(&item(1, "Why does ice float?").draft));
        let long = short(1, "What does the cell do?", "It stores and releases energy");
        assert!(!is_rote(&long.draft));
    }

    #[test]
    fn asks_the_deck_in_order_then_goes_around_again_forever() {
        let mut s = stream(8, 4);
        let first = ids(&mut s, &[true; 8]);
        assert_eq!(first, (1..=8).collect::<Vec<_>>());
        let second = ids(&mut s, &[true; 20]);
        assert_eq!(second.len(), 20, "never runs out");
        assert!(s.recycling());
    }

    #[test]
    fn nothing_is_asked_twice_in_the_window_when_it_can_be_avoided() {
        let mut s = stream(8, 2);
        let seq = ids(&mut s, &[false; 40]);
        for w in seq.windows(NO_REPEAT_WINDOW) {
            let mut v = w.to_vec();
            v.sort();
            v.dedup();
            assert_eq!(v.len(), w.len(), "repeat inside the window: {seq:?}");
        }
    }

    #[test]
    fn a_small_deck_may_repeat_but_never_back_to_back() {
        let mut s = stream(2, 1);
        let seq = ids(&mut s, &[false; 12]);
        assert!(seq.windows(2).all(|w| w[0] != w[1]), "{seq:?}");
        let mut one = stream(1, 1);
        assert_eq!(ids(&mut one, &[true; 3]), vec![1, 1, 1], "only choice");
    }

    #[test]
    fn the_same_words_under_a_new_id_do_not_come_back_to_back() {
        let mut s = Stream::new(
            vec![item(1, "Capital of France?"), item(3, "other")],
            4,
            fastrand::Rng::with_seed(1),
        );
        let a = s.next_question().unwrap();
        s.record(&a, true, &Default::default());
        s.push_generated(vec![item(2, "capital of france")]);
        let b = s.next_question().unwrap();
        assert_ne!(b.id, 2, "same wording just asked");
    }

    #[test]
    fn a_miss_is_followed_by_a_new_similar_question_not_the_same_one() {
        let mut s = stream(10, 2);
        let a = s.next_question().unwrap();
        assert_eq!(a.id, 1);
        s.record(&a, false, &Default::default());
        let seq = ids(&mut s, &[true, true]);
        // The variant arrives from the model once the learner has carried on.
        s.push_generated(vec![item(100, "variant of q1")]);
        // After the gap (2 answers) the new question is asked, not q1.
        let next = s.next_question().unwrap();
        assert_eq!(next.id, 100, "after {seq:?}");
    }

    #[test]
    fn only_a_rote_miss_is_asked_word_for_word_again_and_only_once() {
        let mut s = stream(30, 2);
        let seq = ids(&mut s, &[false; 12]);
        // q1 (rote): asked, then once more verbatim after the longer gap.
        assert_eq!(seq.iter().filter(|&&i| i == 1).count(), 2, "{seq:?}");
    }

    #[test]
    fn a_conceptual_miss_is_not_asked_word_for_word_while_there_is_anything_new() {
        let q = short(1, "Why does ice float?", "It is less dense than water");
        let mut pool = vec![q];
        pool.extend((2..=20).map(|i| item(i, &format!("q{i}"))));
        let mut s = Stream::new(pool, 2, fastrand::Rng::with_seed(1));
        let seq = ids(&mut s, &[false; 15]);
        assert_eq!(seq.iter().filter(|&&i| i == 1).count(), 1, "{seq:?}");
    }

    #[test]
    fn questions_got_right_first_time_come_last_when_recycling() {
        let mut s = stream(7, 20);
        // q1 wrong, the rest right.
        ids(&mut s, &[false, true, true, true, true, true, true]);
        let seq = ids(&mut s, &[true; 7]);
        assert!(
            seq.iter().position(|&i| i == 1).is_some_and(|p| p == 0),
            "the missed one is recycled before the known ones: {seq:?}"
        );
    }

    #[test]
    fn alternates_premade_and_generated_when_both_are_available() {
        let mut s = stream(4, 4);
        s.push_generated(vec![item(100, "g1"), item(101, "g2")]);
        let seq = ids(&mut s, &[true; 5]);
        assert_eq!(seq, vec![1, 100, 2, 101, 3], "{seq:?}");
        assert_eq!(s.generated_total(), 2);
        assert_eq!(s.generated_ready(), 0);
    }

    #[test]
    fn only_generated_when_the_deck_is_empty_and_none_when_nothing_exists() {
        let mut s = Stream::new(vec![], 4, fastrand::Rng::with_seed(1));
        assert!(s.next_question().is_none());
        s.push_generated(vec![item(5, "g")]);
        assert_eq!(s.next_question().unwrap().id, 5);
    }

    #[test]
    fn a_deleted_question_disappears_everywhere() {
        let mut s = stream(3, 1);
        let it = s.next_question().unwrap();
        s.record(&it, false, &Default::default());
        s.exclude(1);
        let seq = ids(&mut s, &[true; 8]);
        assert!(
            !seq.contains(&1),
            "a deleted question never returns: {seq:?}"
        );
    }

    #[test]
    fn a_new_question_may_reuse_the_id_of_one_that_was_deleted() {
        let mut s = Stream::new(vec![item(1, "old")], 4, fastrand::Rng::with_seed(1));
        let old = s.next_question().unwrap();
        s.record(&old, false, &Default::default());
        s.exclude(1);
        assert!(s.next_question().is_none());
        s.push_generated(vec![item(1, "new")]);
        let got = s.next_question().expect("the new question is asked");
        assert_eq!(got.draft.prompt, "new");
    }

    #[test]
    fn recent_misses_are_distinct_and_most_recent_first() {
        let mut s = stream(5, 9);
        ids(&mut s, &[false, true, false, false]);
        let m: Vec<String> = s.recent_misses(2).into_iter().map(|d| d.prompt).collect();
        assert_eq!(m, vec!["q4", "q3"]);
    }

    #[test]
    fn improvement_counts_recovery_baselines_and_streaks() {
        let mut s = stream(4, 1);
        for (id, was_new, was_weak) in [(1, true, false), (2, false, true), (3, false, false)] {
            s.set_baseline(id, Baseline { was_new, was_weak });
        }
        // q1 wrong, q2 right, then q1 again (verbatim retry), q3 wrong, q4 right.
        let a = s.next_question().unwrap();
        s.record(&a, false, &Default::default());
        let b = s.next_question().unwrap();
        s.record(&b, true, &Default::default());
        let c = item(1, "q1");
        s.record(&c, true, &Default::default());
        let d = item(3, "q3");
        s.record(&d, false, &Default::default());
        let e = item(4, "q4");
        s.record(&e, true, &Default::default());
        let imp = s.improvement();
        assert_eq!((imp.attempts, imp.correct, imp.items_seen), (5, 3, 4));
        assert_eq!(imp.first_try_correct, 2, "q2 and q4");
        assert_eq!((imp.missed_items, imp.recovered), (2, 1));
        assert_eq!(imp.still_wrong, vec![3]);
        assert_eq!(imp.newly_learned, 1);
        assert_eq!(imp.strengthened, 1);
        assert_eq!(imp.recovery_percent(), Some(50));
        assert_eq!(imp.best_streak, 2);
    }

    #[test]
    fn no_misses_means_no_recovery_score() {
        let mut s = stream(2, 4);
        ids(&mut s, &[true, true]);
        assert_eq!(s.improvement().recovery_percent(), None);
    }

    /// A simulated learner who knows half the deck: the stream must spend its
    /// questions on what they get wrong and recycle little.
    #[test]
    fn simulated_learner_gets_more_of_what_they_miss() {
        let mut rng = fastrand::Rng::with_seed(7);
        let mut s = stream(20, 3);
        let (mut weak, mut strong) = (0, 0);
        for _ in 0..200 {
            let it = s.next_question().unwrap();
            let knows = it.id % 2 == 0;
            let ok = knows || rng.f32() < 0.2;
            if knows {
                strong += 1;
            } else {
                weak += 1;
            }
            s.record(&it, ok, &Default::default());
        }
        assert!(weak > strong, "weak {weak} vs strong {strong}");
    }
}

#[cfg(test)]
mod adaptive_tests {
    use super::*;
    use crate::policy::Signals;

    fn tagged(id: i64, q: &str, concept: &str) -> Item {
        Item {
            id,
            deck_id: 1,
            draft: ItemDraft {
                prompt: q.into(),
                kind: Kind::Short {
                    answers: vec!["a".into()],
                },
                explanation: None,
                tags: vec![format!("concept:{concept}")],
            },
        }
    }

    fn fast() -> Signals {
        Signals {
            answer_ms: Some(2_000),
            ..Default::default()
        }
    }

    #[test]
    fn the_weakest_concept_is_asked_about_first() {
        let pool = vec![
            tagged(1, "q1 alpha", "Alpha"),
            tagged(2, "q2 alpha", "Alpha"),
            tagged(3, "q3 beta", "Beta"),
        ];
        let mut s = Stream::new(pool, 4, fastrand::Rng::with_seed(1));
        let mastery = HashMap::from([("Alpha".to_string(), 0.9), ("Beta".to_string(), 0.1)]);
        s.set_meta(&HashMap::new(), mastery);
        assert_eq!(s.next_question().unwrap().id, 3);
    }

    #[test]
    fn every_category_gets_a_turn_before_the_weakest_is_pressed_again() {
        let pool = vec![
            tagged(1, "q1 alpha", "Alpha"),
            tagged(2, "q2 alpha", "Alpha"),
            tagged(3, "q3 alpha", "Alpha"),
            tagged(4, "q4 beta", "Beta"),
            tagged(5, "q5 gamma", "Gamma"),
        ];
        let mut s = Stream::new(pool, 4, fastrand::Rng::with_seed(1));
        let mastery = HashMap::from([
            ("Alpha".to_string(), 0.0),
            ("Beta".to_string(), 0.5),
            ("Gamma".to_string(), 0.9),
        ]);
        s.set_meta(&HashMap::new(), mastery);
        let first_three: Vec<String> = (0..3)
            .map(|_| s.next_question().unwrap())
            .map(|i| crate::mastery::concepts_of(&i.draft)[0].clone())
            .collect();
        let mut sorted = first_three.clone();
        sorted.sort();
        assert_eq!(sorted, ["Alpha", "Beta", "Gamma"], "{first_three:?}");
    }

    #[test]
    fn a_fact_answered_fast_and_right_is_left_while_other_facts_remain() {
        let pool = vec![
            tagged(1, "capital of france paris", "G"),
            tagged(2, "boiling point of water", "G"),
        ];
        let mut s = Stream::new(pool, 4, fastrand::Rng::with_seed(1));
        let a = s.next_question().unwrap();
        s.record(&a, true, &fast());
        // A variant of the solid fact arrives, alongside a question on a new fact.
        s.push_generated(vec![
            tagged(10, "capital of france is which city paris", "G"),
            tagged(11, "who painted the mona lisa", "A"),
        ]);
        let order: Vec<i64> = (0..2)
            .map(|_| {
                let q = s.next_question().unwrap();
                s.record(&q, true, &fast());
                q.id
            })
            .collect();
        assert!(!order.contains(&10), "its variant waits: {order:?}");
    }

    #[test]
    fn a_slow_right_answer_gets_a_checking_variant_but_a_fast_one_does_not() {
        let mut s = Stream::new(
            (1..=12)
                .map(|i| tagged(i, &format!("question number {i}"), "C"))
                .collect(),
            2,
            fastrand::Rng::with_seed(2),
        );
        let slow = Signals {
            answer_ms: Some(40_000),
            ..Default::default()
        };
        let a = s.next_question().unwrap();
        s.record(&a, true, &slow);
        assert_eq!(s.variant_due.len(), 1);
        let b = s.next_question().unwrap();
        s.record(&b, true, &fast());
        assert_eq!(s.variant_due.len(), 1, "a fast answer owes nothing");
    }

    #[test]
    fn reading_about_a_miss_brings_its_variant_sooner_than_skipping_past_it() {
        let gap = |sig: Signals| {
            let mut s = Stream::new(
                (1..=12)
                    .map(|i| tagged(i, &format!("question number {i}"), "C"))
                    .collect(),
                4,
                fastrand::Rng::with_seed(2),
            );
            let a = s.next_question().unwrap();
            s.record(&a, false, &sig);
            s.variant_due[0].0 - s.answered()
        };
        let read = Signals {
            viewed_why: true,
            feedback_ms: Some(9_000),
            followup: true,
            ..Default::default()
        };
        let skipped = Signals {
            feedback_ms: Some(300),
            ..Default::default()
        };
        assert!(gap(read) < gap(Signals::default()));
        assert!(gap(skipped) > gap(Signals::default()));
    }

    #[test]
    fn an_unclear_question_is_never_asked() {
        let mut s = Stream::new(
            vec![tagged(1, "unclear one", "C"), tagged(2, "fine one", "C")],
            4,
            fastrand::Rng::with_seed(1),
        );
        let metas = HashMap::from([(
            1,
            crate::meta::ItemMeta {
                fact: 1,
                unclear: true,
            },
        )]);
        s.set_meta(&metas, HashMap::new());
        for _ in 0..4 {
            let q = s.next_question().unwrap();
            assert_eq!(q.id, 2);
            s.record(&q, true, &fast());
        }
    }

    /// A simulated learner who forgets and sometimes guesses, over many answers
    /// on a deck that keeps getting new variants of what is missed: the engine
    /// should spend its questions on what is not known, rarely repeat wording,
    /// and never ask the same thing back to back.
    #[test]
    fn simulated_learner_is_asked_mostly_new_wording_and_mostly_about_what_they_miss() {
        let mut rng = fastrand::Rng::with_seed(11);
        let concepts = ["A", "B", "C", "D"];
        let pool: Vec<Item> = (1..=16)
            .map(|i| {
                tagged(
                    i,
                    &format!("seed question {i} about {}", concepts[(i % 4) as usize]),
                    concepts[(i % 4) as usize],
                )
            })
            .collect();
        let mut s = Stream::new(pool, 3, fastrand::Rng::with_seed(5));
        let mut known = [0.9f64, 0.8, 0.1, 0.1]; // C and D are weak
        let mut next_id = 100;
        let (mut asked_weak, mut asked_strong, mut repeats, mut last) = (0, 0, 0, 0);
        let mut seen_prompts = HashSet::new();
        for _ in 0..300 {
            // The model keeps writing a few new questions on what was missed.
            if s.generated_ready() < 2 {
                let c = if rng.bool() { 2 } else { 3 };
                for _ in 0..2 {
                    next_id += 1;
                    s.push_generated(vec![tagged(
                        next_id,
                        &format!("fresh wording {next_id} on {}", concepts[c]),
                        concepts[c],
                    )]);
                }
            }
            let q = s.next_question().unwrap();
            assert_ne!(q.id, last, "never back to back");
            last = q.id;
            if !seen_prompts.insert(q.draft.prompt.clone()) {
                repeats += 1;
            }
            let c = concepts
                .iter()
                .position(|c| q.draft.tags[0].ends_with(c))
                .unwrap();
            if c >= 2 {
                asked_weak += 1;
            } else {
                asked_strong += 1;
            }
            let ok = rng.f64() < known[c];
            known[c] = (known[c] + if ok { 0.01 } else { 0.0 }).min(0.95);
            s.record(&q, ok, &if ok { fast() } else { Signals::default() });
        }
        assert!(asked_weak > asked_strong, "{asked_weak} vs {asked_strong}");
        assert!(repeats < 150, "wording repeated {repeats} times in 300");
    }
}
