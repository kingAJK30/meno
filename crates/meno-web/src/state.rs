//! Everything the server shares: the store, the config, the background jobs
//! and the study sessions in progress. Core is synchronous, so all of it sits
//! behind one lock and handlers take it on a blocking thread.

use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use chrono::Utc;
use meno_core::config::{Config, LlmConfig};
use meno_core::deckfile::Incoming;
use meno_core::endless::{Baseline, Improvement};
use meno_core::generate::Report;
use meno_core::ingest::{self, Extracted, NoteSource};
use meno_core::input::{KeyCode, KeyEvent, KeyModifiers};
use meno_core::llm::Llm;
use meno_core::model::{ItemDraft, Kind};
use meno_core::notes::NoteId;
use meno_core::schedule::Scheduler;
use meno_core::session::jobs::{
    plan_regeneration, request_generation, request_regeneration, Ask, JobResult, Jobs,
    Regeneration, Request,
};
use meno_core::session::run::{
    Feed, Mark, Phase, Questions, Run, RunEnv, RunKind, RunSettings, Signal, Step,
};
use meno_core::store::{DeckId, Item, ItemId, Source, Store};
use meno_core::study::{QueueOptions, ReviewInput, SessionSummary};

/// Builds the model client from config. Replaceable in tests.
pub type Factory = Box<dyn Fn(&LlmConfig) -> Arc<dyn Llm> + Send>;

/// The real model client, built from config.
pub fn default_factory() -> Factory {
    Box::new(|cfg| Arc::new(meno_core::llm::OpenAiClient::new(cfg.clone())))
}

/// Sessions nobody has touched for this long are forgotten.
const IDLE_LIMIT: Duration = Duration::from_secs(6 * 3600);

pub struct Notice {
    pub text: String,
    pub error: bool,
}

/// How a finished study session went.
pub struct Results {
    pub title: String,
    pub kind: RunKind,
    pub summary: SessionSummary,
    pub missed: Vec<Item>,
    pub deck_id: Option<DeckId>,
    /// New questions are still being written after this test.
    pub generating: bool,
    pub improvement: Option<Improvement>,
    pub generated_kept: usize,
}

pub enum Session {
    Run(Box<Run>),
    Done(Box<Results>),
}

struct Entry {
    session: Session,
    touched: Instant,
}

/// What the page should do after a session handled an event.
#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    Stay,
    Results,
    Leave(Option<DeckId>),
}

/// Text a model read from images, for the user to check before it is saved.
pub struct PendingNotes {
    pub deck: DeckId,
    pub notes: Vec<Extracted>,
    /// Questions to write once the review is over (a deck just made from notes).
    pub first_batch: Option<usize>,
}

pub struct Inner {
    pub store: Store,
    pub cfg: Config,
    pub config_path: Option<PathBuf>,
    scheduler: Scheduler,
    llm: Arc<dyn Llm>,
    factory: Factory,
    jobs: Jobs,
    inbox: Arc<Mutex<VecDeque<JobResult>>>,
    /// Image notes a model has read, waiting for the user to keep or drop them.
    pub pending_notes: Option<PendingNotes>,
    /// A deck file whose name is taken, waiting for replace-or-new.
    pub pending_import: Option<Incoming>,
    sessions: HashMap<String, Entry>,
    pub notice: Option<Notice>,
    pub conn_status: Option<String>,
    rng: fastrand::Rng,
}

/// The real host of a run: what a `RunEnv` is backed by on the server.
struct Host<'a> {
    store: &'a mut Store,
    scheduler: &'a Scheduler,
    jobs: &'a mut Jobs,
    llm: &'a Arc<dyn Llm>,
    cfg: &'a Config,
    notice: &'a mut Option<Notice>,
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
        match request_generation(
            self.store,
            self.jobs,
            self.llm,
            self.cfg,
            Request {
                deck,
                misses,
                count,
                ask: Some(ask),
            },
        ) {
            Ok(()) => true,
            Err(e) => {
                self.notify(e, true);
                false
            }
        }
    }

    fn notify(&mut self, text: String, error: bool) {
        *self.notice = Some(Notice { text, error });
    }
}

