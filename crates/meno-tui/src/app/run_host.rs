//! The app's side of a study session: starting one, handing it events, and
//! carrying out what it asks for. The session logic itself is `run::Run`; this
//! is the adapter that lets it reach the store, the scheduler and the model.

use std::sync::Arc;
use std::time::Instant;

use chrono::Utc;
use meno_core::config::Config;
use meno_core::endless::Baseline;
use meno_core::input::KeyEvent;
use meno_core::llm::Llm;
use meno_core::model::ItemDraft;
use meno_core::schedule::Scheduler;
use meno_core::store::{DeckId, ItemId, Store};
use meno_core::study::{QueueOptions, ReviewInput};

use super::modals::Purpose;
use super::{App, Modal, Results, Screen, Status};
use meno_core::session::jobs::{Ask, GenerateJob, Jobs};
use meno_core::session::run::{Feed, Questions, Run, RunEnv, RunKind, RunSettings, Signal};

/// The real host of a run: what a `RunEnv` is backed by in the running app.
struct Host<'a> {
    store: &'a mut Store,
    scheduler: &'a Scheduler,
    jobs: &'a mut Jobs,
    llm: &'a Arc<dyn Llm>,
    cfg: &'a Config,
    status: &'a mut Option<Status>,
}

/// A request for new questions for a deck.
pub(super) struct Request {
    pub deck: DeckId,
    pub misses: Vec<ItemDraft>,
    pub count: usize,
    /// The study session that wants them delivered, if any.
    pub ask: Option<Ask>,
}

/// Ask the model, in the background, for new questions for a deck.
pub(super) fn request_generation(
    store: &Store,
    jobs: &mut Jobs,
    llm: &Arc<dyn Llm>,
    cfg: &Config,
    req: Request,
) -> Result<(), String> {
    let Request {
        deck,
        misses,
        count,
        ask,
    } = req;
    let deck_name = store
        .deck(deck)
        .ok()
        .flatten()
        .map(|d| d.name)
        .unwrap_or_default();
    let existing = store
        .items(deck)
        .map_err(|e| e.to_string())?
        .into_iter()
        .map(|i| i.draft)
        .collect();
    jobs.generate(
        llm.clone(),
        cfg,
        GenerateJob {
            deck,
            deck_name,
            existing,
            misses,
            count,
            ask,
        },
    );
    Ok(())
}

impl RunEnv for Host<'_> {
    fn settings(&self) -> RunSettings {
        RunSettings {
            ask_confidence: self.cfg.study.ask_confidence,
            auto_advance_ms: self.cfg.study.endless_auto_advance_ms,
            generation_count: self.cfg.generation.count,
        }
    }

    fn record_review(&mut self, input: &ReviewInput) -> Result<(), String> {
        self.store
            .record_review(input, self.scheduler, Utc::now())
            .map(|_| ())
            .map_err(|e| e.to_string())
    }

    fn set_flagged(&mut self, item: ItemId, flagged: bool) -> Result<(), String> {
        self.store
            .set_flagged(item, flagged)
            .map_err(|e| e.to_string())
    }

    fn baseline(&self, item: ItemId) -> Baseline {
        let state = self.store.memory_state(item).ok().flatten();
        Baseline {
            was_new: state.is_none(),
            was_weak: state.is_some_and(|s| s.lapses > 0),
        }
    }

    fn judge(&mut self, ask: Ask, item: &ItemDraft, answer: String) {
        self.jobs.judge(self.llm.clone(), ask, item.clone(), answer);
    }

    fn explain(&mut self, ask: Ask, item: &ItemDraft, answer: String) {
        self.jobs
            .explain(self.llm.clone(), ask, item.clone(), answer);
    }

    fn generate(&mut self, ask: Ask, deck: DeckId, misses: Vec<ItemDraft>, count: usize) -> bool {
        let req = Request {
            deck,
            misses,
            count,
            ask: Some(ask),
        };
        match request_generation(self.store, self.jobs, self.llm, self.cfg, req) {
            Ok(()) => true,
            Err(e) => {
                self.notify(e, true);
                false
            }
        }
    }

    fn notify(&mut self, text: String, error: bool) {
        *self.status = Some(Status { text, error });
    }
}

impl App {
    /// Run `f` on the study session on screen, with a host for it to act through.
    pub(super) fn with_run<R>(
        &mut self,
        f: impl FnOnce(&mut Run, &mut dyn RunEnv) -> R,
    ) -> Option<R> {
        let App {
            screen,
            store,
            derived,
            jobs,
            cfg,
            status,
            ..
        } = self;
        let Screen::Run(run) = screen else {
            return None;
        };
        let mut host = Host {
            store,
            scheduler: &derived.scheduler,
            jobs,
            llm: &derived.llm,
            cfg,
            status,
        };
        Some(f(run, &mut host))
    }

    /// Act on what a session said should happen next.
    pub(super) fn settle(&mut self, signal: Signal) {
        match signal {
            Signal::Continue => {}
            Signal::Finish => self.finish_run(),
            Signal::Leave => {
                let deck = match &self.screen {
                    Screen::Run(run) => run.deck_id,
                    _ => None,
                };
                self.back_to(deck);
            }
            Signal::ConfirmEnd => {
                self.modal = Some(Modal::Confirm {
                    text: "End this session now? Answers so far are kept. (y/n)".into(),
                    purpose: Purpose::EndRun,
                });
            }
        }
    }

