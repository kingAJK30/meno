//! Everything the server shares: the store, the config, the background jobs
//! and the study sessions in progress. Core is synchronous, so all of it sits
//! behind one lock and handlers take it on a blocking thread.

use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use meno_core::config::{Config, LlmConfig};
use meno_core::deckfile::Incoming;
use meno_core::ingest::{self, NoteSource};
use meno_core::input::{KeyCode, KeyEvent, KeyModifiers};
use meno_core::llm::Llm;
use meno_core::model::{ItemDraft, Kind};
use meno_core::schedule::Scheduler;
use meno_core::session::desk::{self, Desk, Plan};
use meno_core::session::intake::{Intake, Next};
use meno_core::session::jobs::{
    plan_regeneration, request_generation, request_regeneration, Ask, JobResult, Jobs,
    Regeneration, Request,
};
use meno_core::session::run::{Mark, Phase, Run, RunEnv, RunKind, Signal, Step};
use meno_core::session::settle::{settle, Delivery, Generation};
use meno_core::store::{DeckId, ItemId, Store};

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

pub use meno_core::session::desk::Results;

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
    /// The learner asked to edit this question mid-session.
    Edit(ItemId),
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
    pub pending_notes: Option<Intake>,
    /// Further batches of image notes, waiting behind `pending_notes`.
    review_queue: VecDeque<Intake>,
    /// Batches of notes being read in the background right now.
    reading: usize,
    /// Decks made for notes that are still being read; one whose notes turn out
    /// to be unreadable is removed again.
    new_decks: std::collections::HashSet<DeckId>,
    /// A deck file whose name is taken, waiting for replace-or-new.
    pub pending_import: Option<Incoming>,
    sessions: HashMap<String, Entry>,
    pub notice: Option<Notice>,
    pub conn_status: Option<String>,
    /// Why the AI model cannot be used, from the last connection test.
    pub model_problem: Option<String>,
    rng: fastrand::Rng,
}

/// 64 bits that nobody can predict: the standard library keys its hash maps
/// with randomness from the operating system, and hashing a changing value
/// with such a key gives output that cannot be worked out from earlier ones.
/// (The session id is what addresses a study page, so it must not come from
/// the simple generator the rest of the app shuffles questions with.)
pub(crate) fn unguessable() -> u64 {
    use std::hash::{BuildHasher, Hasher};
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let mut h = std::collections::hash_map::RandomState::new().build_hasher();
    h.write_u64(COUNTER.fetch_add(1, Ordering::Relaxed));
    h.write_u128(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos()),
    );
    h.finish()
}