/// Which step of a question a run is on, for the forms that act on it.
pub fn step_code(run: &Run) -> u8 {
    match &run.phase {
        Phase::Waiting => 9,
        Phase::Active(a) => match a.step {
            Step::Answer(_) => 0,
            Step::Confidence(_) => 1,
            Step::Feedback(_) => 2,
            Step::Front => 3,
            Step::Back => 4,
        },
    }
}

/// Names the question and step a form was drawn for. A form that arrives
/// stamped for something else (a double click, a stale tab) is ignored, so it
/// cannot answer the next question by accident.
pub fn stamp(run: &Run) -> String {
    format!(
        "{}.{}.{}",
        run.answered(),
        step_code(run),
        run.item().map_or(0, |i| i.id)
    )
}

fn typed(s: &str) -> impl Iterator<Item = KeyEvent> + '_ {
    s.chars()
        .filter(|c| !c.is_control())
        .map(|c| KeyEvent::from(KeyCode::Char(c)))
}

pub type Fields = [(String, String)];

pub fn field<'a>(f: &'a Fields, name: &str) -> &'a str {
    f.iter()
        .rev()
        .find(|(k, _)| k == name)
        .map_or("", |(_, v)| v.as_str())
}

/// The keys a posted action stands for, or none if it does not fit where the
/// run is. The web front-end drives the same run model as the terminal.
fn keys_for(run: &Run, act: &str, f: &Fields) -> Vec<KeyEvent> {
    let step = step_code(run);
    let key = |c: char| vec![KeyEvent::from(KeyCode::Char(c))];
    let enter = KeyEvent::from(KeyCode::Enter);
    let ctrl = |c: char| vec![KeyEvent::new(KeyCode::Char(c), KeyModifiers::CONTROL)];
    match (act, step) {
        ("end", _) => vec![KeyEvent::from(KeyCode::Esc)],
        ("answer", 0) => {
            let Some(item) = run.item() else {
                return vec![];
            };
            let mut keys = Vec::new();
            match &item.draft.kind {
                Kind::Short { .. } => keys.extend(typed(field(f, "a"))),
                Kind::Cloze => {
                    for i in 0..item.draft.cloze_blanks().len() {
                        if i > 0 {
                            keys.push(KeyEvent::from(KeyCode::Tab));
                        }
                        keys.extend(typed(field(f, &format!("b{i}"))));
                    }
                }
                Kind::Choice { options } => {
                    let Some(i) = field(f, "c")
                        .parse::<usize>()
                        .ok()
                        .filter(|i| *i < options.len())
                    else {
                        return vec![];
                    };
                    keys.extend(std::iter::repeat_n(KeyEvent::from(KeyCode::Down), i));
                }
            }
            keys.push(enter);
            keys
        }
        ("giveup", 0) => ctrl('g'),
        ("flagq", 0) => ctrl('f'),
        ("conf1", 1) => key('1'),
        ("conf2", 1) => key('2'),
        ("conf3", 1) => key('3'),
        ("confskip", 1) => vec![enter],
        ("right", 2) => key('y'),
        ("wrong", 2) => key('n'),
        ("flag", 2 | 4) => key('x'),
        ("next", 2) => vec![enter],
        ("reveal", 3) => key(' '),
        ("g1", 4) => key('1'),
        ("g2", 4) => key('2'),
        ("g3", 4) => key('3'),
        ("g4", 4) => key('4'),
        _ => vec![],
    }
}

impl Inner {
    pub fn new(store: Store, cfg: Config, config_path: Option<PathBuf>, factory: Factory) -> Self {
        let inbox: Arc<Mutex<VecDeque<JobResult>>> = Arc::default();
        let sink = inbox.clone();
        let jobs = Jobs::new(move |r| {
            sink.lock().unwrap_or_else(|e| e.into_inner()).push_back(r);
        });
        Inner {
            scheduler: Scheduler::new(cfg.study.retention),
            llm: factory(&cfg.llm),
            store,
            cfg,
            config_path,
            factory,
            jobs,
            inbox,
            pending_notes: None,
            pending_import: None,
            sessions: HashMap::new(),
            notice: None,
            conn_status: None,
            rng: fastrand::Rng::new(),
        }
    }

