//! Replies from background jobs, routed to whatever asked for them.

use super::{App, Screen};
use meno_core::session::jobs::JobResult;

impl App {
    pub(super) fn on_job(&mut self, job: JobResult) {
        self.jobs.handled();
        match job {
            JobResult::Generated { done, ask } => self.on_generated(done, ask),
            JobResult::Extracted {
                deck,
                batch,
                first_batch,
            } => self.on_extracted(deck, batch, first_batch),
            // A reply for a question the learner has left is not wanted, and is dropped.
            JobResult::Judged { ask, verdict } => {
                self.with_run(|run, env| {
                    if run.wants(&ask) {
                        run.on_judged(verdict, env);
                    }
                });
            }
            JobResult::Explained { ask, correct, text } => {
                self.with_run(|run, _| {
                    if run.wants(&ask) {
                        run.on_explained(text, correct);
                    }
                });
            }
            JobResult::FollowedUp { ask, text } => {
                self.with_run(|run, _| {
                    if run.wants(&ask) {
                        run.on_followup(text);
                    }
                });
            }
            JobResult::Reworded { item, draft } => {
                match meno_core::session::settle::apply_reword(&mut self.store, item, draft) {
                    Ok(Some(draft)) => {
                        self.with_run(|run, _| run.item_edited(item, draft));
                        self.set_status("The unclear question was reworded");
                    }
                    Ok(None) => {}
                    Err(_) => self.set_status(
                        "Couldn't reword the unclear question; it stays out of your sessions until you edit it",
                    ),
                }
            }
            JobResult::Connection(result) => self.on_connection(result),
            JobResult::Consolidated { deck, plan } => self.on_consolidated(deck, plan),
            JobResult::Proposed { deck, names } => self.on_proposed(deck, names),
            JobResult::Refiled { deck, filed } => self.on_refiled(deck, filed),
            JobResult::Crashed(_) => self.set_error(
                "Something went wrong in the background, so that work was dropped. What you had is unchanged; try again.",
            ),
        }
    }

    fn on_connection(&mut self, result: Result<Vec<String>, String>) {
        let tested = match &self.screen {
            Screen::Settings(sv) => sv.draft.llm.model.clone(),
            _ => self.cfg.llm.model.clone(),
        };
        let outcome = meno_core::friendly::connection_result(&result, &tested);
        if let Screen::Settings(sv) = &mut self.screen {
            sv.conn_status = Some(
                outcome
                    .clone()
                    .err()
                    .unwrap_or_else(|| "Connected ✓".into()),
            );
        }
        self.model_problem = outcome.err();
    }
}
