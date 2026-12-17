//! Starting and finishing a study session. Both front-ends call this, so the
//! question pools, the refusals ("nothing due"), the scoring at the end and the
//! decision to write more questions are decided once.
//!
//! A front-end supplies the only things that differ: where a notice goes, and
//! where a session and its results are kept.

use std::sync::Arc;

use chrono::Utc;

use crate::config::Config;
use crate::endless::{Baseline, Improvement};
use crate::llm::Llm;
use crate::model::ItemDraft;
use crate::schedule::Scheduler;
use crate::store::{DeckId, Item, ItemId, Store};
use crate::study::{QueueOptions, ReviewInput, SessionSummary};

use super::jobs::{request_generation, Ask, Jobs, Request};
use super::run::{Feed, Questions, Run, RunEnv, RunKind, RunSettings, Signal};

/// A session ready to begin: what it studies and in what order.
pub struct Plan {
    kind: RunKind,
    title: String,
    deck_id: Option<DeckId>,
    decks: Vec<DeckId>,
    questions: Questions,
}

fn text(e: impl std::fmt::Display) -> String {
    e.to_string()
}

fn deck_name(store: &Store, deck: DeckId) -> Result<String, String> {
    Ok(store
        .deck(deck)
        .map_err(text)?
        .map(|d| d.name)
        .unwrap_or_default())
}

/// Flashcards over `decks`; `None` studies every deck.
pub fn plan_cards(store: &Store, cfg: &Config, decks: Option<Vec<DeckId>>) -> Result<Plan, String> {
    let (decks, title) = match decks {
        Some(d) if d.len() == 1 => {
            let name = deck_name(store, d[0])?;
            (d, name)
        }
        Some(d) => (d, "selected decks".into()),
        None => (
            store
                .decks()
                .map_err(text)?
                .into_iter()
                .map(|d| d.id)
                .collect(),
            "all decks".into(),
        ),
    };
    let opts = QueueOptions {
        new_per_deck: cfg.study.new_per_deck,
        interleave: cfg.study.interleave,
    };
    let items = store.study_queue(&decks, Utc::now(), &opts).map_err(text)?;
    if items.is_empty() {
        return Err("Nothing due. Come back later, or add more questions.".into());
    }
    Ok(Plan {
        kind: RunKind::Cards,
        title: format!("Flashcards: {title}"),
        deck_id: (decks.len() == 1).then(|| decks[0]),
        decks,
        questions: Questions::fixed(items),
    })
}

/// An Endless session on one deck.
pub fn plan_endless(store: &Store, rng: &mut fastrand::Rng, deck: DeckId) -> Result<Plan, String> {
    let name = deck_name(store, deck)?;
    let pool = store.endless_pool(&[deck], Utc::now(), rng).map_err(text)?;
    if pool.is_empty() {
        return Err("This deck has no questions to start from".into());
    }
    let mut feed = Feed::new(pool, fastrand::Rng::with_seed(rng.u64(..)));
    let mastery = store
        .mastery(deck, Utc::now())
        .map_err(text)?
        .into_iter()
        .map(|c| (c.name, c.mastery))
        .collect();
    feed.set_meta(&store.metas(deck).map_err(text)?, mastery);
    Ok(Plan {
        kind: RunKind::Endless,
        title: format!("Endless: {name}"),
        deck_id: Some(deck),
        decks: vec![deck],
        questions: Questions::Stream(Box::new(feed)),
    })
}

/// How a finished study session went.
pub struct Results {
    pub title: String,
    pub kind: RunKind,
    pub summary: SessionSummary,
    /// What was missed, or for endless sessions what is still wrong.
    pub missed: Vec<Item>,
    pub deck_id: Option<DeckId>,
    /// Endless sessions: how the learner improved.
    pub improvement: Option<Improvement>,
    /// Endless sessions: questions generated and kept in the deck.
    pub generated_kept: usize,
}

