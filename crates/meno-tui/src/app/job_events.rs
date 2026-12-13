//! Replies from background jobs, routed to whatever asked for them.

use super::{App, Screen};
use meno_core::session::jobs::JobResult;

impl App {
    pub(super) fn on_job(&mut self, job: JobResult) {
        self.jobs.handled();
        match job {
            JobResult::Generated {
                deck,
                deck_name,
                report,
                notes,
                ask,
                replacing,
            } => self.on_generated(deck, deck_name, report, notes, ask, replacing),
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
            JobResult::Explained { ask, text } => {
                self.with_run(|run, _| {
                    if run.wants(&ask) {
                        run.on_explained(text);
                    }
                });
            }
            JobResult::Connection(result) => self.on_connection(result),
        }
    }

    fn on_connection(&mut self, result: Result<Vec<String>, String>) {
        let tested = match &self.screen {
            Screen::Settings(sv) => sv.draft.llm.model.clone(),
            _ => self.cfg.llm.model.clone(),
        };
        let message = meno_core::friendly::connection_result(&result, &tested);
        self.model_problem = (message != "Connected ✓").then(|| message.clone());
        if let Screen::Settings(sv) = &mut self.screen {
            sv.conn_status = Some(message);
        }
    }
}
