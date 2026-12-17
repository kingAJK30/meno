//! Background work. Anything that talks to the model runs on its own thread
//! and reports back through the event channel, so the UI never blocks.
//!
//! This module owns the bookkeeping that goes with that: how many jobs are
//! outstanding (so the spinner is right), and who each reply is for (so a reply
//! the asker has moved on from is dropped).

use std::sync::Arc;

use super::settle::{Generation, Progress};
use crate::config::{Config, LlmConfig};
use crate::generate::Report;
use crate::generate::{self, NoteGroup};
use crate::grade::Verdict;
use crate::llm::{Llm, LlmError, OpenAiClient};
use crate::model::ItemDraft;
use crate::store::{DeckId, ItemId, Store};
use crate::study::SessionId;
use std::sync::atomic::{AtomicUsize, Ordering};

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
        done: Generation,
        /// The study session that asked, if one did; it is handed the new questions.
        ask: Option<Ask>,
    },
    Judged {
        ask: Ask,
        verdict: Result<Verdict, String>,
    },
    Explained {
        ask: Ask,
        /// Whether it explains why the answer was right.
        correct: bool,
        text: Result<String, String>,
    },
    /// An unclear question, written again.
    Reworded {
        item: ItemId,
        draft: Result<ItemDraft, String>,
    },
    /// The model's answer to a question about an explanation.
    FollowedUp {
        ask: Ask,
        text: Result<String, String>,
    },
    /// Note files read in the background, ready to be stored in `deck`.
    Extracted {
        deck: DeckId,
        batch: Vec<Result<crate::ingest::Extracted, String>>,
        /// Questions to write from the notes once they are stored (a new deck).
        first_batch: Option<usize>,
    },
    Connection(Result<Vec<String>, String>),
    /// The model filed a deck's questions under its categories: `(item, category)`.
    Refiled {
        deck: DeckId,
        filed: Result<Vec<(ItemId, String)>, String>,
    },
    /// Categories the model found for the parts of a deck's notes that fit none.
    Proposed {
        deck: DeckId,
        names: Result<Vec<String>, String>,
    },
    /// The model's proposal for merging a deck's narrow topics into broad categories.
    Consolidated {
        deck: DeckId,
        plan: Result<Vec<(String, String)>, String>,
    },
    /// A background job panicked (a malformed file a reader did not expect, say).
    /// Reported so the work counts as finished and the person is told, instead of
    /// a spinner that never stops. The text is for a log, not for the screen.
    Crashed(String),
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
    /// Excerpts of the deck's notes to write from; empty for a deck without notes.
    pub groups: Vec<NoteGroup>,
    /// Questions this regeneration replaces; empty for plain generation.
    pub replacing: Vec<ItemId>,
    /// How hard the new questions are and what kinds they are, from the deck.
    pub style: crate::config::Style,
    /// What the categories are chosen or checked from.
    pub plan: CategoryPlan,
}

/// A request for new questions for a deck.
pub struct Request {
    pub deck: DeckId,
    pub misses: Vec<ItemDraft>,
    pub count: usize,
    /// The study session that wants them delivered, if any.
    pub ask: Option<Ask>,
}

/// How many chunks of notes one model call is written from.
const CHUNKS_PER_GROUP: usize = 2;
/// How many questions one group of notes is asked for, at most, so a long
/// run is spread over several calls rather than packed into one.
const QUESTIONS_PER_GROUP: usize = 4;

/// Ask the model, in the background, for new questions for a deck. A deck
/// with notes has them written from the least-used parts of those notes.
pub fn request_generation(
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
    let groups = note_groups(store, deck, count).map_err(|e| e.to_string())?;
    // Write about the topics the deck has, most of all the one known least.
    let mut cfg = cfg.clone();
    let topics = store.mastery(deck, chrono::Utc::now()).unwrap_or_default();
    let counts = store.category_counts(deck).map_err(|e| e.to_string())?;
    cfg.generation.concepts = counts.iter().map(|(n, _)| n.clone()).collect();
    cfg.generation.concept_load = counts.iter().map(|(_, n)| *n).collect();
    cfg.generation.focus = topics
        .iter()
        .find(|c| c.mastery < 0.6)
        .map(|c| c.name.clone());
    jobs.generate(
        llm.clone(),
        &cfg,
        GenerateJob {
            deck,
            deck_name,
            existing,
            misses,
            count,
            ask,
            groups,
            replacing: Vec::new(),
            style: store.deck_style(deck).map_err(|e| e.to_string())?,
            plan: category_plan(store, deck),
        },
    );
    Ok(())
}

