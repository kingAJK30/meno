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
                ask,
            } => self.on_generated(deck, deck_name, report, ask),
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
        let Screen::Settings(sv) = &mut self.screen else {
            return;
        };
        let want = sv.draft.llm.model.clone();
        sv.conn_status = Some(match result {
            Ok(models) if models.contains(&want) => format!(
                "Connected. Model \"{want}\" is available ({} models).",
                models.len()
            ),
            Ok(models) => format!(
                "Connected, but model \"{want}\" was not listed. Available: {}",
                models.join(", ")
            ),
            Err(e) => format!("Connection failed: {e}"),
        });
    }
}