    pub fn notify(&mut self, text: impl Into<String>, error: bool) {
        self.notice = Some(Notice {
            text: text.into(),
            error,
        });
    }

    /// Replace the configuration, and everything derived from it.
    pub fn set_config(&mut self, cfg: Config) {
        self.scheduler = Scheduler::new(cfg.study.retention);
        self.llm = (self.factory)(&cfg.llm);
        self.cfg = cfg;
    }

    /// Background jobs whose reply has not been handled yet.
    pub fn running_jobs(&self) -> usize {
        self.jobs.pending()
    }

    pub fn test_connection(&mut self) {
        self.conn_status = None;
        self.jobs.test_connection(self.cfg.llm.clone());
    }

    // ------------------------------------------------------------ sessions

    pub fn session(&self, id: &str) -> Option<&Session> {
        self.sessions.get(id).map(|e| &e.session)
    }

    /// Run `f` on a session's run with a host to act through.
    fn with_run<R>(
        &mut self,
        id: &str,
        f: impl FnOnce(&mut Run, &mut dyn RunEnv) -> R,
    ) -> Option<R> {
        let mut entry = self.sessions.remove(id)?;
        let out = match &mut entry.session {
            Session::Run(run) => {
                let mut host = Host {
                    store: &mut self.store,
                    scheduler: &self.scheduler,
                    jobs: &mut self.jobs,
                    llm: &self.llm,
                    cfg: &self.cfg,
                    notice: &mut self.notice,
                };
                Some(f(run, &mut host))
            }
            Session::Done(_) => None,
        };
        entry.touched = Instant::now();
        self.sessions.insert(id.to_string(), entry);
        out
    }

    fn insert(&mut self, session: Session) -> String {
        let now = Instant::now();
        self.sessions
            .retain(|_, e| now.duration_since(e.touched) < IDLE_LIMIT);
        let id = format!("{:016x}{:016x}", self.rng.u64(..), self.rng.u64(..));
        self.sessions.insert(
            id.clone(),
            Entry {
                session,
                touched: now,
            },
        );
        id
    }

    fn begin(
        &mut self,
        kind: RunKind,
        title: String,
        deck_id: Option<DeckId>,
        decks: &[DeckId],
        questions: Questions,
    ) -> Result<String, String> {
        let session = self
            .store
            .start_session(kind.review_mode(), decks, Utc::now())
            .map_err(|e| e.to_string())?;
        let mut host = Host {
            store: &mut self.store,
            scheduler: &self.scheduler,
            jobs: &mut self.jobs,
            llm: &self.llm,
            cfg: &self.cfg,
            notice: &mut self.notice,
        };
        let (run, signal) = Run::start(kind, title, deck_id, session, questions, &mut host);
        let id = self.insert(Session::Run(Box::new(run)));
        self.settle(&id, signal);
        Ok(id)
    }

    pub fn start_test(&mut self, deck: DeckId, tag: Option<String>) -> Result<String, String> {
        let name = self.deck_name(deck)?;
        let items = self
            .store
            .test_items(
                &[deck],
                tag.as_deref(),
                self.cfg.study.test_length,
                &mut self.rng,
            )
            .map_err(|e| e.to_string())?;
        if items.is_empty() {
            return Err(match tag {
                Some(t) => format!("No questions tagged \"{t}\""),
                None => "This deck has no questions to test".into(),
            });
        }
        self.begin(
            RunKind::Test,
            format!("Test: {name}"),
            Some(deck),
            &[deck],
            Questions::fixed(items),
        )
    }

