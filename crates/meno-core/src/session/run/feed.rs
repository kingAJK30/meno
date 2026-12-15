//! The endless run's question stream and the policy for keeping it fed.
//!
//! `Stream` (in `meno_core`) decides which question comes next. `Feed` decides
//! when to ask the model for more, how long to back off when it cannot help,
//! and keeps the one count of answers, so nothing else has to agree with it.

use std::time::{Duration, Instant};

use crate::endless::Stream;
use crate::model::ItemDraft;
use crate::store::{DeckId, Item, ItemId};

use super::env::RunEnv;
use crate::session::jobs::Ask;

/// A missed question returns after this many answers.
const RETRY_GAP: usize = 4;
/// Ask for more generated questions when fewer than this are waiting.
const BUFFER_LOW: usize = 2;
/// After a failed generation, wait this many answers before trying again.
const PAUSE_AFTER_FAILURE: usize = 10;
/// After a generation that yielded nothing usable, wait this many answers.
const PAUSE_AFTER_EMPTY: usize = 3;
/// With nothing left to ask, answers cannot pass, so back-off is by time instead.
const RETRY_WHEN_WAITING: Duration = Duration::from_secs(3);

pub struct Feed {
    stream: Stream,
    /// A generation request is out.
    generating: bool,
    /// Do not ask the model for more before this many answers have been given.
    paused_until: usize,
    /// While waiting for questions: when to ask again.
    retry_at: Option<Instant>,
    /// A miss is owed a new, similar question, so ask for one even if the buffer is full.
    variant_owed: bool,
}

impl Feed {
    /// A feed over `pool` (the deck, best candidates first).
    pub fn new(pool: Vec<Item>, rng: fastrand::Rng) -> Self {
        Feed {
            stream: Stream::new(pool, RETRY_GAP, rng),
            generating: false,
            paused_until: 0,
            retry_at: None,
            variant_owed: false,
        }
    }

    pub fn answered(&self) -> usize {
        self.stream.answered()
    }

    /// What the database knows about the pool: facts, unclear marks, mastery.
    pub fn set_meta(
        &mut self,
        metas: &std::collections::HashMap<ItemId, crate::meta::ItemMeta>,
        mastery: std::collections::HashMap<String, f64>,
    ) {
        self.stream.set_meta(metas, mastery);
    }

    pub fn generating(&self) -> bool {
        self.generating
    }

    pub fn generated_total(&self) -> usize {
        self.stream.generated_total()
    }

    pub fn best_streak(&self) -> usize {
        self.stream.best_streak()
    }

    pub fn recycling(&self) -> bool {
        self.stream.recycling()
    }

    pub fn improvement(&self) -> crate::endless::Improvement {
        self.stream.improvement()
    }

    /// The next question, noting how the learner stood with it the first time it appears.
    pub(super) fn next_question(&mut self, env: &dyn RunEnv) -> Option<Item> {
        let item = self.stream.next_question()?;
        if !self.stream.has_baseline(item.id) {
            self.stream.set_baseline(item.id, env.baseline(item.id));
        }
        Some(item)
    }

    pub(super) fn record(&mut self, item: &Item, correct: bool, signals: &crate::policy::Signals) {
        self.stream.record(item, correct, signals);
        self.variant_owed |= !correct;
    }

    /// Stop asking a question that was deleted.
    pub(super) fn exclude(&mut self, id: ItemId) {
        self.stream.exclude(id);
    }

    pub(super) fn replace_draft(&mut self, id: ItemId, draft: &ItemDraft) {
        self.stream.replace_draft(id, draft);
    }

    /// Keep a few generated questions ahead of the learner without ever making
    /// them wait: requests are made in the background, and a failure just
    /// means carrying on with the deck's own questions.
    pub(super) fn top_up(&mut self, ask: Ask, deck: DeckId, count: usize, env: &mut dyn RunEnv) {
        let wanted = count > 0
            && !self.generating
            && self.stream.answered() >= self.paused_until
            && (self.variant_owed || self.stream.generated_ready() < BUFFER_LOW);
        if wanted {
            self.request(ask, deck, count, env);
        }
    }

    fn request(&mut self, ask: Ask, deck: DeckId, count: usize, env: &mut dyn RunEnv) {
        self.variant_owed = false;
        let misses: Vec<ItemDraft> = self.stream.recent_misses(8);
        self.generating = env.generate(ask, deck, misses, count);
    }

    /// The learner is waiting for questions: ask again once the retry time comes
    /// round, whatever the answer-count back-off says (no answers can pass).
    pub(super) fn retry_if_waiting(
        &mut self,
        now: Instant,
        ask: Ask,
        deck: DeckId,
        count: usize,
        env: &mut dyn RunEnv,
    ) {
        if count == 0 || self.generating {
            return;
        }
        let due = *self.retry_at.get_or_insert(now + RETRY_WHEN_WAITING);
        if now >= due {
            self.retry_at = None;
            self.request(ask, deck, count, env);
        }
    }

    /// A request came back with these questions, possibly none.
    pub(super) fn delivered(&mut self, items: Vec<Item>) {
        self.generating = false;
        self.retry_at = None;
        if items.is_empty() {
            // Everything was rejected: back off rather than hammer the model.
            self.paused_until = self.stream.answered() + PAUSE_AFTER_EMPTY;
        }
        self.stream.push_generated(items);
    }

    /// A request came back with an error.
    pub(super) fn failed(&mut self) {
        self.generating = false;
        self.paused_until = self.stream.answered() + PAUSE_AFTER_FAILURE;
    }
}