/// The real host of a study session: what a `RunEnv` is backed by in the
/// running app. `say` is where a notice goes.
pub struct Desk<'a> {
    pub store: &'a mut Store,
    pub scheduler: &'a Scheduler,
    pub jobs: &'a mut Jobs,
    pub llm: &'a Arc<dyn Llm>,
    pub cfg: &'a Config,
    pub say: &'a mut dyn FnMut(String, bool),
}

impl Desk<'_> {
    /// Begin the session in `plan`. The first signal says what to do next.
    pub fn begin(&mut self, plan: Plan) -> Result<(Run, Signal), String> {
        let session = self
            .store
            .start_session(plan.kind.review_mode(), &plan.decks, Utc::now())
            .map_err(text)?;
        Ok(Run::start(
            plan.kind,
            plan.title,
            plan.deck_id,
            session,
            plan.questions,
            self,
        ))
    }

    /// End `run` and score it. `None` when nothing was answered.
    pub fn finish(&mut self, run: &Run) -> Result<Option<Results>, String> {
        let improvement = run.improvement();
        let summary = self
            .store
            .finish_session(run.session, Utc::now())
            .map_err(text)?;
        let missed = match &improvement {
            // Endless: what is still wrong at the end, not everything ever missed.
            Some(imp) => self.store.items_by_ids(&imp.still_wrong),
            None => self.store.missed_items(run.session),
        }
        .map_err(text)?;
        if run.answered() == 0 {
            return Ok(None);
        }
        Ok(Some(Results {
            title: run.title.clone(),
            kind: run.kind,
            summary,
            missed,
            deck_id: run.deck_id,
            improvement,
            generated_kept: run.generated_kept(),
        }))
    }

    /// Ask for questions for `deck`, for `ask` (or for nobody, which is the
    /// deck screen). Says why when it cannot. Returns whether a request went out.
    pub fn generate(
        &mut self,
        ask: Option<Ask>,
        deck: DeckId,
        misses: Vec<ItemDraft>,
        count: usize,
    ) -> bool {
        let req = Request {
            deck,
            misses,
            count,
            ask,
        };
        match request_generation(self.store, self.jobs, self.llm, self.cfg, req) {
            Ok(()) => true,
            Err(e) => {
                (self.say)(e, true);
                false
            }
        }
    }
}

/// The most standing rules a deck keeps.
pub const MAX_RULES: usize = 12;