    /// Flashcards over `decks`; `None` studies every deck.
    pub fn start_cards(&mut self, decks: Option<Vec<DeckId>>) -> Result<String, String> {
        let (decks, title) = match decks {
            Some(d) if d.len() == 1 => (d.clone(), self.deck_name(d[0])?),
            Some(d) => (d, "selected decks".into()),
            None => (
                self.store
                    .decks()
                    .map_err(|e| e.to_string())?
                    .into_iter()
                    .map(|d| d.id)
                    .collect(),
                "all decks".into(),
            ),
        };
        let opts = QueueOptions {
            new_per_deck: self.cfg.study.new_per_deck,
            interleave: self.cfg.study.interleave,
        };
        let items = self
            .store
            .study_queue(&decks, Utc::now(), &opts)
            .map_err(|e| e.to_string())?;
        if items.is_empty() {
            return Err("Nothing due. Come back later, or add more questions.".into());
        }
        let deck_id = (decks.len() == 1).then(|| decks[0]);
        self.begin(
            RunKind::Cards,
            format!("Flashcards: {title}"),
            deck_id,
            &decks,
            Questions::fixed(items),
        )
    }

    pub fn start_endless(&mut self, deck: DeckId) -> Result<String, String> {
        let name = self.deck_name(deck)?;
        let pool = self
            .store
            .endless_pool(&[deck], Utc::now(), &mut self.rng)
            .map_err(|e| e.to_string())?;
        if pool.is_empty() {
            return Err("This deck has no questions to start from".into());
        }
        let feed = Feed::new(pool, fastrand::Rng::with_seed(self.rng.u64(..)));
        self.begin(
            RunKind::Endless,
            format!("Endless: {name}"),
            Some(deck),
            &[deck],
            Questions::Stream(Box::new(feed)),
        )
    }

    fn deck_name(&self, deck: DeckId) -> Result<String, String> {
        match self.store.deck(deck) {
            Ok(Some(d)) => Ok(d.name),
            Ok(None) => Err("No such deck".into()),
            Err(e) => Err(e.to_string()),
        }
    }

    /// Ask the model for new questions for a deck, with no session waiting for them.
    pub fn generate_for_deck(
        &mut self,
        deck: DeckId,
        misses: Vec<ItemDraft>,
    ) -> Result<(), String> {
        let count = self.cfg.generation.count;
        if count == 0 {
            return Err("Question generation is off (set \"Questions per test\" above 0)".into());
        }
        request_generation(
            &self.store,
            &mut self.jobs,
            &self.llm,
            &self.cfg,
            Request {
                deck,
                misses,
                count,
                ask: None,
            },
        )
    }

    /// What regenerating a deck would replace, to ask before doing it.
    pub fn regeneration_plan(&self, deck: DeckId) -> Result<Regeneration, String> {
        plan_regeneration(&self.store, deck, &self.cfg)
    }

    /// Replace a deck's questions with a fresh set written from its notes. The
    /// old ones go only when the new ones arrive.
    pub fn regenerate_deck(&mut self, deck: DeckId) -> Result<Regeneration, String> {
        if self.jobs.pending() > 0 {
            return Err("Notes or questions are still being written. Wait for that to finish, then regenerate".into());
        }
        request_regeneration(&self.store, &mut self.jobs, &self.llm, &self.cfg, deck)
    }

    // -------------------------------------------------------------- events

    /// Apply a posted action to a session.
    pub fn act(&mut self, id: &str, fields: &Fields) -> Option<Outcome> {
        let act = match field(fields, "act") {
            "" => "answer",
            a => a,
        }
        .to_string();
        let keys = match self.session(id)? {
            Session::Run(run) => {
                let stale = fields.iter().any(|(k, v)| k == "n" && *v != stamp(run));
                if stale && act != "end" {
                    return Some(Outcome::Stay);
                }
                keys_for(run, &act, fields)
            }
            Session::Done(_) => return Some(Outcome::Results),
        };
        for key in keys {
            let signal = self.with_run(id, |run, env| run.on_key(key, env))?;
            let outcome = self.settle(id, signal);
            if outcome != Outcome::Stay {
                return Some(outcome);
            }
        }
        Some(Outcome::Stay)
    }