    pub(super) fn run_key(&mut self, key: KeyEvent) {
        if let Some(signal) = self.with_run(|run, env| run.on_key(key, env)) {
            self.settle(signal);
        }
    }

    pub(super) fn tick_run(&mut self, now: Instant) {
        if let Some(signal) = self.with_run(|run, env| run.on_tick(now, env)) {
            self.settle(signal);
        }
    }

    // ---------------------------------------------------------- starting

    pub(super) fn start_test(&mut self, deck: DeckId, tag: Option<String>) {
        let r = self.store.test_items(
            &[deck],
            tag.as_deref(),
            self.cfg.study.test_length,
            &mut self.rng,
        );
        let Some(items) = self.report(r) else { return };
        if items.is_empty() {
            self.set_error(match tag {
                Some(t) => format!("No questions tagged \"{t}\""),
                None => "This deck has no questions to test".to_string(),
            });
            return;
        }
        let title = match &self.screen {
            Screen::Deck(dv) => format!("Test: {}", dv.deck.name),
            _ => "Test".into(),
        };
        self.begin_run(
            RunKind::Test,
            title,
            Some(deck),
            &[deck],
            Questions::fixed(items),
        );
    }

    pub(super) fn start_cards(&mut self, decks: Vec<DeckId>, title: String) {
        let opts = QueueOptions {
            new_per_deck: self.cfg.study.new_per_deck,
            interleave: self.cfg.study.interleave,
        };
        let r = self.store.study_queue(&decks, Utc::now(), &opts);
        let Some(items) = self.report(r) else { return };
        if items.is_empty() {
            self.set_status("Nothing due. Come back later, or add more questions.");
            return;
        }
        let deck_id = (decks.len() == 1).then(|| decks[0]);
        self.begin_run(
            RunKind::Cards,
            format!("Flashcards: {title}"),
            deck_id,
            &decks,
            Questions::fixed(items),
        );
    }

    pub(super) fn start_endless(&mut self, deck: DeckId) {
        let name = self
            .store
            .deck(deck)
            .ok()
            .flatten()
            .map(|d| d.name)
            .unwrap_or_default();
        let r = self.store.endless_pool(&[deck], Utc::now(), &mut self.rng);
        let Some(pool) = self.report(r) else { return };
        if pool.is_empty() {
            self.set_error("This deck has no questions to start from");
            return;
        }
        let feed = Feed::new(pool, fastrand::Rng::with_seed(self.rng.u64(..)));
        self.begin_run(
            RunKind::Endless,
            format!("Endless: {name}"),
            Some(deck),
            &[deck],
            Questions::Stream(Box::new(feed)),
        );
    }

    fn begin_run(
        &mut self,
        kind: RunKind,
        title: String,
        deck_id: Option<DeckId>,
        decks: &[DeckId],
        questions: Questions,
    ) {
        let r = self
            .store
            .start_session(kind.review_mode(), decks, Utc::now());
        let Some(session) = self.report(r) else {
            return;
        };
        let (run, signal) = {
            let App {
                store,
                derived,
                jobs,
                cfg,
                status,
                ..
            } = &mut *self;
            let mut host = Host {
                store,
                scheduler: &derived.scheduler,
                jobs,
                llm: &derived.llm,
                cfg,
                status,
            };
            Run::start(kind, title, deck_id, session, questions, &mut host)
        };
        self.screen = Screen::Run(Box::new(run));
        self.settle(signal);
    }

    // ---------------------------------------------------------- finishing

    pub(super) fn finish_run(&mut self) {
        let Screen::Run(run) = &self.screen else {
            return;
        };
        let (session, kind, title, deck_id, answered) = (
            run.session,
            run.kind,
            run.title.clone(),
            run.deck_id,
            run.answered(),
        );
        let (improvement, generated_kept) = (run.improvement(), run.generated_kept());
        let summary = self.store.finish_session(session, Utc::now());
        let missed = match &improvement {
            // Endless: what is still wrong at the end, not everything ever missed.
            Some(imp) => self.store.items_by_ids(&imp.still_wrong),
            None => self.store.missed_items(session),
        };
        let (Some(summary), Some(missed)) = (self.report(summary), self.report(missed)) else {
            self.back_to(deck_id);
            return;
        };
        if answered == 0 {
            self.back_to(deck_id);
            return;
        }
        let count = self.cfg.generation.count;
        let generating = match deck_id {
            Some(deck) if kind.generates_when_finished() && count > 0 => {
                let misses = missed.iter().map(|i| i.draft.clone()).collect();
                let started = self.spawn_generation(deck, misses, count);
                if started {
                    self.set_status(format!(
                        "Generating {count} new questions in the background…"
                    ));
                }
                started
            }
            _ => false,
        };
        self.screen = Screen::Results(Box::new(Results {
            title,
            kind,
            summary,
            missed,
            deck_id,
            generating,
            improvement,
            generated_kept,
        }));
    }
}
