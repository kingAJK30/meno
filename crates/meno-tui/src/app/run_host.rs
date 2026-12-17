//! The app's side of a study session: handing it events and acting on what it
//! says should happen next. Starting and finishing one is `session::desk`; the
//! session logic itself is `run::Run`.

use std::time::Instant;

use meno_core::input::TextArea;
use meno_core::input::{KeyCode, KeyEvent};
use meno_core::session::desk::{self, Desk, Plan, Results};
use meno_core::session::run::{Run, RunEnv, Signal, Step};
use meno_core::store::{DeckId, ItemId};

use super::modals::Purpose;
use super::{App, Modal, Screen, Status};

impl App {
    /// Run `f` with the desk that backs a study session: the store, the
    /// scheduler, the model and jobs, with notices going to the status line.
    pub(super) fn with_desk<R>(&mut self, f: impl FnOnce(&mut Desk) -> R) -> R {
        let App {
            store,
            derived,
            jobs,
            cfg,
            status,
            ..
        } = self;
        let mut say = |text: String, error: bool| *status = Some(Status { text, error });
        let mut desk = Desk {
            store,
            scheduler: &derived.scheduler,
            jobs,
            llm: &derived.llm,
            cfg,
            say: &mut say,
        };
        f(&mut desk)
    }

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
        let mut say = |text: String, error: bool| *status = Some(Status { text, error });
        let mut desk = Desk {
            store,
            scheduler: &derived.scheduler,
            jobs,
            llm: &derived.llm,
            cfg,
            say: &mut say,
        };
        Some(f(run, &mut desk))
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
            Signal::Edit(id) => self.edit_session_question(id),
            Signal::Followup => {
                self.modal = Some(Modal::Prompt {
                    title: "Ask about the explanation".into(),
                    input: Default::default(),
                    purpose: Purpose::FollowUp,
                });
            }
            Signal::Critique => {
                self.modal = Some(Modal::Prompt {
                    title: "Critique: what should new questions avoid or do? (this question is removed)".into(),
                    input: Default::default(),
                    purpose: Purpose::Critique,
                });
            }
        }
    }

    /// Open the question editor on the question being studied. Saving it hands
    /// the new text back to the session (see `save_edited_item`).
    fn edit_session_question(&mut self, id: ItemId) {
        let Screen::Run(run) = &self.screen else {
            return;
        };
        let Some(item) = run.item().filter(|i| i.id == id) else {
            return;
        };
        let area = TextArea::new(&meno_core::format::write_item(&item.draft));
        self.modal = Some(Modal::EditItem {
            deck: item.deck_id,
            id: Some(id),
            area,
        });
    }

    pub(super) fn run_key(&mut self, key: KeyEvent) {
        // `?` opens the help wherever it is not an answer being typed.
        let reading = matches!(
            &self.screen,
            Screen::Run(run) if run.active().is_some_and(|a| matches!(
                a.step,
                Step::Feedback(_) | Step::Front | Step::Back
            ))
        );
        if reading && key.code == KeyCode::Char('?') {
            self.modal = Some(Modal::Help);
            return;
        }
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

    /// Flashcards over `decks`; `None` studies every deck.
    pub(super) fn start_cards(&mut self, decks: Option<Vec<DeckId>>) {
        let plan = desk::plan_cards(&self.store, &self.cfg, decks);
        self.begin_run(plan);
    }

    pub(super) fn start_endless(&mut self, deck: DeckId) {
        let plan = desk::plan_endless(&self.store, &mut self.rng, deck);
        self.begin_run(plan);
    }

    fn begin_run(&mut self, plan: Result<Plan, String>) {
        let started = plan.and_then(|plan| self.with_desk(|desk| desk.begin(plan)));
        match started {
            Ok((run, signal)) => {
                self.screen = Screen::Run(Box::new(run));
                self.settle(signal);
            }
            Err(e) => self.set_error(e),
        }
    }

    // ---------------------------------------------------------- finishing

    pub(super) fn finish_run(&mut self) {
        let Screen::Run(run) = &self.screen else {
            return;
        };
        let deck_id = run.deck_id;
        // The run is taken off the screen's hands for the length of the call.
        let finished = {
            let App {
                screen,
                store,
                derived,
                jobs,
                cfg,
                status,
                ..
            } = &mut *self;
            let Screen::Run(run) = screen else { return };
            let mut say = |text: String, error: bool| *status = Some(Status { text, error });
            let mut desk = Desk {
                store,
                scheduler: &derived.scheduler,
                jobs,
                llm: &derived.llm,
                cfg,
                say: &mut say,
            };
            desk.finish(run)
        };
        match finished {
            Ok(Some(results)) => self.show_results(results),
            Ok(None) => self.back_to(deck_id),
            Err(e) => {
                self.set_error(e);
                self.back_to(deck_id);
            }
        }
    }

    fn show_results(&mut self, results: Results) {
        self.screen = Screen::Results(Box::new(results));
    }
}