    /// Time passes for a session: auto-advance, and asking again for questions.
    pub fn tick(&mut self, id: &str) -> Option<Outcome> {
        if let Session::Done(_) = self.session(id)? {
            return Some(Outcome::Results);
        }
        let signal = self.with_run(id, |run, env| run.on_tick(Instant::now(), env))?;
        Some(self.settle(id, signal))
    }

    fn settle(&mut self, id: &str, signal: Signal) -> Outcome {
        match signal {
            Signal::Continue => Outcome::Stay,
            // The page asked the learner before sending "end".
            Signal::Finish | Signal::ConfirmEnd => self.finish_run(id),
            Signal::Leave => {
                let deck = match self.session(id) {
                    Some(Session::Run(run)) => run.deck_id,
                    _ => None,
                };
                self.sessions.remove(id);
                Outcome::Leave(deck)
            }
        }
    }

    fn finish_run(&mut self, id: &str) -> Outcome {
        let Some(Entry {
            session: Session::Run(run),
            ..
        }) = self.sessions.remove(id)
        else {
            return Outcome::Stay;
        };
        let deck_id = run.deck_id;
        let (improvement, generated_kept) = (run.improvement(), run.generated_kept());
        let summary = self.store.finish_session(run.session, Utc::now());
        let missed = match &improvement {
            Some(imp) => self.store.items_by_ids(&imp.still_wrong),
            None => self.store.missed_items(run.session),
        };
        let (summary, missed) = match (summary, missed) {
            (Ok(s), Ok(m)) => (s, m),
            (Err(e), _) => {
                self.notify(e.to_string(), true);
                return Outcome::Leave(deck_id);
            }
            (_, Err(e)) => {
                self.notify(e.to_string(), true);
                return Outcome::Leave(deck_id);
            }
        };
        if run.answered() == 0 {
            return Outcome::Leave(deck_id);
        }
        let count = self.cfg.generation.count;
        let generating = match deck_id {
            Some(deck) if run.kind.generates_when_finished() && count > 0 => {
                let misses = missed.iter().map(|i| i.draft.clone()).collect();
                match self.generate_for_deck(deck, misses) {
                    Ok(()) => true,
                    Err(e) => {
                        self.notify(e, true);
                        false
                    }
                }
            }
            _ => false,
        };
        self.sessions.insert(
            id.to_string(),
            Entry {
                session: Session::Done(Box::new(Results {
                    title: run.title.clone(),
                    kind: run.kind,
                    summary,
                    missed,
                    deck_id,
                    generating,
                    improvement,
                    generated_kept,
                })),
                touched: Instant::now(),
            },
        );
        Outcome::Results
    }

    // ------------------------------------------------------------- replies

