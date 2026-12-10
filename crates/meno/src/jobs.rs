//! Background work. Anything that talks to the model runs on its own thread
//! and reports back through the event channel, so the UI never blocks.

use std::sync::mpsc::Sender;
use std::sync::Arc;

use meno_core::config::{Config, LlmConfig};
use meno_core::generate::{self, GenRequest, Report};
use meno_core::grade::Verdict;
use meno_core::llm::{Llm, OpenAiClient};
use meno_core::model::ItemDraft;
use meno_core::store::DeckId;
use meno_core::study::SessionId;
use ratatui::crossterm::event::KeyEvent;

#[derive(Debug)]
pub enum JobResult {
    Generated {
        deck: DeckId,
        deck_name: String,
        report: Result<Report, String>,
        /// The endless session that asked for these, if any: its stream gets them.
        session: Option<SessionId>,
    },
    Judged {
        token: u64,
        verdict: Result<Verdict, String>,
    },
    Explained {
        token: u64,
        text: Result<String, String>,
    },
    Connection(Result<Vec<String>, String>),
}

#[derive(Debug)]
pub enum Event {
    Key(KeyEvent),
    Resize,
    /// A steady heartbeat; carries the time so timing logic is testable.
    Tick(std::time::Instant),
    Job(JobResult),
}

/// Builds the model client from config. Replaceable in tests.
pub type LlmFactory = Box<dyn Fn(&LlmConfig) -> Arc<dyn Llm>>;

pub fn default_factory() -> LlmFactory {
    Box::new(|cfg| Arc::new(OpenAiClient::new(cfg.clone())))
}

#[derive(Clone)]
pub struct Jobs {
    tx: Sender<Event>,
}

impl Jobs {
    pub fn new(tx: Sender<Event>) -> Self {
        Self { tx }
    }

    fn spawn(&self, f: impl FnOnce() -> JobResult + Send + 'static) {
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(Event::Job(f()));
        });
    }

    pub fn generate(&self, llm: Arc<dyn Llm>, cfg: &Config, job: GenerateJob) {
        let GenerateJob {
            deck,
            deck_name,
            existing,
            misses,
            count,
            session,
        } = job;
        let gen_cfg = cfg.generation.clone();
        self.spawn(move || {
            let req = GenRequest {
                deck_name: &deck_name,
                existing: &existing,
                misses: &misses,
                count,
            };
            let report =
                generate::generate(llm.as_ref(), &req, &gen_cfg).map_err(|e| e.to_string());
            JobResult::Generated {
                deck,
                deck_name,
                report,
                session,
            }
        });
    }

    pub fn judge(&self, llm: Arc<dyn Llm>, token: u64, item: ItemDraft, given: String) {
        self.spawn(move || JobResult::Judged {
            token,
            verdict: generate::judge_answer(llm.as_ref(), &item, &given).map_err(|e| e.to_string()),
        });
    }

    pub fn explain(&self, llm: Arc<dyn Llm>, token: u64, item: ItemDraft, given: String) {
        self.spawn(move || JobResult::Explained {
            token,
            text: generate::explain_wrong(llm.as_ref(), &item, &given).map_err(|e| e.to_string()),
        });
    }

    pub fn test_connection(&self, cfg: LlmConfig) {
        self.spawn(move || {
            JobResult::Connection(
                OpenAiClient::new(cfg)
                    .list_models()
                    .map_err(|e| e.to_string()),
            )
        });
    }
}

/// What to generate, and from what.
pub struct GenerateJob {
    pub deck: DeckId,
    pub deck_name: String,
    pub existing: Vec<ItemDraft>,
    pub misses: Vec<ItemDraft>,
    pub count: usize,
    pub session: Option<SessionId>,
}