/// Why a deck cannot be regenerated, or what a regeneration will do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Regeneration {
    /// Questions that will be removed once the new ones have arrived.
    pub replacing: usize,
    /// Questions being asked for.
    pub count: usize,
    /// Notes the new questions are written from.
    pub notes: usize,
}

/// What regenerating a deck would replace, for asking the user first.
pub fn plan_regeneration(
    store: &Store,
    deck: DeckId,
    cfg: &Config,
) -> Result<Regeneration, String> {
    let items = store.items(deck).map_err(|e| e.to_string())?;
    Ok(Regeneration {
        replacing: items.len(),
        count: cfg.generation.first_batch,
        notes: store.notes(deck).map_err(|e| e.to_string())?.len(),
    })
}

/// Rewrite a deck's questions from its notes: ask for a fresh set (the "first
/// batch" size) in the background, and have the questions that are there now
/// removed when, and only if, the new ones arrive.
/// Nothing is deleted here, so a model that is down or a batch the quality gate
/// rejects costs nothing.
///
/// The deck needs notes: without them there is nothing to rewrite from.
pub fn request_regeneration(
    store: &Store,
    jobs: &mut Jobs,
    llm: &Arc<dyn Llm>,
    cfg: &Config,
    deck: DeckId,
) -> Result<Regeneration, String> {
    let plan = plan_regeneration(store, deck, cfg)?;
    if plan.notes == 0 {
        return Err(
            "This deck has no notes. Add some first: new questions are written from them".into(),
        );
    }
    if plan.count == 0 {
        return Err("Question generation is off (set \"First batch\" above 0)".into());
    }
    let deck_name = store
        .deck(deck)
        .ok()
        .flatten()
        .map(|d| d.name)
        .unwrap_or_default();
    let items = store.items(deck).map_err(|e| e.to_string())?;
    // The questions about to go are not kept to check the new ones against.
    let existing = Vec::new();
    let replacing = items.iter().map(|i| i.id).collect();
    let mut cfg = cfg.clone();
    // A rebuild starts the questions over; the categories stay.
    cfg.generation.concepts = store.categories(deck).map_err(|e| e.to_string())?;
    cfg.generation.concept_load = vec![0; cfg.generation.concepts.len()];
    let groups = note_groups(store, deck, plan.count).map_err(|e| e.to_string())?;
    jobs.generate(
        llm.clone(),
        &cfg,
        GenerateJob {
            deck,
            deck_name,
            existing,
            misses: Vec::new(),
            count: plan.count,
            ask: None,
            groups,
            replacing,
            style: store.deck_style(deck).map_err(|e| e.to_string())?,
            plan: category_plan(store, deck),
        },
    );
    Ok(plan)
}

/// The groups of note chunks to write `count` questions from; none when the
/// deck has no notes.
fn note_groups(store: &Store, deck: DeckId, count: usize) -> crate::store::Result<Vec<NoteGroup>> {
    let groups = count.div_ceil(QUESTIONS_PER_GROUP).max(1);
    let chunks = store.sample_chunks(deck, groups * CHUNKS_PER_GROUP)?;
    Ok(chunks
        .chunks(CHUNKS_PER_GROUP)
        .map(|c| {
            let first = c[0].note_id;
            NoteGroup {
                chunks: c.iter().map(|c| c.text.clone()).collect(),
                note: c.iter().all(|c| c.note_id == first).then_some(first),
            }
        })
        .collect())
}

/// How many questions to write once notes are added to an existing deck: the
/// first batch for a deck with none yet, the usual batch otherwise; None when
/// that is turned off.
pub fn batch_for_added_notes(store: &Store, cfg: &Config, deck: DeckId) -> Option<usize> {
    let empty = store
        .deck(deck)
        .ok()
        .flatten()
        .is_some_and(|d| d.item_count == 0);
    let n = if empty {
        cfg.generation.first_batch
    } else {
        cfg.generation.count
    };
    (n > 0).then_some(n)
}