    /// Route every finished background job to whoever asked for it.
    pub fn pump(&mut self) {
        loop {
            let job = self
                .inbox
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .pop_front();
            let Some(job) = job else { return };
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
                // Notes are read while the request waits, so this is never queued.
                JobResult::Extracted { .. } => {}
                JobResult::Judged { ask, verdict } => {
                    if let Some(id) = self.asker(&ask) {
                        self.with_run(&id, |run, env| run.on_judged(verdict, env));
                    }
                }
                JobResult::Explained { ask, text } => {
                    if let Some(id) = self.asker(&ask) {
                        self.with_run(&id, |run, _| run.on_explained(text));
                    }
                }
                JobResult::Connection(result) => self.on_connection(result),
            }
        }
    }

    /// The session a reply is for, if it is still wanted.
    fn asker(&self, ask: &Ask) -> Option<String> {
        self.sessions.iter().find_map(|(id, e)| match &e.session {
            Session::Run(run) if run.wants(ask) => Some(id.clone()),
            _ => None,
        })
    }

    fn on_generated(
        &mut self,
        deck: DeckId,
        deck_name: String,
        report: Result<Report, String>,
        notes: Vec<Option<NoteId>>,
        ask: Option<Ask>,
        replacing: Vec<ItemId>,
    ) {
        for e in self.sessions.values_mut() {
            if let Session::Done(r) = &mut e.session {
                r.generating = false;
            }
        }
        let live = ask.and_then(|a| self.asker(&a));
        match (report, live) {
            (Err(e), Some(id)) => {
                self.with_run(&id, |run, env| run.generation_failed(&e, env));
            }
            (Err(e), None) if !replacing.is_empty() => self.notify(
                format!(
                    "Couldn't write new questions, so your deck is unchanged. {}",
                    meno_core::friendly::from_text_or_self(&e)
                ),
                true,
            ),
            (Err(e), None) => self.notify(
                format!(
                    "Couldn't write questions: {}",
                    meno_core::friendly::from_text_or_self(&e)
                ),
                true,
            ),
            (Ok(report), Some(id)) => {
                let added = self.insert_generated(deck, &report.accepted, &notes);
                if let Some(signal) =
                    self.with_run(&id, |run, env| run.generation_arrived(added, env))
                {
                    self.settle(&id, signal);
                }
            }
            (Ok(report), None) => {
                if !replacing.is_empty() && report.accepted.is_empty() {
                    // Nothing to replace them with: keep what the deck has.
                    self.notify(
                        "Couldn't write new questions, so your deck is unchanged".to_string(),
                        true,
                    );
                    return;
                }
                let added = self.insert_generated(deck, &report.accepted, &notes);
                if replacing.is_empty() {
                    self.notify(
                        format!("Added {} questions to \"{deck_name}\"", added.len()),
                        false,
                    );
                } else {
                    // The new ones are stored first, so a failure here loses nothing.
                    let removed = match self.store.delete_unflagged_items(&replacing) {
                        Ok(n) => n,
                        Err(e) => {
                            self.notify(e.to_string(), true);
                            0
                        }
                    };
                    self.notify(
                        format!(
                            "Rebuilt \"{deck_name}\": {removed} questions replaced with {} new ones",
                            added.len()
                        ),
                        false,
                    );
                }
            }
        }
    }

    fn insert_generated(
        &mut self,
        deck: DeckId,
        accepted: &[ItemDraft],
        notes: &[Option<NoteId>],
    ) -> Vec<Item> {
        let mut added = Vec::new();
        for (i, draft) in accepted.iter().enumerate() {
            let note = notes.get(i).copied().flatten();
            match self.store.add_item(deck, draft, Source::Ai).and_then(|id| {
                self.store.link_item_to_note(id, note)?;
                self.store.item(id)
            }) {
                Ok(Some(item)) => added.push(item),
                Ok(None) => {}
                Err(e) => self.notify(e.to_string(), true),
            }
        }
        added
    }

    fn on_connection(&mut self, result: Result<Vec<String>, String>) {
        self.conn_status = Some(meno_core::friendly::connection_result(
            &result,
            &self.cfg.llm.model,
        ));
    }

    /// Whether a session's page needs to keep asking for updates, and how often.
    pub fn poll_ms(&self, id: &str) -> Option<u32> {
        match self.session(id)? {
            Session::Done(r) => r.generating.then_some(1000),
            Session::Run(run) => match &run.phase {
                Phase::Waiting => Some(1000),
                Phase::Active(a) => match &a.step {
                    Step::Feedback(fb) => {
                        if fb.mark == Mark::Judging
                            || fb.explanation == meno_core::session::run::Explanation::Pending
                        {
                            Some(1000)
                        } else if run.kind == RunKind::Endless
                            && self.cfg.study.endless_auto_advance_ms > 0
                            && fb.mark == Mark::Decided(true)
                        {
                            Some(300)
                        } else {
                            None
                        }
                    }
                    _ => None,
                },
            },
        }
    }
}

/// The shared handle handlers hold.
#[derive(Clone)]
pub struct Shared(Arc<Mutex<Inner>>);

impl Shared {
    pub fn new(inner: Inner) -> Self {
        Shared(Arc::new(Mutex::new(inner)))
    }