/// Which step of a question a run is on, for the forms that act on it.
pub fn step_code(run: &Run) -> u8 {
    match &run.phase {
        Phase::Waiting => 9,
        Phase::Active(a) => match a.step {
            Step::Answer(_) => 0,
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

/// Actions the run takes as calls rather than as keys.
pub(crate) fn handled_directly(act: &str) -> bool {
    matches!(act, "unclear" | "followup")
}

/// The keys a posted action stands for, or none if it does not fit where the
/// run is. The web front-end drives the same run model as the terminal.
pub(crate) fn keys_for(run: &Run, act: &str, f: &Fields) -> Vec<KeyEvent> {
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
        ("right", 2) => key('y'),
        ("wrong", 2) => key('n'),
        ("edit", 2 | 4) => key('e'),
        ("delete", 2 | 4) => key('d'),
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
            review_queue: VecDeque::new(),
            reading: 0,
            new_decks: Default::default(),
            pending_import: None,
            sessions: HashMap::new(),
            notice: None,
            conn_status: None,
            model_problem: None,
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

    /// A question edited and saved while a session was showing it: the session
    /// takes the new text.
    pub fn item_edited(&mut self, id: &str, item: ItemId, draft: ItemDraft) {
        self.with_run(id, |run, _| run.item_edited(item, draft));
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
                let notice = &mut self.notice;
                let mut say = |text: String, error: bool| *notice = Some(Notice { text, error });
                let mut desk = Desk {
                    store: &mut self.store,
                    scheduler: &self.scheduler,
                    jobs: &mut self.jobs,
                    llm: &self.llm,
                    cfg: &self.cfg,
                    say: &mut say,
                };
                Some(f(run, &mut desk))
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
        let id = format!("{:016x}{:016x}", unguessable(), unguessable());
        self.sessions.insert(
            id.clone(),
            Entry {
                session,
                touched: now,
            },
        );
        id
    }

    /// Run `f` with the desk that backs a study session (notices go to the page).
    fn with_desk<R>(&mut self, f: impl FnOnce(&mut Desk) -> R) -> R {
        let notice = &mut self.notice;
        let mut say = |text: String, error: bool| *notice = Some(Notice { text, error });
        let mut desk = Desk {
            store: &mut self.store,
            scheduler: &self.scheduler,
            jobs: &mut self.jobs,
            llm: &self.llm,
            cfg: &self.cfg,
            say: &mut say,
        };
        f(&mut desk)
    }

    fn begin(&mut self, plan: Result<Plan, String>) -> Result<String, String> {
        let (run, signal) = self.with_desk(|desk| desk.begin(plan?))?;
        let id = self.insert(Session::Run(Box::new(run)));
        self.settle(&id, signal);
        Ok(id)
    }

    /// Flashcards over `decks`; `None` studies every deck.
    pub fn start_cards(&mut self, decks: Option<Vec<DeckId>>) -> Result<String, String> {
        let plan = desk::plan_cards(&self.store, &self.cfg, decks);
        self.begin(plan)
    }

    pub fn start_endless(&mut self, deck: DeckId) -> Result<String, String> {
        let plan = desk::plan_endless(&self.store, &mut self.rng, deck);
        self.begin(plan)
    }

    /// Ask the model for new questions for a deck, with no session waiting for them.
    pub fn generate_for_deck(
        &mut self,
        deck: DeckId,
        misses: Vec<ItemDraft>,
    ) -> Result<(), String> {
        // Asking for more questions by hand works even when automatic writing
        // is turned off in the config file.
        let count = match self.cfg.generation.count {
            0 => 5,
            n => n,
        };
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
                if handled_directly(&act) {
                    let text = field(fields, "q").to_string();
                    let signal = self.with_run(id, move |run, env| {
                        if act == "unclear" {
                            run.mark_unclear(env)
                        } else {
                            run.ask_followup(&text, env);
                            Signal::Continue
                        }
                    })?;
                    return Some(self.settle(id, signal));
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
            Signal::Edit(item) => Outcome::Edit(item),
            // The page has its own box for the question.
            Signal::Followup | Signal::Critique => Outcome::Stay,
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
        match self.with_desk(|desk| desk.finish(&run)) {
            Ok(Some(results)) => {
                self.sessions.insert(
                    id.to_string(),
                    Entry {
                        session: Session::Done(Box::new(results)),
                        touched: Instant::now(),
                    },
                );
                Outcome::Results
            }
            Ok(None) => Outcome::Leave(deck_id),
            Err(e) => {
                self.notify(e, true);
                Outcome::Leave(deck_id)
            }
        }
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
                JobResult::Generated { done, ask } => self.on_generated(done, ask),
                JobResult::Extracted {
                    deck,
                    batch,
                    first_batch,
                } => self.on_extracted(deck, batch, first_batch),
                JobResult::Crashed(what) => {
                    eprintln!("meno-web: a background job failed: {what}");
                    self.reading = 0;
                    self.new_decks.clear();
                    self.notify(
                        "Something went wrong in the background, so that work was dropped. What you had is unchanged; try again.",
                        true,
                    );
                }
                JobResult::Judged { ask, verdict } => {
                    if let Some(id) = self.asker(&ask) {
                        self.with_run(&id, |run, env| run.on_judged(verdict, env));
                    }
                }
                JobResult::Explained { ask, correct, text } => {
                    if let Some(id) = self.asker(&ask) {
                        self.with_run(&id, |run, _| run.on_explained(text, correct));
                    }
                }
                JobResult::FollowedUp { ask, text } => {
                    if let Some(id) = self.asker(&ask) {
                        self.with_run(&id, |run, _| run.on_followup(text));
                    }
                }
                JobResult::Reworded { item, draft } => {
                    match meno_core::session::settle::apply_reword(&mut self.store, item, draft) {
                        Ok(Some(draft)) => {
                            let ids: Vec<String> = self.sessions.keys().cloned().collect();
                            for id in ids {
                                let d = draft.clone();
                                self.with_run(&id, |run, _| run.item_edited(item, d));
                            }
                        }
                        Ok(None) => {}
                        Err(_) => self.notify(
                            "Couldn't reword the unclear question; it stays out of your sessions until you edit it",
                            true,
                        ),
                    }
                }
                JobResult::Connection(result) => self.on_connection(result),
                // Merging categories is done from the terminal app.
                JobResult::Consolidated { .. } | JobResult::Proposed { .. } | JobResult::Refiled { .. } => {}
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

    fn on_generated(&mut self, done: Generation, ask: Option<Ask>) {
        let live = ask.and_then(|a| self.asker(&a));
        let settled = settle(&mut self.store, done, live.is_some());
        match (settled.outcome, live) {
            (Delivery::ForRun(added), Some(id)) => {
                if let Some(signal) =
                    self.with_run(&id, |run, env| run.generation_arrived(added, env))
                {
                    self.settle(&id, signal);
                }
            }
            (Delivery::RunFailed(e), Some(id)) => {
                self.with_run(&id, |run, env| run.generation_failed(&e, env));
            }
            (Delivery::Told { message, error }, _) => self.notify(message, error),
            // A run is only "live" when it is Some, and the other outcomes
            // are only produced for a live run.
            (_, None) => {}
        }
        if let Some(why) = settled.save_failed {
            self.notify(why, true);
        }
    }

    fn on_connection(&mut self, result: Result<Vec<String>, String>) {
        let outcome = meno_core::friendly::connection_result(&result, &self.cfg.llm.model);
        self.conn_status = Some(
            outcome
                .clone()
                .err()
                .unwrap_or_else(|| "Connected ✓".into()),
        );
        self.model_problem = outcome.err();
    }

    /// Whether a session's page needs to keep asking for updates, and how often.
    pub fn poll_ms(&self, id: &str) -> Option<u32> {
        match self.session(id)? {
            Session::Done(_) => None,
            Session::Run(run) => match &run.phase {
                Phase::Waiting => Some(1000),
                Phase::Active(a) => match &a.step {
                    Step::Feedback(fb) => {
                        if fb.mark == Mark::Judging
                            || fb.explanation == meno_core::session::run::Explanation::Pending
                            || fb.followups.last().is_some_and(|f| f.answer.is_none())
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

/// How many batches of notes may be read at once. Reading is the heaviest thing
/// the server does (OCR on every core, or a slow image model), so a pile of
/// uploads is refused instead of piled up.
const MAX_READING: usize = 2;

impl Inner {
    fn vision(&self) -> Option<Arc<dyn Llm>> {
        self.cfg.llm.vision().map(|c| (self.factory)(&c))
    }

    /// Whether anything is being worked on in the background (reading notes,
    /// writing questions): the page asks, and refreshes itself when it stops.
    pub fn busy(&self) -> bool {
        self.jobs.pending() > 0
    }

    /// Whether image notes are waiting for the user to check them.
    pub fn review_waiting(&self) -> bool {
        self.pending_notes.is_some()
    }

    fn can_read_more(&self) -> Result<(), String> {
        if self.reading >= MAX_READING {
            return Err(
                "Still reading the notes you added. Wait for that to finish, then add more.".into(),
            );
        }
        Ok(())
    }

    /// Make a deck from uploaded notes. The deck exists at once and the notes
    /// are read in the background, so nothing waits on a slow file; if none of
    /// them can be read the deck is removed again (see `on_extracted`).
    pub fn create_deck_from_notes(
        &mut self,
        name: &str,
        files: Vec<NoteSource>,
    ) -> Result<DeckId, String> {
        let name = name.trim();
        if name.is_empty() {
            return Err("Give the deck a name".into());
        }
        if files.is_empty() {
            return Err("Choose at least one notes file".into());
        }
        self.can_read_more()?;
        let deck = self
            .store
            .import_deck(&meno_core::model::DeckDraft {
                name: name.to_string(),
                ..Default::default()
            })
            .map_err(|e| e.to_string())?;
        self.new_decks.insert(deck);
        let first = Some(self.cfg.generation.first_batch);
        self.read_notes(deck, files, first);
        Ok(deck)
    }

    /// Start reading uploaded notes into a deck, in the background. Text notes
    /// are saved when they are read; image notes then wait for review.
    pub fn take_notes(&mut self, deck: DeckId, files: Vec<NoteSource>) -> Result<(), String> {
        self.can_read_more()?;
        let first = meno_core::session::jobs::batch_for_added_notes(&self.store, &self.cfg, deck);
        self.read_notes(deck, files, first);
        Ok(())
    }

    fn read_notes(&mut self, deck: DeckId, files: Vec<NoteSource>, first_batch: Option<usize>) {
        let kit = ingest::ReaderKit::new(&self.cfg, self.vision());
        self.jobs.extract_notes(kit, deck, files, first_batch);
        self.reading += 1;
    }

    /// The background read finished: save the text notes, hold the image notes
    /// for review, and write the first questions once nothing is waiting.
    fn on_extracted(
        &mut self,
        deck: DeckId,
        batch: Vec<Result<ingest::Extracted, String>>,
        first_batch: Option<usize>,
    ) {
        self.reading = self.reading.saturating_sub(1);
        let fresh = self.new_decks.remove(&deck);
        let (intake, report) = Intake::add(&mut self.store, deck, batch, first_batch);
        if fresh && report.added == 0 && intake.current().is_none() {
            // Nothing could be read for a deck made just for these notes.
            let _ = self.store.delete_deck(deck);
            let why = report.failed.join("; ");
            self.notify(
                if why.is_empty() {
                    "None of those files could be read, so the deck was not kept".to_string()
                } else {
                    why
                },
                true,
            );
            return;
        }
        if let Some((text, problem)) = report.say() {
            self.notify(text, problem);
        }
        if intake.current().is_some() {
            if self.pending_notes.is_none() {
                self.pending_notes = Some(intake);
            } else {
                self.review_queue.push_back(intake);
            }
        } else {
            self.write_first_batch(intake);
        }
    }

    /// Keep the image notes at these positions, drop the rest, and move on.
    pub fn finish_note_review(&mut self, keep: &[usize]) -> Option<DeckId> {
        let mut intake = self.pending_notes.take()?;
        let deck = intake.deck();
        let mut position = 0;
        while intake.current().is_some() {
            if let Err(e) = intake.decide(&mut self.store, keep.contains(&position)) {
                self.notify(e, true);
            }
            position += 1;
        }
        if !self.write_first_batch(intake) {
            self.notify("No notes were kept, so no questions were written", true);
        }
        // Another batch of image notes may have been waiting behind this one.
        self.pending_notes = self.review_queue.pop_front();
        Some(deck)
    }

    /// Write the first questions if the intake asks for them. Returns false
    /// when they were wanted but there were no notes to write them from.
    fn write_first_batch(&mut self, intake: Intake) -> bool {
        let deck = intake.deck();
        match intake.finish(&self.store) {
            Next::Nothing => true,
            Next::NoNotes => false,
            Next::Write(count) => {
                if let Err(e) = self.generate_from_notes(deck, count) {
                    self.notify(e, true);
                }
                true
            }
        }
    }

    fn generate_from_notes(&mut self, deck: DeckId, count: usize) -> Result<(), String> {
        request_generation(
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
        )
    }
}