impl RunEnv for Desk<'_> {
    fn settings(&self) -> RunSettings {
        RunSettings {
            auto_advance_ms: self.cfg.study.endless_auto_advance_ms,
            second_look: self.cfg.study.second_look,
            explain_correct: self.cfg.study.explain_correct,
            generation_count: if self.cfg.study.generate_in_endless {
                self.cfg.generation.count
            } else {
                0
            },
        }
    }

    fn record_review(&mut self, input: &ReviewInput) -> Result<(), String> {
        self.store
            .record_review(input, self.scheduler, Utc::now())
            .map(|_| ())
            .map_err(|e| crate::friendly::save_problem(&e))
    }

    fn baseline(&self, item: ItemId) -> Baseline {
        let state = self.store.memory_state(item).ok().flatten();
        Baseline {
            was_new: state.is_none(),
            was_weak: state.is_some_and(|s| s.lapses > 0),
        }
    }

    fn mastery_change(
        &self,
        item: ItemId,
        correct: bool,
        signals: &crate::policy::Signals,
    ) -> Vec<crate::mastery::MasteryChange> {
        let Ok(Some(it)) = self.store.item(item) else {
            return Vec::new();
        };
        let seen = self.store.memory_state(item).ok().flatten().is_some();
        self.store
            .mastery_change(it.deck_id, &it.draft, correct, seen, signals, Utc::now())
            .unwrap_or_default()
    }

    fn judge(&mut self, ask: Ask, item: &ItemDraft, answer: String) {
        self.jobs.judge(self.llm.clone(), ask, item.clone(), answer);
    }

    fn explain(
        &mut self,
        ask: Ask,
        item: &ItemDraft,
        answer: String,
        source: Option<String>,
        correct: bool,
    ) {
        self.jobs
            .explain(self.llm.clone(), ask, item.clone(), answer, source, correct);
    }

    fn citation(&self, item: ItemId) -> Option<crate::notes::Citation> {
        self.store.citation(item).ok().flatten()
    }

    fn delete_item(&mut self, item: ItemId) -> Result<(), String> {
        self.store.delete_item(item).map_err(text)
    }

    fn add_rule(&mut self, deck: DeckId, rule: &str) -> Result<(), String> {
        let mut style = self.store.deck_style(deck).map_err(text)?;
        let rule: String = rule.split_whitespace().collect::<Vec<_>>().join(" ");
        let rule: String = rule.chars().take(140).collect();
        if !style.avoid.iter().any(|r| r.eq_ignore_ascii_case(&rule)) {
            if style.avoid.len() >= MAX_RULES {
                return Err(format!(
                    "A deck keeps {MAX_RULES} rules. Remove one first (m on the deck screen)"
                ));
            }
            style.avoid.push(rule);
            self.store.set_deck_style(deck, &style).map_err(text)?;
        }
        Ok(())
    }

    fn generate(&mut self, ask: Ask, deck: DeckId, misses: Vec<ItemDraft>, count: usize) -> bool {
        Desk::generate(self, Some(ask), deck, misses, count)
    }

    fn notify(&mut self, text: String, error: bool) {
        (self.say)(text, error);
    }

    fn generation_count_for(&self, deck: Option<DeckId>) -> usize {
        let on = deck
            .and_then(|d| self.store.deck_generates(d).ok().flatten())
            .unwrap_or(self.cfg.study.generate_in_endless);
        if on {
            self.cfg.generation.count
        } else {
            0
        }
    }

    fn unclear(&mut self, item: ItemId, draft: &ItemDraft) {
        if let Err(e) = self.store.set_unclear(item, true) {
            (self.say)(crate::friendly::save_problem(&e), true);
            return;
        }
        self.jobs.reword(self.llm.clone(), item, draft.clone());
    }

    fn follow_up(&mut self, ask: Ask, context: super::run::FollowUp) {
        self.jobs.follow_up(self.llm.clone(), ask, context);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::format::parse_deck;

    fn store() -> (Store, DeckId) {
        let mut s = Store::open_in_memory().unwrap();
        let d = s
            .import_deck(&parse_deck("# Deck: Bio\n\nQ: a?\nA: b\nTags: x\n").unwrap())
            .unwrap();
        (s, d)
    }

    #[test]
    fn a_session_is_refused_in_words_when_there_is_nothing_to_study() {
        let (s, d) = store();
        let cfg = Config::default();
        let mut rng = fastrand::Rng::with_seed(1);
        let err = |p: Result<Plan, String>| p.err().unwrap();
        let empty = Store::open_in_memory().unwrap();
        assert!(err(plan_cards(&empty, &cfg, None)).starts_with("Nothing due"));
        assert!(plan_cards(&s, &cfg, None).is_ok());
        assert!(plan_endless(&s, &mut rng, d).is_ok());
    }

    #[test]
    fn a_session_titled_for_its_deck_ends_with_nothing_when_unanswered() {
        let (mut s, d) = store();
        let cfg = Config::default();
        let plan = plan_cards(&s, &cfg, Some(vec![d])).unwrap();
        assert_eq!(plan.title, "Flashcards: Bio");
        let scheduler = Scheduler::new(cfg.study.retention);
        let mut jobs = Jobs::new(|_| {});
        let llm: Arc<dyn Llm> = Arc::new(crate::llm::FakeLlm::ok(["x"]));
        let mut said = Vec::new();
        let mut say = |t: String, e: bool| said.push((t, e));
        let mut desk = Desk {
            store: &mut s,
            scheduler: &scheduler,
            jobs: &mut jobs,
            llm: &llm,
            cfg: &cfg,
            say: &mut say,
        };
        let (run, _) = desk.begin(plan).unwrap();
        assert!(desk.finish(&run).unwrap().is_none());
    }
}