/// What the model is shown to choose a deck's categories: excerpts spread over
/// all of its notes, how many parts the notes have, and whether notes were
/// added since the categories were last checked.
#[derive(Debug, Clone, Default)]
pub struct CategoryPlan {
    pub sample: Vec<String>,
    pub chunks: usize,
    pub stale: bool,
}

/// How many excerpts of the notes the model is shown to choose categories from.
const CATEGORY_SAMPLE: usize = 28;

pub fn category_plan(store: &Store, deck: DeckId) -> CategoryPlan {
    CategoryPlan {
        sample: store
            .spread_chunks(deck, CATEGORY_SAMPLE)
            .unwrap_or_default()
            .into_iter()
            .map(|c| c.text)
            .collect(),
        chunks: store.chunk_total(deck).unwrap_or(0),
        stale: store.categories_stale(deck).unwrap_or(false),
    }
}

/// A deck with no categories gets some proposed from the whole of its notes
/// before its questions are written, so every question can go under one; a deck
/// whose notes changed has its categories checked and extended. Returns the
/// resulting list when it changed or was checked (empty when there was nothing
/// to do or the model could not).
fn propose_if_needed(
    llm: &dyn Llm,
    deck_name: &str,
    plan: &CategoryPlan,
    cfg: &mut crate::config::GenerationConfig,
) -> Vec<String> {
    if plan.sample.is_empty() {
        return Vec::new();
    }
    if cfg.concepts.is_empty() {
        return match crate::categories::propose_categories(
            llm,
            deck_name,
            &plan.sample,
            plan.chunks,
        ) {
            Ok(list) if list.len() >= 2 => {
                cfg.concept_load = vec![0; list.len()];
                cfg.concepts = list.clone();
                list
            }
            _ => Vec::new(),
        };
    }
    if !plan.stale {
        return Vec::new();
    }
    match crate::categories::extend_categories(
        llm,
        deck_name,
        &plan.sample,
        plan.chunks,
        &cfg.concepts,
    ) {
        Ok(new) => {
            cfg.concepts.extend(new);
            cfg.concept_load.resize(cfg.concepts.len(), 0);
            cfg.concepts.clone()
        }
        Err(_) => Vec::new(),
    }
}

/// A model failure as the sentence the person reads.
fn flat<T>(r: Result<T, LlmError>) -> Result<T, String> {
    r.map_err(|e| crate::friendly::llm_message(&e))
}

pub struct Jobs {
    sink: Sink,
    pending: Arc<AtomicUsize>,
}

fn panic_text(p: Box<dyn std::any::Any + Send>) -> String {
    p.downcast_ref::<&str>()
        .map(|s| s.to_string())
        .or_else(|| p.downcast_ref::<String>().cloned())
        .unwrap_or_default()
}

impl Jobs {
    pub fn new(sink: impl Fn(JobResult) + Send + Sync + 'static) -> Self {
        Self {
            sink: Arc::new(sink),
            pending: Arc::default(),
        }
    }

    /// Jobs started whose reply has not been handled yet.
    pub fn pending(&self) -> usize {
        self.pending.load(Ordering::SeqCst)
    }

    /// Call once for every reply handled.
    pub fn handled(&mut self) {
        if self.pending.load(Ordering::SeqCst) > 0 {
            self.pending.fetch_sub(1, Ordering::SeqCst);
        }
    }