    /// Run `f` with the state, on a blocking thread, after delivering any
    /// finished background jobs.
    pub async fn with<R: Send + 'static>(
        &self,
        f: impl FnOnce(&mut Inner) -> R + Send + 'static,
    ) -> R {
        let me = self.0.clone();
        tokio::task::spawn_blocking(move || {
            let mut g = me.lock().unwrap_or_else(|e| e.into_inner());
            g.pump();
            f(&mut g)
        })
        .await
        .expect("handler panicked")
    }
}

// ------------------------------------------------------------------- notes

/// What happened to a batch of uploaded notes.
pub struct NotesReport {
    pub added: usize,
    pub failed: Vec<String>,
    pub warnings: Vec<String>,
    /// Image notes are waiting for the user to check them.
    pub review: bool,
}

impl Inner {
    fn vision(&self) -> Option<Arc<dyn Llm>> {
        self.cfg.llm.vision().map(|c| (self.factory)(&c))
    }

    /// Make a deck from uploaded notes. The deck is only kept if at least one
    /// note could be read (or an image note is waiting for review).
    pub fn create_deck_from_notes(
        &mut self,
        name: &str,
        files: Vec<NoteSource>,
    ) -> Result<(DeckId, NotesReport), String> {
        let name = name.trim();
        if name.is_empty() {
            return Err("Give the deck a name".into());
        }
        if files.is_empty() {
            return Err("Choose at least one notes file".into());
        }
        let deck = self
            .store
            .import_deck(&meno_core::model::DeckDraft {
                name: name.to_string(),
                ..Default::default()
            })
            .map_err(|e| e.to_string())?;
        let first = Some(self.cfg.generation.first_batch);
        let report = self.take_notes(deck, files, first);
        if report.added == 0 && !report.review {
            let _ = self.store.delete_deck(deck);
            return Err(report.failed.join("; "));
        }
        Ok((deck, report))
    }

    /// Read uploaded notes into a deck. Text notes are saved; image notes wait
    /// for review. `first_batch` writes questions once nothing is waiting.
    pub fn take_notes(
        &mut self,
        deck: DeckId,
        files: Vec<NoteSource>,
        first_batch: Option<usize>,
    ) -> NotesReport {
        let kit = ingest::ReaderKit::new(&self.cfg, self.vision());
        let batch = ingest::extract_all(&files, &kit.readers());
        let added = ingest::store_batch(&mut self.store, deck, batch);
        let review = !added.to_confirm.is_empty();
        if review {
            self.pending_notes = Some(PendingNotes {
                deck,
                notes: added.to_confirm,
                first_batch,
            });
        } else {
            self.write_first_batch(deck, first_batch);
        }
        NotesReport {
            added: added.stored.len(),
            failed: added.failed,
            warnings: added.warnings,
            review,
        }
    }

    /// Keep the image notes at these positions, drop the rest, and move on.
    pub fn finish_note_review(&mut self, keep: &[usize]) -> Option<DeckId> {
        let pending = self.pending_notes.take()?;
        let mut kept = 0;
        for (i, note) in pending.notes.iter().enumerate() {
            if keep.contains(&i) {
                match ingest::add_note(&mut self.store, pending.deck, note) {
                    Ok(_) => kept += 1,
                    Err(e) => self.notify(e.to_string(), true),
                }
            }
        }
        if kept == 0 && pending.first_batch.is_some() {
            let has = self
                .store
                .notes(pending.deck)
                .map(|n| !n.is_empty())
                .unwrap_or(false);
            if !has {
                self.notify("No notes were kept, so no questions were written", true);
                return Some(pending.deck);
            }
        }
        self.write_first_batch(pending.deck, pending.first_batch);
        Some(pending.deck)
    }

    fn write_first_batch(&mut self, deck: DeckId, count: Option<usize>) {
        let Some(count) = count else { return };
        let has_notes = self
            .store
            .notes(deck)
            .map(|n| !n.is_empty())
            .unwrap_or(false);
        if !has_notes {
            return;
        }
        let made = request_generation(
            &self.store,
            &mut self.jobs,
            &self.llm,
            &self.cfg,
            Request {
                deck,
                misses: Vec::new(),
                count,
                ask: None,
            },
        );
        if let Err(e) = made {
            self.notify(e, true);
        }
    }
}
