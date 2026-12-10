//! Endless runs: the question stream, and keeping generated questions ahead of the learner.

use chrono::Utc;
use meno_core::endless::{Baseline, Stream};
use meno_core::store::{DeckId, Item, Store};

use super::{Questions, RunKind};
use crate::app::{App, Screen};

/// A missed question returns after this many answers.
const RETRY_GAP: usize = 4;
/// Ask for more generated questions when fewer than this are waiting.
const BUFFER_LOW: usize = 2;
/// After a failed generation, wait this many answers before trying again.
pub(in crate::app) const PAUSE_AFTER_FAILURE: usize = 10;
/// After a generation that yielded nothing usable, wait this many answers.
pub(in crate::app) const PAUSE_AFTER_EMPTY: usize = 3;

/// The stream plus the state of background generation feeding it.
pub struct Feed {
    pub stream: Stream,
    /// A generation job is running.
    pub generating: bool,
    /// Do not ask the model for more before this many answers have been given.
    pub paused_until: usize,
}

impl Feed {
    /// Remember how the learner stood with a question before this session touched it.
    pub(super) fn note_baseline(&mut self, store: &Store, item: &Item) {
        if self.stream.has_baseline(item.id) {
            return;
        }
        let state = store.memory_state(item.id).ok().flatten();
        let baseline = Baseline {
            was_new: state.is_none(),
            was_weak: state.is_some_and(|s| s.lapses > 0),
        };
        self.stream.set_baseline(item.id, baseline);
    }
}

impl App {
    pub(in crate::app) fn start_endless(&mut self, deck: DeckId) {
        let name = self
            .store
            .decks()
            .ok()
            .and_then(|ds| ds.into_iter().find(|d| d.id == deck))
            .map(|d| d.name)
            .unwrap_or_default();
        let r = self.store.endless_pool(&[deck], Utc::now(), &mut self.rng);
        let Some(pool) = self.report(r) else { return };
        if pool.is_empty() {
            self.set_error("This deck has no questions to start from");
            return;
        }
        let stream = Stream::new(pool, RETRY_GAP, fastrand::Rng::with_seed(self.rng.u64(..)));
        let feed = Feed {
            stream,
            generating: false,
            paused_until: 0,
        };
        self.begin_run(
            RunKind::Endless,
            format!("Endless: {name}"),
            Some(deck),
            &[deck],
            Questions::Stream(Box::new(feed)),
        );
        self.top_up_generation();
    }

    /// Keep a few generated questions ahead of the learner without ever making
    /// them wait: generation runs in the background, and a failure just means
    /// carrying on with the deck's own questions.
    pub(in crate::app) fn top_up_generation(&mut self) {
        let count = self.cfg.generation.count;
        let Screen::Run(run) = &mut self.screen else {
            return;
        };
        let (Questions::Stream(feed), Some(deck)) = (&mut run.questions, run.deck_id) else {
            return;
        };
        if count == 0
            || feed.generating
            || run.answered < feed.paused_until
            || feed.stream.generated_ready() >= BUFFER_LOW
        {
            return;
        }
        feed.generating = true;
        let (misses, session) = (feed.stream.recent_misses(8), run.session);
        self.spawn_generation(deck, misses, count, Some(session));
    }
}