    fn spawn(&mut self, f: impl FnOnce() -> JobResult + Send + 'static) {
        self.pending.fetch_add(1, Ordering::SeqCst);
        let sink = self.sink.clone();
        std::thread::spawn(move || {
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(f))
                .unwrap_or_else(|p| JobResult::Crashed(panic_text(p)));
            sink(result);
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
            groups,
            replacing,
            style,
            plan,
        } = job;
        let mut gen_cfg = cfg.generation.with_style(&style);
        // Questions are reported group by group when nobody is waiting on the
        // whole run and nothing is being replaced, so they appear as they are written.
        if ask.is_none() && replacing.is_empty() {
            let sink = self.sink.clone();
            let pending = self.pending.clone();
            pending.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            std::thread::spawn(move || {
                let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    let mut proposed =
                        propose_if_needed(llm.as_ref(), &deck_name, &plan, &mut gen_cfg);
                    let mut written = 0;
                    let deck_name_for = deck_name.clone();
                    let sink_for = sink.clone();
                    let pending_for = pending.clone();
                    let made = flat(generate::generate_from_notes_with(
                        llm.as_ref(),
                        &deck_name,
                        &existing,
                        &misses,
                        count,
                        &groups,
                        &gen_cfg,
                        &mut |report, notes| {
                            written += report.accepted.len();
                            if report.accepted.is_empty() {
                                return;
                            }
                            // Each group is a reply of its own, so it counts as a job.
                            pending_for.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                            sink_for(JobResult::Generated {
                                done: Generation {
                                    deck,
                                    deck_name: deck_name_for.clone(),
                                    report: Ok(Report {
                                        accepted: report.accepted.clone(),
                                        ..Report::default()
                                    }),
                                    notes: notes.to_vec(),
                                    replacing: Vec::new(),
                                    categories: std::mem::take(&mut proposed),
                                    progress: Some(Progress {
                                        written,
                                        wanted: count,
                                        failed_groups: 0,
                                        last: false,
                                    }),
                                },
                                ask: None,
                            });
                        },
                    ));
                    let (report, written, failed_groups) = match made {
                        Ok(g) => (
                            Ok(Report {
                                accepted: Vec::new(),
                                rejected: g.report.rejected,
                                malformed: g.report.malformed,
                            }),
                            g.report.accepted.len(),
                            g.failed_groups,
                        ),
                        Err(e) => (Err(e), 0, 0),
                    };
                    JobResult::Generated {
                        done: Generation {
                            deck,
                            deck_name,
                            report,
                            notes: Vec::new(),
                            replacing: Vec::new(),
                            categories: Vec::new(),
                            progress: Some(Progress {
                                written,
                                wanted: count,
                                failed_groups,
                                last: true,
                            }),
                        },
                        ask: None,
                    }
                }))
                .unwrap_or_else(|p| JobResult::Crashed(panic_text(p)));
                sink(outcome);
            });
            return;
        }
        self.spawn(move || {
            let proposed = propose_if_needed(llm.as_ref(), &deck_name, &plan, &mut gen_cfg);
            let made = flat(generate::generate_from_notes(
                llm.as_ref(),
                &deck_name,
                &existing,
                &misses,
                count,
                &groups,
                &gen_cfg,
            ));
            let (report, notes) = match made {
                Ok(g) => (Ok(g.report), g.notes),
                Err(e) => (Err(e), Vec::new()),
            };
            JobResult::Generated {
                done: Generation {
                    deck,
                    deck_name,
                    report,
                    notes,
                    replacing,
                    categories: proposed,
                    progress: None,
                },
                ask,
            }
        });
    }

    /// Read note files on a background thread: PDFs take a while and images go
    /// to the vision model. `vision` is `None` when no vision model is set.
    pub fn extract_notes(
        &mut self,
        kit: crate::ingest::ReaderKit,
        deck: DeckId,
        sources: Vec<crate::ingest::NoteSource>,
        first_batch: Option<usize>,
    ) {
        self.spawn(move || JobResult::Extracted {
            deck,
            batch: crate::ingest::extract_all(&sources, &kit.readers()),
            first_batch,
        });
    }

    /// Ask the model to file questions `(id, text)` under the deck's categories.
    pub fn refile(
        &mut self,
        llm: Arc<dyn Llm>,
        deck: DeckId,
        categories: Vec<String>,
        questions: Vec<(ItemId, String)>,
    ) {
        self.spawn(move || {
            let prompts: Vec<String> = questions.iter().map(|(_, q)| q.clone()).collect();
            JobResult::Refiled {
                deck,
                filed: flat(crate::categories::refile(
                    llm.as_ref(),
                    &categories,
                    &prompts,
                ))
                .map(|picks| {
                    questions
                        .iter()
                        .zip(picks)
                        .filter_map(|((id, _), p)| p.map(|i| (*id, categories[i].clone())))
                        .collect()
                }),
            }
        });
    }

    /// Ask the model for categories covering all of a deck's notes, beyond `existing`.
    pub fn propose(
        &mut self,
        llm: Arc<dyn Llm>,
        deck: DeckId,
        deck_name: String,
        plan: CategoryPlan,
        existing: Vec<String>,
    ) {
        self.spawn(move || JobResult::Proposed {
            deck,
            names: flat(if existing.is_empty() {
                crate::categories::propose_categories(
                    llm.as_ref(),
                    &deck_name,
                    &plan.sample,
                    plan.chunks,
                )
            } else {
                crate::categories::extend_categories(
                    llm.as_ref(),
                    &deck_name,
                    &plan.sample,
                    plan.chunks,
                    &existing,
                )
            }),
        });
    }

    /// Ask the model how to merge a deck's `names` into a few broad categories.
    pub fn consolidate(
        &mut self,
        llm: Arc<dyn Llm>,
        deck: DeckId,
        deck_name: String,
        names: Vec<String>,
    ) {
        self.spawn(move || JobResult::Consolidated {
            deck,
            plan: flat(crate::categories::consolidate(
                llm.as_ref(),
                &deck_name,
                &names,
            )),
        });
    }

    pub fn judge(&mut self, llm: Arc<dyn Llm>, ask: Ask, item: ItemDraft, given: String) {
        self.spawn(move || JobResult::Judged {
            ask,
            verdict: flat(generate::judge_answer(llm.as_ref(), &item, &given)),
        });
    }

    pub fn explain(
        &mut self,
        llm: Arc<dyn Llm>,
        ask: Ask,
        item: ItemDraft,
        given: String,
        source: Option<String>,
        correct: bool,
    ) {
        self.spawn(move || JobResult::Explained {
            ask,
            correct,
            text: flat(if correct {
                generate::explain_right(llm.as_ref(), &item, &given, source.as_deref())
            } else {
                generate::explain_wrong(llm.as_ref(), &item, &given, source.as_deref())
            }),
        });
    }

    pub fn reword(&mut self, llm: Arc<dyn Llm>, item: ItemId, draft: ItemDraft) {
        self.spawn(move || JobResult::Reworded {
            item,
            draft: flat(generate::reword_question(llm.as_ref(), &draft)),
        });
    }

    pub fn follow_up(&mut self, llm: Arc<dyn Llm>, ask: Ask, c: super::run::FollowUp) {
        self.spawn(move || JobResult::FollowedUp {
            ask,
            text: flat(generate::answer_followup(
                llm.as_ref(),
                &c.item,
                &c.given,
                &c.explanation,
                &c.question,
            )),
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
        jobs.explain(llm, Ask::Session(1), draft(), "a".into(), None, false);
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
    fn a_job_that_panics_is_reported_not_lost() {
        let (tx, rx) = channel();
        let mut jobs = Jobs::new(move |r| {
            let _ = tx.send(r);
        });
        jobs.spawn(|| panic!("the reader did not expect this"));
        assert_eq!(jobs.pending(), 1);
        match rx.recv_timeout(Duration::from_secs(5)).expect("a reply") {
            JobResult::Crashed(what) => assert!(what.contains("did not expect"), "{what}"),
            other => panic!("expected a crash report, got {other:?}"),
        }
        jobs.handled();
        assert_eq!(jobs.pending(), 0, "the spinner can stop");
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

    #[test]
    fn a_deck_with_notes_is_written_from_them_and_reports_their_source() {
        let mut store = Store::open_in_memory().unwrap();
        let deck = store.import_deck(&Default::default()).unwrap();
        let note = store
            .add_note(
                deck,
                "n.md",
                "Mitochondria make ATP.",
                &["Mitochondria make ATP.".to_string()],
            )
            .unwrap();
        let (tx, rx) = channel();
        let mut jobs = Jobs::new(move |r| {
            let _ = tx.send(r);
        });
        let llm = Arc::new(FakeLlm::ok([
            r#"["Cells","Energy"]"#,
            r#"[{"type":"short","question":"What makes ATP?","answers":["Mitochondria"]}]"#,
            r#"{"correct":5,"clear":5,"answerable":5,"duplicate":false,"reason":"ok"}"#,
        ]));
        let dynllm: Arc<dyn Llm> = llm.clone();
        let req = Request {
            deck,
            misses: vec![],
            count: 1,
            ask: None,
        };
        request_generation(&store, &mut jobs, &dynllm, &Config::default(), req).unwrap();
        let JobResult::Generated { done, .. } = rx.recv_timeout(Duration::from_secs(5)).unwrap()
        else {
            panic!("expected generated questions")
        };
        assert_eq!(done.report.unwrap().accepted.len(), 1);
        assert_eq!(done.notes, vec![Some(note)]);
        assert!(llm.seen.lock().unwrap()[1][1]
            .content
            .contains("Mitochondria make ATP."));
    }

    fn deck_with_questions(notes: bool) -> (Store, DeckId, Vec<crate::store::ItemId>) {
        use crate::store::Source;
        let mut store = Store::open_in_memory().unwrap();
        let deck = store.import_deck(&Default::default()).unwrap();
        if notes {
            store
                .add_note(
                    deck,
                    "n.md",
                    "Mitochondria make ATP.",
                    &["Mitochondria make ATP.".to_string()],
                )
                .unwrap();
        }
        let mut ids = Vec::new();
        for q in ["old one", "old two", "kept one"] {
            let draft = crate::format::parse_deck(&format!("Q: {q}?\nA: a\n"))
                .unwrap()
                .items
                .remove(0);
            ids.push(store.add_item(deck, &draft, Source::Ai).unwrap());
        }
        (store, deck, ids)
    }

    #[test]
    fn regenerating_plans_to_replace_every_question() {
        let (store, deck, _) = deck_with_questions(true);
        let plan = plan_regeneration(&store, deck, &Config::default()).unwrap();
        assert_eq!(plan.replacing, 3);
        assert_eq!(plan.count, Config::default().generation.first_batch);
    }

    #[test]
    fn regenerating_needs_notes_and_deletes_nothing_by_itself() {
        let (store, deck, _) = deck_with_questions(false);
        let (tx, _rx) = channel();
        let mut jobs = Jobs::new(move |r| {
            let _ = tx.send(r);
        });
        let llm: Arc<dyn Llm> = Arc::new(FakeLlm::ok([]));
        let err =
            request_regeneration(&store, &mut jobs, &llm, &Config::default(), deck).unwrap_err();
        assert!(err.contains("no notes"), "{err}");
        assert_eq!(jobs.pending(), 0, "nothing was started");
        assert_eq!(store.items(deck).unwrap().len(), 3);
    }

    #[test]
    fn a_regeneration_reports_which_questions_it_replaces_and_writes_from_all_notes() {
        let (store, deck, ids) = deck_with_questions(true);
        let (tx, rx) = channel();
        let mut jobs = Jobs::new(move |r| {
            let _ = tx.send(r);
        });
        let llm = Arc::new(FakeLlm::ok([
            r#"["Cells","Energy"]"#,
            r#"[{"type":"short","question":"What makes ATP?","answers":["Mitochondria"]}]"#,
            r#"{"correct":5,"clear":5,"answerable":5,"duplicate":false,"reason":"ok"}"#,
        ]));
        let dynllm: Arc<dyn Llm> = llm.clone();
        let mut cfg = Config::default();
        cfg.generation.first_batch = 1;
        let plan = request_regeneration(&store, &mut jobs, &dynllm, &cfg, deck).unwrap();
        assert_eq!((plan.replacing, plan.count), (3, 1));
        let JobResult::Generated { done, ask } = rx.recv_timeout(Duration::from_secs(5)).unwrap()
        else {
            panic!("expected generated questions")
        };
        assert_eq!(done.report.unwrap().accepted.len(), 1);
        assert_eq!(done.replacing, ids, "every question is to be replaced");
        assert!(ask.is_none());
        assert_eq!(store.items(deck).unwrap().len(), 3, "nothing deleted yet");
        // Nothing stays, so the new questions are not checked against the old.
        let prompt = llm.seen.lock().unwrap()[1][1].content.clone();
        assert!(!prompt.contains("old one"), "{prompt}");
    }

    #[test]
    fn replaced_questions_are_deleted_and_the_rest_stay() {
        let (mut store, deck, ids) = deck_with_questions(true);
        let gone = store.delete_items(&[ids[0], ids[1]]).unwrap();
        assert_eq!(gone, 2);
        let left: Vec<_> = store
            .items(deck)
            .unwrap()
            .into_iter()
            .map(|i| i.id)
            .collect();
        assert_eq!(left, vec![ids[2]]);
    }
}

/// What `generate_now` did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Generated {
    pub added: usize,
    /// Candidates the quality gate turned away.
    pub rejected: usize,
}

/// Write questions for a deck and add them, waiting for the model. For
/// front-ends with nothing else to do meanwhile, such as the command line.
pub fn generate_now(
    store: &mut Store,
    llm: &dyn Llm,
    cfg: &Config,
    deck: DeckId,
    count: usize,
) -> Result<Generated, String> {
    let name = store
        .deck(deck)
        .map_err(|e| e.to_string())?
        .map(|d| d.name)
        .unwrap_or_default();
    let existing: Vec<ItemDraft> = store
        .items(deck)
        .map_err(|e| e.to_string())?
        .into_iter()
        .map(|i| i.draft)
        .collect();
    let groups = note_groups(store, deck, count).map_err(|e| e.to_string())?;
    let gen_cfg = cfg
        .generation
        .with_style(&store.deck_style(deck).map_err(|e| e.to_string())?);
    let made = generate::generate_from_notes(llm, &name, &existing, &[], count, &groups, &gen_cfg)
        .map_err(|e| e.to_string())?;
    for (draft, note) in made.report.accepted.iter().zip(&made.notes) {
        let id = store
            .add_item(deck, draft, crate::store::Source::Ai)
            .map_err(|e| e.to_string())?;
        store
            .link_item_to_note(id, *note)
            .map_err(|e| e.to_string())?;
    }
    Ok(Generated {
        added: made.report.accepted.len(),
        rejected: made.report.rejected.len() + made.report.malformed,
    })
}

#[cfg(test)]
mod generate_now_tests {
    use super::*;
    use crate::llm::FakeLlm;

    #[test]
    fn writes_from_notes_adds_the_questions_and_links_them() {
        let mut store = Store::open_in_memory().unwrap();
        let deck = store.import_deck(&Default::default()).unwrap();
        let note = store
            .add_note(deck, "n.md", "Cells.", &["Cells.".into()])
            .unwrap();
        let llm = FakeLlm::ok([
            r#"[{"type":"short","question":"What is the unit of life?","answers":["Cell"]}]"#,
            r#"{"correct":5,"clear":5,"answerable":5,"duplicate":false,"reason":"ok"}"#,
        ]);
        let got = generate_now(&mut store, &llm, &Config::default(), deck, 1).unwrap();
        assert_eq!(
            got,
            Generated {
                added: 1,
                rejected: 0
            }
        );
        let item = store.items(deck).unwrap().remove(0);
        assert_eq!(store.item_note(item.id).unwrap(), Some(note));
        let down = FakeLlm::new([Err(LlmError::Unreachable("x".into()))]);
        assert!(generate_now(&mut store, &down, &Config::default(), deck, 1).is_err());
    }

    #[test]
    fn a_request_is_written_in_the_decks_own_style_and_other_decks_are_unaffected() {
        use crate::config::{Difficulty, QuestionType, Style};
        let mut store = Store::open_in_memory().unwrap();
        let hard = store
            .import_deck(&crate::model::DeckDraft {
                name: "Hard cloze".into(),
                ..Default::default()
            })
            .unwrap();
        let plain = store
            .import_deck(&crate::model::DeckDraft {
                name: "Plain".into(),
                ..Default::default()
            })
            .unwrap();
        store
            .set_deck_style(
                hard,
                &Style {
                    difficulty: vec![Difficulty::Hard],
                    types: vec![QuestionType::Cloze],
                    ..Default::default()
                },
            )
            .unwrap();
        let mut sent = |deck| {
            let llm = FakeLlm::ok(["[]"]);
            generate_now(&mut store, &llm, &Config::default(), deck, 1).unwrap();
            let seen = llm.seen.lock().unwrap();
            seen[0][1].content.clone()
        };
        let p = sent(hard);
        assert!(p.contains("- HARD: reasoning across the material"), "{p}");
        assert!(p.contains("Write ONLY these types: cloze"), "{p}");
        let p = sent(plain);
        assert!(
            !p.contains("Difficulty.") && !p.contains("Question types."),
            "{p}"
        );
    }
}
