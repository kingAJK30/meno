//! Replies from background jobs, routed to whatever asked for them.

use meno_core::grade::Verdict;

use super::run::{Active, Explanation, Feedback, Mark, Phase, Step};
use super::{App, Screen};
use crate::jobs::JobResult;

impl App {
    pub(super) fn on_job(&mut self, job: JobResult) {
        self.running_jobs = self.running_jobs.saturating_sub(1);
        match job {
            JobResult::Generated {
                deck,
                deck_name,
                report,
                session,
            } => self.on_generated(deck, deck_name, report, session),
            JobResult::Judged { token, verdict } => self.on_judged(token, verdict),
            JobResult::Explained { token, text } => self.on_explained(token, text),
            JobResult::Connection(result) => self.on_connection(result),
        }
    }

    /// The feedback on screen, if it is the one a reply with this token is for.
    /// Replies for a question the learner has already left are ignored.
    fn feedback_for(&mut self, token: u64) -> Option<&mut Feedback> {
        let Screen::Run(run) = &mut self.screen else {
            return None;
        };
        match &mut run.phase {
            Phase::Active(Active {
                step: Step::Feedback(fb),
                ..
            }) if fb.token == token => Some(fb),
            _ => None,
        }
    }

    fn on_judged(&mut self, token: u64, verdict: Result<Verdict, String>) {
        let Some(fb) = self.feedback_for(token) else {
            return;
        };
        match verdict {
            Ok(Verdict::Correct) => fb.mark = Mark::Decided(true),
            Ok(Verdict::Incorrect | Verdict::Ambiguous) => {
                fb.mark = Mark::Decided(false);
                self.maybe_explain();
            }
            Err(e) => {
                fb.mark = Mark::Undecided;
                self.set_error(format!(
                    "Judge unavailable ({e}). Mark it yourself: y = right, n = wrong"
                ));
            }
        }
    }

    fn on_explained(&mut self, token: u64, text: Result<String, String>) {
        if let Some(fb) = self.feedback_for(token) {
            fb.explanation = text.map_or(Explanation::Absent, Explanation::Ready);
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
