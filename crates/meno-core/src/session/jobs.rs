//! Background work. Anything that talks to the model runs on its own thread
//! and reports back through the event channel, so the UI never blocks.
//!
//! This module owns the bookkeeping that goes with that: how many jobs are
//! outstanding (so the spinner is right), and who each reply is for (so a reply
//! the asker has moved on from is dropped).

use std::sync::Arc;

use crate::config::{Config, LlmConfig};
use crate::generate::{self, GenRequest, Report};
use crate::grade::Verdict;
use crate::llm::{Llm, LlmError, OpenAiClient};
use crate::model::ItemDraft;
use crate::store::DeckId;
use crate::study::SessionId;

/// Who a background reply is for. Every reply carries the `Ask` it was
/// requested with, and is delivered only if its asker is still on screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ask {
    /// Anything in this study session, such as newly generated questions.
    Session(SessionId),
    /// One question of a session: a judge's verdict or an explanation. It
    /// stops being wanted as soon as the learner answers the next question.
    Question { session: SessionId, answered: usize },
}

#[derive(Debug)]
pub enum JobResult {
    Generated {
        deck: DeckId,
        deck_name: String,
        report: Result<Report, String>,
        /// The study session that asked, if one did; it is handed the new questions.
        ask: Option<Ask>,
    },
    Judged {
        ask: Ask,
        verdict: Result<Verdict, String>,
    },
    Explained {
        ask: Ask,
        text: Result<String, String>,
    },
    Connection(Result<Vec<String>, String>),
}

/// Where finished jobs report to. The terminal front-end wraps a result in
/// its event type and queues it; the web front-end routes it to a session.
pub type Sink = Arc<dyn Fn(JobResult) + Send + Sync>;

/// Builds the model client from config. Replaceable in tests.
pub type LlmFactory = Box<dyn Fn(&LlmConfig) -> Arc<dyn Llm>>;

pub fn default_factory() -> LlmFactory {
    Box::new(|cfg| Arc::new(OpenAiClient::new(cfg.clone())))
}

/// What to generate, and from what.
pub struct GenerateJob {
    pub deck: DeckId,
    pub deck_name: String,
    pub existing: Vec<ItemDraft>,
    pub misses: Vec<ItemDraft>,
    pub count: usize,
    pub ask: Option<Ask>,
}

fn flat<T>(r: Result<T, LlmError>) -> Result<T, String> {
    r.map_err(|e| e.to_string())
}

pub struct Jobs {
    sink: Sink,
    pending: usize,
}

impl Jobs {
    pub fn new(sink: impl Fn(JobResult) + Send + Sync + 'static) -> Self {
        Self {
            sink: Arc::new(sink),
            pending: 0,
        }
    }

    /// Jobs started whose reply has not been handled yet.
    pub fn pending(&self) -> usize {
        self.pending
    }

    /// Call once for every reply handled.
    pub fn handled(&mut self) {
        self.pending = self.pending.saturating_sub(1);
    }

    fn spawn(&mut self, f: impl FnOnce() -> JobResult + Send + 'static) {
        self.pending += 1;
        let sink = self.sink.clone();
        std::thread::spawn(move || {
            sink(f());
        });
    }

    pub fn generate(&mut self, llm: Arc<dyn Llm>, cfg: &Config, job: GenerateJob) {
        let GenerateJob {
            deck,
            deck_name,
            existing,
            misses,
            count,
            ask,
        } = job;
        let gen_cfg = cfg.generation.clone();
        self.spawn(move || {
            let req = GenRequest {
                deck_name: &deck_name,
                existing: &existing,
                misses: &misses,
                count,
            };
            let report = flat(generate::generate(llm.as_ref(), &req, &gen_cfg));
            JobResult::Generated {
                deck,
                deck_name,
                report,
                ask,
            }
        });
    }

    pub fn judge(&mut self, llm: Arc<dyn Llm>, ask: Ask, item: ItemDraft, given: String) {
        self.spawn(move || JobResult::Judged {
            ask,
            verdict: flat(generate::judge_answer(llm.as_ref(), &item, &given)),
        });
    }

    pub fn explain(&mut self, llm: Arc<dyn Llm>, ask: Ask, item: ItemDraft, given: String) {
        self.spawn(move || JobResult::Explained {
            ask,
            text: flat(generate::explain_wrong(llm.as_ref(), &item, &given)),
        });
    }

    pub fn test_connection(&mut self, cfg: LlmConfig) {
        self.spawn(move || JobResult::Connection(flat(OpenAiClient::new(cfg).list_models())));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::llm::FakeLlm;
    use std::sync::mpsc::channel;
    use std::time::Duration;

    fn draft() -> ItemDraft {
        crate::format::parse_deck("Q: q?\nA: a\n")
            .unwrap()
            .items
            .remove(0)
    }

    #[test]
    fn every_spawn_counts_until_its_reply_is_handled() {
        let (tx, rx) = channel();
        let mut jobs = Jobs::new(move |r| {
            let _ = tx.send(r);
        });
        let llm: Arc<dyn Llm> = Arc::new(FakeLlm::ok(["CORRECT", "because"]));
        assert_eq!(jobs.pending(), 0);
        jobs.judge(llm.clone(), Ask::Session(1), draft(), "a".into());
        jobs.explain(llm, Ask::Session(1), draft(), "a".into());
        jobs.test_connection(LlmConfig {
            base_url: "http://127.0.0.1:1/v1".into(),
            timeout_secs: 1,
            ..Default::default()
        });
        assert_eq!(jobs.pending(), 3);
        for _ in 0..3 {
            rx.recv_timeout(Duration::from_secs(5)).expect("a reply");
            jobs.handled();
        }
        assert_eq!(jobs.pending(), 0);
        jobs.handled();
        assert_eq!(jobs.pending(), 0, "never goes below zero");
    }

    #[test]
    fn a_reply_carries_the_ask_it_was_requested_with() {
        let (tx, rx) = channel();
        let mut jobs = Jobs::new(move |r| {
            let _ = tx.send(r);
        });
        let llm: Arc<dyn Llm> = Arc::new(FakeLlm::ok(["CORRECT"]));
        let ask = Ask::Question {
            session: 7,
            answered: 3,
        };
        jobs.judge(llm, ask, draft(), "a".into());
        let JobResult::Judged { ask: got, verdict } =
            rx.recv_timeout(Duration::from_secs(5)).unwrap()
        else {
            panic!("expected a verdict")
        };
        assert_eq!(got, ask);
        assert_eq!(verdict, Ok(Verdict::Correct));
    }
}
