//! Application state and key handling. Rendering lives in `ui.rs`.

use std::path::PathBuf;
use std::sync::Arc;

use chrono::Utc;
use meno_core::config::Config;
use meno_core::grade::{grade_given, Given, Verdict};
use meno_core::llm::Llm;
use meno_core::model::{ItemDraft, Kind};
use meno_core::schedule::{rating_from_test, Confidence, MemoryState, Rating, Scheduler};
use meno_core::store::{DeckId, DeckSummary, Item, ItemId, Source, Store};
use meno_core::study::{DeckProgress, Mode, QueueOptions, ReviewInput, SessionId, SessionSummary};
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use crate::files;
use crate::input::TextInput;
use crate::jobs::{Event, GenerateJob, JobResult, Jobs, LlmFactory};
use crate::settings::{self, SettingsView};

// ------------------------------------------------------------------ state

pub struct DeckRow {
    pub deck: DeckSummary,
    pub progress: DeckProgress,
}

pub struct ItemRow {
    pub item: Item,
    pub state: Option<MemoryState>,
}

pub struct Library {
    pub rows: Vec<DeckRow>,
    pub sel: usize,
}

pub struct DeckView {
    pub deck: DeckSummary,
    pub rows: Vec<ItemRow>,
    pub sel: usize,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum RunKind {
    Test,
    Cards,
}

pub struct AnswerState {
    pub input: TextInput,
    pub blanks: Vec<TextInput>,
    pub cur: usize,
    pub choice: usize,
}

pub struct Feedback {
    pub given: Given,
    pub confidence: Option<Confidence>,
    /// `None` while undecided (waiting on the judge, or on the user).
    pub verdict: Option<bool>,
    pub judging: bool,
    pub explanation: Option<String>,
    pub explaining: bool,
    pub token: u64,
}

pub enum Phase {
    Answer(AnswerState),
    Confidence(Given),
    Feedback(Feedback),
    Front,
    Back,
}

pub struct Run {
    pub kind: RunKind,
    pub title: String,
    pub deck_id: Option<DeckId>,
    pub items: Vec<Item>,
    pub idx: usize,
    pub session: SessionId,
    pub phase: Phase,
    pub answered: usize,
    pub correct: usize,
}

impl Run {
    pub fn item(&self) -> &Item {
        &self.items[self.idx]
    }
}

pub struct Results {
    pub title: String,
    pub kind: RunKind,
    pub summary: SessionSummary,
    pub missed: Vec<Item>,
    pub deck_id: Option<DeckId>,
    pub generating: bool,
}

pub enum Screen {
    Library(Library),
    Deck(DeckView),
    Run(Box<Run>),
    Results(Box<Results>),
    Settings(Box<SettingsView>),
    Stats(Box<meno_core::stats::Stats>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Purpose {
    Import,
    Export(DeckId),
    ExportAnki(DeckId),
    TestTag(DeckId),
    DeleteDeck(DeckId),
    DeleteItem(ItemId),
    DiscardSettings,
    EndRun,
}

pub enum Modal {
    Prompt {
        title: String,
        input: TextInput,
        purpose: Purpose,
    },
    Confirm {
        text: String,
        purpose: Purpose,
    },
    Help,
}

pub struct Status {
    pub text: String,
    pub error: bool,
}

pub struct App {
    pub store: Store,
    pub cfg: Config,
    pub config_path: Option<PathBuf>,
    pub screen: Screen,
    pub modal: Option<Modal>,
    pub status: Option<Status>,
    pub quit: bool,
    pub running_jobs: usize,
    pub spinner: usize,
    jobs: Jobs,
    llm: Arc<dyn Llm>,
    factory: LlmFactory,
    scheduler: Scheduler,
    rng: fastrand::Rng,
    next_token: u64,
}

fn answer_state_for(item: &Item) -> AnswerState {
    let blanks = if matches!(item.draft.kind, Kind::Cloze) {
        vec![TextInput::default(); item.draft.cloze_blanks().len()]
    } else {
        vec![]
    };
    AnswerState {
        input: TextInput::default(),
        blanks,
        cur: 0,
        choice: 0,
    }
}

/// The answer as text, for prompts to the model and for review history.
/// A multiple-choice pick is resolved to the option's text.
fn given_text(d: &ItemDraft, g: &Given) -> String {
    match g {
        Given::Text(t) => t.clone(),
        Given::Blanks(b) => b.join("; "),
        Given::Choice(i) => match &d.kind {
            Kind::Choice { options } => options
                .get(*i)
                .map(|o| o.text.clone())
                .unwrap_or_else(|| format!("option {}", i + 1)),
            _ => format!("option {}", i + 1),
        },
    }
}

impl App {
    pub fn new(
        store: Store,
        cfg: Config,
        config_path: Option<PathBuf>,
        jobs: Jobs,
        factory: LlmFactory,
    ) -> anyhow::Result<Self> {
        let llm = factory(&cfg.llm);
        let scheduler = Scheduler::new(cfg.study.retention);
        let mut app = App {
            store,
            cfg,
            config_path,
            screen: Screen::Library(Library {
                rows: vec![],
                sel: 0,
            }),
            modal: None,
            status: None,
            quit: false,
            running_jobs: 0,
            spinner: 0,
            jobs,
            llm,
            factory,
            scheduler,
            rng: fastrand::Rng::new(),
            next_token: 0,
        };
        app.show_library(0)?;
        Ok(app)
    }

    pub fn set_status(&mut self, text: impl Into<String>) {
        self.status = Some(Status {
            text: text.into(),
            error: false,
        });
    }

    pub fn set_error(&mut self, text: impl Into<String>) {
        self.status = Some(Status {
            text: text.into(),
            error: true,
        });
    }

    fn report<T>(&mut self, r: anyhow::Result<T>) -> Option<T> {
        match r {
            Ok(v) => Some(v),
            Err(e) => {
                self.set_error(format!("{e:#}"));
                None
            }
        }
    }

    // ------------------------------------------------------------ screens

    pub fn show_library(&mut self, sel: usize) -> anyhow::Result<()> {
        let now = Utc::now();
        let mut rows = Vec::new();
        for deck in self.store.decks()? {
            let progress = self.store.deck_progress(deck.id, now)?;
            rows.push(DeckRow { deck, progress });
        }
        let sel = sel.min(rows.len().saturating_sub(1));
        self.screen = Screen::Library(Library { rows, sel });
        Ok(())
    }

    pub fn show_deck(&mut self, id: DeckId, sel: usize) -> anyhow::Result<()> {
        let Some(deck) = self.store.decks()?.into_iter().find(|d| d.id == id) else {
            return self.show_library(0);
        };
        let mut rows = Vec::new();
        for item in self.store.items(id)? {
            let state = self.store.memory_state(item.id)?;
            rows.push(ItemRow { item, state });
        }
        let sel = sel.min(rows.len().saturating_sub(1));
        self.screen = Screen::Deck(DeckView { deck, rows, sel });
        Ok(())
    }

    fn back_to(&mut self, deck: Option<DeckId>) {
        let r = match deck {
            Some(d) => self.show_deck(d, 0),
            None => self.show_library(0),
        };
        self.report(r);
    }

    // ------------------------------------------------------------- events

    pub fn on_event(&mut self, ev: Event) {
        match ev {
            Event::Key(k) => self.on_key(k),
            Event::Resize => {}
            Event::Tick => {
                if self.running_jobs > 0 {
                    self.spinner = self.spinner.wrapping_add(1);
                }
            }
            Event::Job(j) => self.on_job(j),
        }
    }

    pub fn on_key(&mut self, key: KeyEvent) {
        if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('c') {
            self.quit = true;
            return;
        }
        if self.modal.is_some() {
            self.on_modal_key(key);
            return;
        }
        // Any key clears a stale status, except while a job is still running.
        if self.running_jobs == 0 {
            self.status = None;
        }
        match &self.screen {
            Screen::Library(_) => self.library_key(key),
            Screen::Deck(_) => self.deck_key(key),
            Screen::Run(_) => self.run_key(key),
            Screen::Results(_) => self.results_key(key),
            Screen::Settings(_) => self.settings_key(key),
            Screen::Stats(_) => {
                if matches!(key.code, KeyCode::Esc | KeyCode::Char('q') | KeyCode::Enter) {
                    let r = self.show_library(0);
                    self.report(r);
                }
            }
        }
    }

    // ------------------------------------------------------------ library

    fn library_key(&mut self, key: KeyEvent) {
        let Screen::Library(lib) = &mut self.screen else {
            return;
        };
        let n = lib.rows.len();
        match key.code {
            KeyCode::Char('q') | KeyCode::Esc => self.quit = true,
            KeyCode::Down | KeyCode::Char('j') if n > 0 => lib.sel = (lib.sel + 1) % n,
            KeyCode::Up | KeyCode::Char('k') if n > 0 => lib.sel = (lib.sel + n - 1) % n,
            KeyCode::Enter | KeyCode::Char('l') if n > 0 => {
                let id = lib.rows[lib.sel].deck.id;
                let r = self.show_deck(id, 0);
                self.report(r);
            }
            KeyCode::Char('f') if n > 0 => {
                let id = lib.rows[lib.sel].deck.id;
                let name = lib.rows[lib.sel].deck.name.clone();
                self.start_cards(vec![id], name);
            }
            KeyCode::Char('F') => {
                let ids: Vec<DeckId> = lib.rows.iter().map(|r| r.deck.id).collect();
                self.start_cards(ids, "All decks (interleaved)".into());
            }
            KeyCode::Char('i') => {
                self.modal = Some(Modal::Prompt {
                    title: "Import deck file (.txt, .csv, .tsv)".into(),
                    input: TextInput::default(),
                    purpose: Purpose::Import,
                });
            }
            KeyCode::Char('D') if n > 0 => {
                let row = &lib.rows[lib.sel];
                self.modal = Some(Modal::Confirm {
                    text: format!(
                        "Delete deck \"{}\" and all its history? (y/n)",
                        row.deck.name
                    ),
                    purpose: Purpose::DeleteDeck(row.deck.id),
                });
            }
            KeyCode::Char('s') => self.open_settings(),
            KeyCode::Char('S') => self.open_stats(),
            KeyCode::Char('?') => self.modal = Some(Modal::Help),
            _ => {}
        }
    }

    // --------------------------------------------------------------- deck

    fn deck_key(&mut self, key: KeyEvent) {
        let Screen::Deck(dv) = &mut self.screen else {
            return;
        };
        let n = dv.rows.len();
        let deck_id = dv.deck.id;
        let sel = dv.sel;
        match key.code {
            KeyCode::Esc | KeyCode::Char('h') | KeyCode::Char('q') | KeyCode::Left => {
                let r = self.show_library(0);
                self.report(r);
            }
            KeyCode::Down | KeyCode::Char('j') if n > 0 => dv.sel = (sel + 1) % n,
            KeyCode::Up | KeyCode::Char('k') if n > 0 => dv.sel = (sel + n - 1) % n,
            KeyCode::Char('t') => self.start_test(deck_id, None),
            KeyCode::Char('T') => {
                self.modal = Some(Modal::Prompt {
                    title: "Test only items tagged (blank = all)".into(),
                    input: TextInput::default(),
                    purpose: Purpose::TestTag(deck_id),
                });
            }
            KeyCode::Char('f') => {
                let name = dv.deck.name.clone();
                self.start_cards(vec![deck_id], name);
            }
            KeyCode::Char('g') => {
                let count = if self.cfg.generation.count == 0 {
                    5
                } else {
                    self.cfg.generation.count
                };
                self.start_generation(deck_id, vec![], count);
            }
            KeyCode::Char('e') => {
                let default = format!("{}.txt", dv.deck.name.replace(['/', ' '], "_"));
                self.modal = Some(Modal::Prompt {
                    title: "Export deck to file".into(),
                    input: TextInput::new(&default),
                    purpose: Purpose::Export(deck_id),
                });
            }
            KeyCode::Char('E') => {
                let default = format!("{}-anki.txt", dv.deck.name.replace(['/', ' '], "_"));
                self.modal = Some(Modal::Prompt {
                    title: "Export for Anki import (tab-separated)".into(),
                    input: TextInput::new(&default),
                    purpose: Purpose::ExportAnki(deck_id),
                });
            }
            KeyCode::Char('x') if n > 0 => {
                let item = &dv.rows[sel].item;
                let (id, flagged) = (item.id, !item.flagged);
                let r = self.store.set_flagged(id, flagged).map_err(Into::into);
                if self.report(r).is_some() {
                    self.set_status(if flagged {
                        "Flagged: excluded from tests and study"
                    } else {
                        "Unflagged"
                    });
                    let r = self.show_deck(deck_id, sel);
                    self.report(r);
                }
            }
            KeyCode::Char('d') if n > 0 => {
                let item = &dv.rows[sel].item;
                self.modal = Some(Modal::Confirm {
                    text: "Delete this question and its history? (y/n)".into(),
                    purpose: Purpose::DeleteItem(item.id),
                });
            }
            KeyCode::Char('D') => {
                self.modal = Some(Modal::Confirm {
                    text: format!(
                        "Delete deck \"{}\" and all its history? (y/n)",
                        dv.deck.name
                    ),
                    purpose: Purpose::DeleteDeck(deck_id),
                });
            }
            KeyCode::Char('?') => self.modal = Some(Modal::Help),
            _ => {}
        }
    }

    // ------------------------------------------------------------- modals

    fn on_modal_key(&mut self, key: KeyEvent) {
        let Some(modal) = self.modal.take() else {
            return;
        };
        match modal {
            Modal::Help => {
                // Any key closes help.
            }
            Modal::Prompt {
                title,
                mut input,
                purpose,
            } => match key.code {
                KeyCode::Esc => {}
                KeyCode::Enter => self.submit_prompt(purpose, input.value().trim().to_string()),
                _ => {
                    input.handle(key);
                    self.modal = Some(Modal::Prompt {
                        title,
                        input,
                        purpose,
                    });
                }
            },
            Modal::Confirm { text, purpose } => match key.code {
                KeyCode::Char('y') | KeyCode::Char('Y') => self.confirmed(purpose),
                KeyCode::Char('n') | KeyCode::Char('N') | KeyCode::Esc => {}
                _ => self.modal = Some(Modal::Confirm { text, purpose }),
            },
        }
    }

    fn submit_prompt(&mut self, purpose: Purpose, value: String) {
        match purpose {
            Purpose::Import => {
                if value.is_empty() {
                    return;
                }
                let path = files::expand(&value);
                match files::import_file(&mut self.store, &path, None) {
                    Ok((id, name, n)) => {
                        self.set_status(format!("Imported \"{name}\": {n} questions"));
                        let r = self.show_library(0);
                        self.report(r);
                        if let Screen::Library(lib) = &mut self.screen {
                            if let Some(i) = lib.rows.iter().position(|r| r.deck.id == id) {
                                lib.sel = i;
                            }
                        }
                    }
                    Err(e) => self.set_error(format!("{e:#}")),
                }
            }
            Purpose::Export(deck) => {
                if value.is_empty() {
                    return;
                }
                match files::export_file(&self.store, deck, &files::expand(&value)) {
                    Ok(n) => self.set_status(format!("Exported {n} questions to {value}")),
                    Err(e) => self.set_error(format!("{e:#}")),
                }
            }
            Purpose::ExportAnki(deck) => {
                if value.is_empty() {
                    return;
                }
                match files::export_anki_file(&self.store, deck, &files::expand(&value)) {
                    Ok(n) => self.set_status(format!("Exported {n} notes for Anki to {value}")),
                    Err(e) => self.set_error(format!("{e:#}")),
                }
            }
            Purpose::TestTag(deck) => self.start_test(deck, (!value.is_empty()).then_some(value)),
            _ => {}
        }
    }

    fn confirmed(&mut self, purpose: Purpose) {
        match purpose {
            Purpose::DeleteDeck(id) => {
                let r = self.store.delete_deck(id).map_err(Into::into);
                if self.report(r).is_some() {
                    self.set_status("Deck deleted");
                    let r = self.show_library(0);
                    self.report(r);
                }
            }
            Purpose::DeleteItem(id) => {
                let r = self.store.delete_item(id).map_err(Into::into);
                if self.report(r).is_some() {
                    self.set_status("Question deleted");
                    self.refresh_current();
                }
            }
            Purpose::DiscardSettings => {
                let r = self.show_library(0);
                self.report(r);
            }
            Purpose::EndRun => self.finish_run(),
            _ => {}
        }
    }

    /// Reload whatever deck screen is showing, keeping the selection.
    fn refresh_current(&mut self) {
        let r = match &self.screen {
            Screen::Deck(dv) => self.show_deck(dv.deck.id, dv.sel),
            Screen::Library(l) => self.show_library(l.sel),
            _ => Ok(()),
        };
        self.report(r);
    }

    // --------------------------------------------------------------- runs

    fn start_test(&mut self, deck: DeckId, tag: Option<String>) {
        let r = self
            .store
            .test_items(
                &[deck],
                tag.as_deref(),
                self.cfg.study.test_length,
                &mut self.rng,
            )
            .map_err(anyhow::Error::from);
        let Some(items) = self.report(r) else { return };
        if items.is_empty() {
            self.set_error(match tag {
                Some(t) => format!("No questions tagged \"{t}\""),
                None => "This deck has no questions to test".to_string(),
            });
            return;
        }
        let title = match &self.screen {
            Screen::Deck(dv) => format!("Test: {}", dv.deck.name),
            _ => "Test".into(),
        };
        self.begin_run(RunKind::Test, title, Some(deck), &[deck], items);
    }

    fn start_cards(&mut self, decks: Vec<DeckId>, title: String) {
        let opts = QueueOptions {
            new_per_deck: self.cfg.study.new_per_deck,
            interleave: self.cfg.study.interleave,
        };
        let r = self
            .store
            .study_queue(&decks, Utc::now(), &opts)
            .map_err(anyhow::Error::from);
        let Some(items) = self.report(r) else { return };
        if items.is_empty() {
            self.set_status("Nothing due. Come back later, or add more questions.");
            return;
        }
        let deck_id = (decks.len() == 1).then(|| decks[0]);
        self.begin_run(
            RunKind::Cards,
            format!("Flashcards: {title}"),
            deck_id,
            &decks,
            items,
        );
    }

    fn begin_run(
        &mut self,
        kind: RunKind,
        title: String,
        deck_id: Option<DeckId>,
        decks: &[DeckId],
        items: Vec<Item>,
    ) {
        let mode = if kind == RunKind::Test {
            Mode::Test
        } else {
            Mode::Flashcard
        };
        let r = self
            .store
            .start_session(mode, decks, Utc::now())
            .map_err(anyhow::Error::from);
        let Some(session) = self.report(r) else {
            return;
        };
        let phase = if kind == RunKind::Test {
            Phase::Answer(answer_state_for(&items[0]))
        } else {
            Phase::Front
        };
        self.screen = Screen::Run(Box::new(Run {
            kind,
            title,
            deck_id,
            items,
            idx: 0,
            session,
            phase,
            answered: 0,
            correct: 0,
        }));
    }

    fn run_mut(&mut self) -> Option<&mut Run> {
        match &mut self.screen {
            Screen::Run(r) => Some(r),
            _ => None,
        }
    }

    fn run_key(&mut self, key: KeyEvent) {
        let Some(run) = self.run_mut() else { return };
        if key.code == KeyCode::Esc {
            if run.answered == 0 {
                let deck = run.deck_id;
                self.back_to(deck);
            } else {
                self.modal = Some(Modal::Confirm {
                    text: "End this session now? Answers so far are kept. (y/n)".into(),
                    purpose: Purpose::EndRun,
                });
            }
            return;
        }
        match &mut run.phase {
            Phase::Answer(_) => self.answer_key(key),
            Phase::Confidence(_) => self.confidence_key(key),
            Phase::Feedback(_) => self.feedback_key(key),
            Phase::Front => {
                if matches!(key.code, KeyCode::Enter | KeyCode::Char(' ')) {
                    run.phase = Phase::Back;
                }
            }
            Phase::Back => self.card_back_key(key),
        }
    }

    fn answer_key(&mut self, key: KeyEvent) {
        let Some(run) = self.run_mut() else { return };
        let Phase::Answer(a) = &mut run.phase else {
            return;
        };
        let kind = run.items[run.idx].draft.kind.clone();
        let mut submit: Option<Given> = None;
        match &kind {
            Kind::Short { .. } => {
                if key.code == KeyCode::Enter {
                    submit = Some(Given::Text(a.input.value().to_string()));
                } else {
                    a.input.handle(key);
                }
            }
            Kind::Cloze => match key.code {
                KeyCode::Enter => {
                    if a.cur + 1 < a.blanks.len() {
                        a.cur += 1;
                    } else {
                        submit = Some(Given::Blanks(
                            a.blanks.iter().map(|b| b.value().to_string()).collect(),
                        ));
                    }
                }
                KeyCode::Tab | KeyCode::Down if a.cur + 1 < a.blanks.len() => a.cur += 1,
                KeyCode::BackTab | KeyCode::Up => a.cur = a.cur.saturating_sub(1),
                _ => {
                    a.blanks[a.cur].handle(key);
                }
            },
            Kind::Choice { options } => match key.code {
                KeyCode::Down | KeyCode::Char('j') => a.choice = (a.choice + 1) % options.len(),
                KeyCode::Up | KeyCode::Char('k') => {
                    a.choice = (a.choice + options.len() - 1) % options.len()
                }
                KeyCode::Char(c)
                    if c.is_ascii_digit()
                        && c != '0'
                        && (c as usize - '1' as usize) < options.len() =>
                {
                    a.choice = c as usize - '1' as usize;
                    submit = Some(Given::Choice(a.choice));
                }
                KeyCode::Enter => submit = Some(Given::Choice(a.choice)),
                _ => {}
            },
        }
        if let Some(given) = submit {
            if self.cfg.study.ask_confidence {
                if let Some(run) = self.run_mut() {
                    run.phase = Phase::Confidence(given);
                }
            } else {
                self.resolve(given, None);
            }
        }
    }

    fn confidence_key(&mut self, key: KeyEvent) {
        let conf = match key.code {
            KeyCode::Char('1') => Some(Some(Confidence::Low)),
            KeyCode::Char('2') => Some(Some(Confidence::Medium)),
            KeyCode::Char('3') => Some(Some(Confidence::High)),
            KeyCode::Enter | KeyCode::Char(' ') => Some(None),
            _ => None,
        };
        let Some(conf) = conf else { return };
        let Some(run) = self.run_mut() else { return };
        let Phase::Confidence(given) = &run.phase else {
            return;
        };
        let given = given.clone();
        self.resolve(given, conf);
    }

    /// Grade the answer and move to feedback, asking the judge when unsure.
    fn resolve(&mut self, given: Given, confidence: Option<Confidence>) {
        self.next_token += 1;
        let token = self.next_token;
        let Some(run) = self.run_mut() else { return };
        let item = run.item().draft.clone();
        let verdict = grade_given(&item, &given);
        let mut fb = Feedback {
            given: given.clone(),
            confidence,
            verdict: match verdict {
                Verdict::Correct => Some(true),
                Verdict::Incorrect => Some(false),
                Verdict::Ambiguous => None,
            },
            judging: false,
            explanation: item.explanation.clone(),
            explaining: false,
            token,
        };
        if verdict == Verdict::Ambiguous {
            fb.judging = true;
            self.running_jobs += 1;
            self.jobs.judge(
                self.llm.clone(),
                token,
                item.clone(),
                given_text(&item, &given),
            );
        }
        let wrong = fb.verdict == Some(false);
        if let Some(run) = self.run_mut() {
            run.phase = Phase::Feedback(fb);
        }
        if wrong {
            self.maybe_explain();
        }
    }

    /// For a wrong answer with no stored explanation, ask the model for one.
    fn maybe_explain(&mut self) {
        let llm = self.llm.clone();
        let Some(run) = self.run_mut() else { return };
        let item = run.item().draft.clone();
        let Phase::Feedback(fb) = &mut run.phase else {
            return;
        };
        if fb.explanation.is_some()
            || fb.explaining
            || matches!(fb.given, Given::Choice(_)) && item.explanation.is_some()
        {
            return;
        }
        fb.explaining = true;
        let (token, given) = (fb.token, given_text(&item, &fb.given));
        self.running_jobs += 1;
        self.jobs.explain(llm, token, item, given);
    }

    fn feedback_key(&mut self, key: KeyEvent) {
        let Some(run) = self.run_mut() else { return };
        let item_id = run.item().id;
        let Phase::Feedback(fb) = &mut run.phase else {
            return;
        };
        match key.code {
            KeyCode::Char('y') => fb.verdict = Some(true),
            KeyCode::Char('n') => {
                fb.verdict = Some(false);
                self.maybe_explain();
            }
            KeyCode::Char('x') => self.toggle_flag(item_id),
            KeyCode::Enter | KeyCode::Char(' ') if fb.verdict.is_some() => self.advance_test(),
            _ => {}
        }
    }

    fn toggle_flag(&mut self, item_id: ItemId) {
        let Some(run) = self.run_mut() else { return };
        let item = &mut run.items[run.idx];
        item.flagged = !item.flagged;
        let flagged = item.flagged;
        let r = self
            .store
            .set_flagged(item_id, flagged)
            .map_err(anyhow::Error::from);
        if self.report(r).is_some() {
            self.set_status(if flagged {
                "Flagged: this question is excluded from now on"
            } else {
                "Unflagged"
            });
        }
    }

    fn advance_test(&mut self) {
        let sched = &self.scheduler;
        let Screen::Run(run) = &mut self.screen else {
            return;
        };
        let Phase::Feedback(fb) = &run.phase else {
            return;
        };
        let Some(correct) = fb.verdict else { return };
        let rating = rating_from_test(correct, fb.confidence);
        let input = ReviewInput {
            item: run.items[run.idx].id,
            session: Some(run.session),
            mode: Mode::Test,
            rating,
            correct,
            answer: Some(given_text(&run.items[run.idx].draft, &fb.given)),
            confidence: fb.confidence,
        };
        let r = self.store.record_review(&input, sched, Utc::now());
        if let Err(e) = r {
            self.set_error(e.to_string());
            return;
        }
        let Screen::Run(run) = &mut self.screen else {
            return;
        };
        run.answered += 1;
        run.correct += usize::from(correct);
        self.next_item();
    }

    fn card_back_key(&mut self, key: KeyEvent) {
        let rating = match key.code {
            KeyCode::Char('1') => Some(Rating::Again),
            KeyCode::Char('2') => Some(Rating::Hard),
            KeyCode::Char('3') | KeyCode::Enter | KeyCode::Char(' ') => Some(Rating::Good),
            KeyCode::Char('4') => Some(Rating::Easy),
            KeyCode::Char('x') => {
                if let Some(run) = self.run_mut() {
                    let id = run.item().id;
                    self.toggle_flag(id);
                }
                None
            }
            _ => None,
        };
        let Some(rating) = rating else { return };
        let sched = &self.scheduler;
        let Screen::Run(run) = &mut self.screen else {
            return;
        };
        let input = ReviewInput {
            item: run.items[run.idx].id,
            session: Some(run.session),
            mode: Mode::Flashcard,
            rating,
            correct: rating != Rating::Again,
            answer: None,
            confidence: None,
        };
        if let Err(e) = self.store.record_review(&input, sched, Utc::now()) {
            self.set_error(e.to_string());
            return;
        }
        let Screen::Run(run) = &mut self.screen else {
            return;
        };
        run.answered += 1;
        run.correct += usize::from(rating != Rating::Again);
        self.next_item();
    }

    fn next_item(&mut self) {
        let Some(run) = self.run_mut() else { return };
        run.idx += 1;
        if run.idx >= run.items.len() {
            self.finish_run();
            return;
        }
        run.phase = if run.kind == RunKind::Test {
            Phase::Answer(answer_state_for(&run.items[run.idx]))
        } else {
            Phase::Front
        };
    }

    fn finish_run(&mut self) {
        let Screen::Run(run) = &self.screen else {
            return;
        };
        let (session, kind, title, deck_id, answered) = (
            run.session,
            run.kind,
            run.title.clone(),
            run.deck_id,
            run.answered,
        );
        let summary = self.store.finish_session(session, Utc::now());
        let missed = self.store.missed_items(session);
        let (Some(summary), Some(missed)) = (
            self.report(summary.map_err(Into::into)),
            self.report(missed.map_err(Into::into)),
        ) else {
            self.back_to(deck_id);
            return;
        };
        if answered == 0 {
            self.back_to(deck_id);
            return;
        }
        let mut generating = false;
        if kind == RunKind::Test && self.cfg.generation.count > 0 {
            if let Some(deck) = deck_id {
                let drafts: Vec<ItemDraft> = missed.iter().map(|i| i.draft.clone()).collect();
                generating = self.start_generation(deck, drafts, self.cfg.generation.count);
            }
        }
        self.screen = Screen::Results(Box::new(Results {
            title,
            kind,
            summary,
            missed,
            deck_id,
            generating,
        }));
    }

    // --------------------------------------------------------- generation

    /// Returns whether a job was started.
    fn start_generation(&mut self, deck: DeckId, misses: Vec<ItemDraft>, count: usize) -> bool {
        let r = (|| -> anyhow::Result<(String, Vec<ItemDraft>)> {
            let name = self
                .store
                .decks()?
                .into_iter()
                .find(|d| d.id == deck)
                .map(|d| d.name)
                .unwrap_or_default();
            Ok((name, self.store.deck_drafts(deck)?))
        })();
        let Some((name, existing)) = self.report(r) else {
            return false;
        };
        self.running_jobs += 1;
        self.set_status(format!(
            "Generating {count} new questions in the background…"
        ));
        self.jobs.generate(
            self.llm.clone(),
            &self.cfg,
            GenerateJob {
                deck,
                deck_name: name,
                existing,
                misses,
                count,
            },
        );
        true
    }

    fn on_job(&mut self, job: JobResult) {
        self.running_jobs = self.running_jobs.saturating_sub(1);
        match job {
            JobResult::Generated {
                deck,
                deck_name,
                report,
            } => {
                if let Screen::Results(r) = &mut self.screen {
                    r.generating = false;
                }
                match report {
                    Err(e) => self.set_error(format!("Generation skipped: {e}")),
                    Ok(rep) => {
                        let mut added = 0;
                        for item in &rep.accepted {
                            let r = self
                                .store
                                .add_item(deck, item, Source::Ai)
                                .map_err(anyhow::Error::from);
                            if self.report(r).is_some() {
                                added += 1;
                            }
                        }
                        let rejected = rep.rejected.len() + rep.malformed;
                        self.set_status(format!("Added {added} AI questions to \"{deck_name}\" ({rejected} rejected by the quality gate)"));
                        if matches!(self.screen, Screen::Deck(_) | Screen::Library(_)) {
                            self.refresh_current();
                        }
                    }
                }
            }
            JobResult::Judged { token, verdict } => {
                let mut wrong = false;
                let mut err = None;
                if let Some(Screen::Run(run)) = Some(&mut self.screen) {
                    if let Phase::Feedback(fb) = &mut run.phase {
                        if fb.token == token {
                            fb.judging = false;
                            match &verdict {
                                Ok(Verdict::Correct) => fb.verdict = Some(true),
                                Ok(_) => {
                                    fb.verdict = Some(false);
                                    wrong = true;
                                }
                                Err(e) => err = Some(e.clone()),
                            }
                        }
                    }
                }
                if let Some(e) = err {
                    self.set_error(format!(
                        "Judge unavailable ({e}). Mark it yourself: y = right, n = wrong"
                    ));
                }
                if wrong {
                    self.maybe_explain();
                }
            }
            JobResult::Explained { token, text } => {
                if let Screen::Run(run) = &mut self.screen {
                    if let Phase::Feedback(fb) = &mut run.phase {
                        if fb.token == token {
                            fb.explaining = false;
                            if let Ok(t) = text {
                                fb.explanation = Some(t);
                            }
                        }
                    }
                }
            }
            JobResult::Connection(r) => {
                let msg = match r {
                    Ok(models) => {
                        let want = match &self.screen {
                            Screen::Settings(s) => s.draft.llm.model.clone(),
                            _ => String::new(),
                        };
                        if models.iter().any(|m| m == &want) {
                            format!(
                                "Connected. Model \"{want}\" is available ({} models).",
                                models.len()
                            )
                        } else {
                            format!(
                                "Connected, but model \"{want}\" was not listed. Available: {}",
                                models.join(", ")
                            )
                        }
                    }
                    Err(e) => format!("Connection failed: {e}"),
                };
                if let Screen::Settings(s) = &mut self.screen {
                    s.conn_status = Some(msg);
                }
            }
        }
    }

    // ------------------------------------------------------------ results

    fn results_key(&mut self, key: KeyEvent) {
        let Screen::Results(r) = &self.screen else {
            return;
        };
        if matches!(
            key.code,
            KeyCode::Enter | KeyCode::Esc | KeyCode::Char('q') | KeyCode::Char(' ')
        ) {
            let deck = r.deck_id;
            self.back_to(deck);
        }
    }

    // ----------------------------------------------------------- settings

    fn open_stats(&mut self) {
        let offset = chrono::Local::now().offset().local_minus_utc();
        let r = self
            .store
            .stats(Utc::now(), offset)
            .map_err(anyhow::Error::from);
        if let Some(stats) = self.report(r) {
            self.screen = Screen::Stats(Box::new(stats));
        }
    }

    fn open_settings(&mut self) {
        self.screen = Screen::Settings(Box::new(SettingsView::new(self.cfg.clone())));
    }

    fn settings_key(&mut self, key: KeyEvent) {
        let Screen::Settings(sv) = &mut self.screen else {
            return;
        };
        match settings::handle_key(sv, key) {
            settings::Action::None => {}
            settings::Action::Back => {
                if sv.dirty {
                    self.modal = Some(Modal::Confirm {
                        text: "Discard unsaved settings? (y/n)".into(),
                        purpose: Purpose::DiscardSettings,
                    });
                } else {
                    let r = self.show_library(0);
                    self.report(r);
                }
            }
            settings::Action::Save => {
                let draft = sv.draft.clone();
                // A symlinked config is managed elsewhere (e.g. Home Manager,
                // which links into the read-only Nix store).
                let managed = self.config_path.as_ref().is_some_and(|p| {
                    std::fs::symlink_metadata(p).is_ok_and(|m| m.file_type().is_symlink())
                });
                if let (Some(path), false) = (&self.config_path, managed) {
                    if let Err(e) = draft.save(path) {
                        self.set_error(format!("Could not save settings: {e}"));
                        return;
                    }
                }
                self.llm = (self.factory)(&draft.llm);
                self.scheduler = Scheduler::new(draft.study.retention);
                self.cfg = draft;
                if let Screen::Settings(sv) = &mut self.screen {
                    sv.dirty = false;
                }
                if managed {
                    self.set_status(
                        "Applied for this session only: config.toml is a symlink (managed by Nix?). Edit your Nix configuration to make it permanent.",
                    );
                } else {
                    self.set_status("Settings saved");
                }
            }
            settings::Action::TestConnection => {
                sv.conn_status = Some("Testing connection…".into());
                let llm_cfg = sv.draft.llm.clone();
                self.running_jobs += 1;
                self.jobs.test_connection(llm_cfg);
            }
            settings::Action::Error(e) => self.set_error(e),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::jobs::Event;
    use meno_core::config::LlmConfig;
    use meno_core::format::parse_deck;
    use meno_core::llm::FakeLlm;
    use ratatui::backend::TestBackend;
    use ratatui::Terminal;
    use std::sync::mpsc::{channel, Receiver};
    use std::time::Duration;

    const DECK: &str = "# Deck: Bio\nTags: cells\n\nQ: What organelle produces ATP?\nA: Mitochondria\nWhy: Oxidative phosphorylation.\n";
    const GOOD: &str = r#"{"correct":5,"clear":5,"answerable":5,"reason":"ok"}"#;

    struct Harness {
        app: App,
        rx: Receiver<Event>,
        llm: Arc<FakeLlm>,
    }

    fn harness(deck: &str, mut cfg: Config, replies: Vec<&'static str>) -> Harness {
        let (tx, rx) = channel();
        let llm = Arc::new(FakeLlm::ok(replies));
        let l2 = llm.clone();
        let factory: LlmFactory = Box::new(move |_: &LlmConfig| l2.clone() as Arc<dyn Llm>);
        let mut store = Store::open_in_memory().unwrap();
        if !deck.is_empty() {
            store.import_deck(&parse_deck(deck).unwrap()).unwrap();
        }
        cfg.generation.count = cfg.generation.count.min(5);
        let app = App::new(store, cfg, None, Jobs::new(tx), factory).unwrap();
        Harness { app, rx, llm }
    }

    fn no_gen() -> Config {
        let mut c = Config::default();
        c.generation.count = 0;
        c
    }

    impl Harness {
        fn key(&mut self, c: char) {
            self.app
                .on_key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE));
        }
        fn code(&mut self, k: KeyCode) {
            self.app.on_key(KeyEvent::new(k, KeyModifiers::NONE));
        }
        fn type_str(&mut self, s: &str) {
            for c in s.chars() {
                self.key(c);
            }
        }
        /// Wait for one background job to finish and apply it.
        fn job(&mut self) {
            let ev = self
                .rx
                .recv_timeout(Duration::from_secs(5))
                .expect("a job result");
            self.app.on_event(ev);
        }
        fn feedback(&self) -> &Feedback {
            match &self.app.screen {
                Screen::Run(r) => match &r.phase {
                    Phase::Feedback(f) => f,
                    _ => panic!("not in feedback"),
                },
                _ => panic!("not in a run"),
            }
        }
        fn screen_name(&self) -> &'static str {
            match self.app.screen {
                Screen::Library(_) => "library",
                Screen::Deck(_) => "deck",
                Screen::Run(_) => "run",
                Screen::Results(_) => "results",
                Screen::Settings(_) => "settings",
                Screen::Stats(_) => "stats",
            }
        }
        fn text(&self) -> String {
            let mut t = Terminal::new(TestBackend::new(100, 30)).unwrap();
            t.draw(|f| crate::ui::draw(f, &self.app)).unwrap();
            let buf = t.backend().buffer().clone();
            (0..buf.area.height)
                .map(|y| {
                    (0..buf.area.width)
                        .map(|x| buf[(x, y)].symbol().to_string())
                        .collect::<String>()
                })
                .collect::<Vec<_>>()
                .join("\n")
        }
    }

    #[test]
    fn imports_a_deck_through_the_prompt() {
        let mut h = harness("", no_gen(), vec![]);
        assert!(h.text().contains("No decks yet"));
        let dir = std::env::temp_dir().join(format!("meno-app-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("bio.txt");
        std::fs::write(&file, DECK).unwrap();
        h.key('i');
        h.type_str(file.to_str().unwrap());
        h.code(KeyCode::Enter);
        assert!(h.app.modal.is_none());
        assert!(h.text().contains("Bio"), "{}", h.text());
        assert!(h.app.status.as_ref().unwrap().text.contains("Imported"));
        // A bad path reports an error and stays usable.
        h.key('i');
        h.type_str("/nonexistent/x.txt");
        h.code(KeyCode::Enter);
        assert!(h.app.status.as_ref().unwrap().error);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn correct_test_answer_with_high_confidence_is_recorded_as_easy() {
        let mut h = harness(DECK, no_gen(), vec![]);
        h.code(KeyCode::Enter); // open deck
        assert_eq!(h.screen_name(), "deck");
        h.key('t');
        assert_eq!(h.screen_name(), "run");
        h.type_str("mitochondria");
        h.code(KeyCode::Enter);
        assert!(h.text().contains("How sure are you?"));
        h.key('3');
        assert_eq!(h.feedback().verdict, Some(true));
        assert!(h.text().contains("Correct"));
        h.code(KeyCode::Enter);
        assert_eq!(h.screen_name(), "results");
        assert!(h.text().contains("1/1"));
        let item = h.app.store.items(1).unwrap()[0].id;
        let st = h
            .app
            .store
            .memory_state(item)
            .unwrap()
            .expect("state recorded");
        assert_eq!(st.reps, 1);
        // Easy schedules further out than Good would.
        let good = Scheduler::default().review(None, Rating::Good, st.last_review);
        assert!(st.due > good.due);
    }

    #[test]
    fn wrong_answer_can_be_overridden_and_shows_stored_explanation() {
        let mut cfg = no_gen();
        cfg.study.ask_confidence = false;
        let mut h = harness(DECK, cfg, vec![]);
        h.code(KeyCode::Enter);
        h.key('t');
        h.type_str("ribosome");
        h.code(KeyCode::Enter);
        assert_eq!(h.feedback().verdict, Some(false));
        let text = h.text();
        assert!(
            text.contains("Incorrect") && text.contains("Oxidative phosphorylation"),
            "{text}"
        );
        h.key('y'); // "I was actually right"
        h.code(KeyCode::Enter);
        assert_eq!(h.app.store.session_summary(1).unwrap().correct, 1);
    }

    #[test]
    fn ambiguous_answer_is_judged_by_the_model() {
        let mut cfg = no_gen();
        cfg.study.ask_confidence = false;
        let mut h = harness(DECK, cfg, vec!["CORRECT"]);
        h.code(KeyCode::Enter);
        h.key('t');
        h.type_str("the mitochondria of the cell");
        h.code(KeyCode::Enter);
        assert!(h.feedback().judging && h.feedback().verdict.is_none());
        assert!(h.text().contains("Checking with the model"));
        h.code(KeyCode::Enter); // cannot advance while undecided
        assert_eq!(h.screen_name(), "run");
        h.job();
        assert_eq!(h.feedback().verdict, Some(true));
    }

    #[test]
    fn unreachable_judge_falls_back_to_self_grading() {
        let mut cfg = no_gen();
        cfg.study.ask_confidence = false;
        let mut h = harness(DECK, cfg, vec![]); // FakeLlm with no replies = unreachable
        h.code(KeyCode::Enter);
        h.key('t');
        h.type_str("the mitochondria of the cell");
        h.code(KeyCode::Enter);
        h.job();
        assert!(h.app.status.as_ref().unwrap().error);
        assert!(h.text().contains("y / n") || h.text().contains("y = right"));
        h.key('y');
        h.code(KeyCode::Enter);
        assert_eq!(h.screen_name(), "results");
    }

    #[test]
    fn wrong_choice_explanation_prompt_names_the_option_picked() {
        let mut cfg = no_gen();
        cfg.study.ask_confidence = false;
        let mut h = harness(
            "# Deck: D\n\nQ: Which is a prokaryote?\n- [ ] Yeast\n- [x] E. coli\n",
            cfg,
            vec!["Yeast is a fungus."],
        );
        h.code(KeyCode::Enter);
        h.key('t');
        h.key('1');
        h.job();
        let seen = h.llm.seen.lock().unwrap();
        assert!(
            seen[0][1].content.contains("Learner's answer: Yeast"),
            "{}",
            seen[0][1].content
        );
    }

    #[test]
    fn wrong_answer_without_stored_explanation_asks_the_model() {
        let mut cfg = no_gen();
        cfg.study.ask_confidence = false;
        let mut h = harness(
            "# Deck: D\n\nQ: 2+2?\nA: 4\n",
            cfg,
            vec!["Because 2+2 is 4."],
        );
        h.code(KeyCode::Enter);
        h.key('t');
        h.type_str("5");
        h.code(KeyCode::Enter);
        h.job();
        assert_eq!(
            h.feedback().explanation.as_deref(),
            Some("Because 2+2 is 4.")
        );
    }

    #[test]
    fn finishing_a_test_generates_ai_questions_in_the_background() {
        let gen =
            r#"[{"type":"short","question":"Which organelle holds DNA?","answers":["Nucleus"]}]"#;
        let mut cfg = Config::default();
        cfg.study.ask_confidence = false;
        cfg.generation.count = 1;
        let mut h = harness(DECK, cfg, vec![gen, GOOD]);
        h.code(KeyCode::Enter);
        h.key('t');
        h.type_str("wrong");
        h.code(KeyCode::Enter);
        assert_eq!(h.feedback().verdict, Some(false));
        h.code(KeyCode::Enter);
        assert_eq!(h.screen_name(), "results");
        assert!(matches!(&h.app.screen, Screen::Results(r) if r.generating));
        h.job();
        let items = h.app.store.items(1).unwrap();
        assert_eq!(items.len(), 2);
        assert_eq!(items[1].source, Source::Ai);
        assert_eq!(items[1].draft.prompt, "Which organelle holds DNA?");
        assert!(h
            .app
            .status
            .as_ref()
            .unwrap()
            .text
            .contains("Added 1 AI questions"));
        assert!(matches!(&h.app.screen, Screen::Results(r) if !r.generating));
        let seen = h.llm.seen.lock().unwrap();
        assert!(
            seen[0][1].content.contains("What organelle produces ATP?"),
            "prompt should include the missed question"
        );
    }

    #[test]
    fn flashcards_record_ratings_and_empty_queue_is_friendly() {
        let mut h = harness(DECK, no_gen(), vec![]);
        h.key('f');
        assert!(h.text().contains("Flashcards"));
        assert!(
            !h.text().contains("Mitochondria"),
            "answer hidden before reveal"
        );
        h.key(' ');
        assert!(h.text().contains("Mitochondria"));
        h.key('3');
        assert_eq!(h.screen_name(), "results");
        let st = h.app.store.memory_state(1).unwrap().unwrap();
        assert_eq!(st.reps, 1);
        h.code(KeyCode::Enter);
        h.key('f');
        assert_eq!(h.screen_name(), "deck");
        assert!(h.app.status.as_ref().unwrap().text.contains("Nothing due"));
    }

    #[test]
    fn flagging_during_study_excludes_the_item_and_deleting_asks_first() {
        let mut h = harness(DECK, no_gen(), vec![]);
        h.key('f');
        h.key(' ');
        h.key('x');
        assert!(h.app.store.item(1).unwrap().unwrap().flagged);
        h.key('3');
        h.code(KeyCode::Enter);
        h.code(KeyCode::Enter); // open deck
        h.key('d');
        assert!(matches!(h.app.modal, Some(Modal::Confirm { .. })));
        h.key('n');
        assert!(h.app.store.item(1).unwrap().is_some());
        h.key('d');
        h.key('y');
        assert!(h.app.store.item(1).unwrap().is_none());
    }

    #[test]
    fn cloze_and_choice_questions_are_answerable() {
        let deck = "# Deck: Mixed\n\nC: Water is {{polar}} and {{bent}}.\n\nQ: Pick\n- [ ] no\n- [x] yes\n";
        let mut cfg = no_gen();
        cfg.study.ask_confidence = false;
        cfg.study.test_length = 10;
        let mut h = harness(deck, cfg, vec![]);
        h.code(KeyCode::Enter);
        h.key('t');
        // Items are shuffled; answer whichever comes first, then the other.
        for _ in 0..2 {
            let is_cloze = matches!(&h.app.screen, Screen::Run(r) if matches!(r.item().draft.kind, Kind::Cloze));
            if is_cloze {
                h.type_str("polar");
                h.code(KeyCode::Enter);
                h.type_str("bent");
                h.code(KeyCode::Enter);
            } else {
                h.key('2');
            }
            assert_eq!(h.feedback().verdict, Some(true));
            h.code(KeyCode::Enter);
        }
        assert_eq!(h.screen_name(), "results");
        assert!(h.text().contains("2/2"));
    }

    #[test]
    fn escape_ends_a_run_and_keeps_answers() {
        let mut cfg = no_gen();
        cfg.study.ask_confidence = false;
        let mut h = harness("# Deck: D\n\nQ: a?\nA: a\n\nQ: b?\nA: b\n", cfg, vec![]);
        h.code(KeyCode::Enter);
        h.key('t');
        h.code(KeyCode::Esc); // nothing answered: straight back
        assert_eq!(h.screen_name(), "deck");
        h.key('t');
        let first = match &h.app.screen {
            Screen::Run(r) => r.item().draft.prompt.trim_end_matches('?').to_string(),
            _ => unreachable!(),
        };
        h.type_str(&first);
        h.code(KeyCode::Enter);
        h.code(KeyCode::Enter);
        h.code(KeyCode::Esc);
        assert!(matches!(h.app.modal, Some(Modal::Confirm { .. })));
        h.key('y');
        assert_eq!(h.screen_name(), "results");
        assert!(h.text().contains("1/1"));
    }

    #[test]
    fn settings_edit_validate_and_save() {
        let dir = std::env::temp_dir().join(format!("meno-set-{}", std::process::id()));
        let path = dir.join("config.toml");
        let mut h = harness(DECK, no_gen(), vec![]);
        h.app.config_path = Some(path.clone());
        h.key('s');
        assert_eq!(h.screen_name(), "settings");
        h.key('j'); // Model
        h.code(KeyCode::Enter);
        h.app
            .on_key(KeyEvent::new(KeyCode::Char('u'), KeyModifiers::CONTROL));
        h.type_str("llama3");
        h.code(KeyCode::Enter);
        assert!(h.text().contains("unsaved"));
        h.key('j');
        h.key('j');
        h.key('j'); // Temperature
        h.code(KeyCode::Enter);
        h.app
            .on_key(KeyEvent::new(KeyCode::Char('u'), KeyModifiers::CONTROL));
        h.type_str("99");
        h.code(KeyCode::Enter);
        assert!(
            h.app.status.as_ref().unwrap().error,
            "out-of-range value rejected"
        );
        h.key('s');
        let saved = Config::load(&path).unwrap();
        assert_eq!(saved.llm.model, "llama3");
        assert_eq!(h.app.cfg.llm.model, "llama3");
        assert_eq!(saved.llm.temperature, Config::default().llm.temperature);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn settings_connection_test_reports_through_the_job_channel() {
        let mut h = harness(DECK, no_gen(), vec![]);
        h.key('s');
        h.app.cfg.llm.base_url = "http://127.0.0.1:1/v1".into();
        if let Screen::Settings(sv) = &mut h.app.screen {
            sv.draft.llm.base_url = "http://127.0.0.1:1/v1".into();
            sv.draft.llm.timeout_secs = 2;
        }
        h.key('t');
        h.job();
        assert!(h.text().contains("Connection failed"), "{}", h.text());
    }

    #[test]
    fn every_screen_renders_at_small_sizes_without_panicking() {
        let mut h = harness(DECK, no_gen(), vec![]);
        for (w, h_) in [(20u16, 6u16), (60, 15), (140, 50)] {
            let mut t = Terminal::new(TestBackend::new(w, h_)).unwrap();
            t.draw(|f| crate::ui::draw(f, &h.app)).unwrap();
        }
        h.key('?');
        let mut t = Terminal::new(TestBackend::new(30, 8)).unwrap();
        t.draw(|f| crate::ui::draw(f, &h.app)).unwrap();
        h.key('x');
        h.code(KeyCode::Enter);
        for _ in 0..3 {
            let mut t = Terminal::new(TestBackend::new(40, 10)).unwrap();
            t.draw(|f| crate::ui::draw(f, &h.app)).unwrap();
            h.key('t');
            h.type_str("x");
            h.code(KeyCode::Enter);
            h.key('1');
            let mut t = Terminal::new(TestBackend::new(40, 10)).unwrap();
            t.draw(|f| crate::ui::draw(f, &h.app)).unwrap();
            h.code(KeyCode::Esc);
        }
        h.key('s');
        let mut t = Terminal::new(TestBackend::new(40, 10)).unwrap();
        t.draw(|f| crate::ui::draw(f, &h.app)).unwrap();
    }
}

#[cfg(test)]
mod choice_text_tests {
    use super::*;
    use meno_core::format::parse_deck;

    #[test]
    fn multiple_choice_answers_are_described_by_their_text() {
        let d = parse_deck("Q: Pick\n- [ ] Yeast\n- [x] E. coli\n")
            .unwrap()
            .items
            .remove(0);
        assert_eq!(given_text(&d, &Given::Choice(0)), "Yeast");
        assert_eq!(given_text(&d, &Given::Choice(1)), "E. coli");
        assert_eq!(
            given_text(&d, &Given::Choice(9)),
            "option 10",
            "out of range falls back safely"
        );
        let cloze = parse_deck("C: {{a}} and {{b}}\n").unwrap().items.remove(0);
        assert_eq!(
            given_text(&cloze, &Given::Blanks(vec!["a".into(), "b".into()])),
            "a; b"
        );
    }
}

#[cfg(test)]
mod stats_and_anki_tests {
    use super::*;
    use crate::jobs::Event;
    use meno_core::format::parse_deck;
    use meno_core::llm::FakeLlm;
    use ratatui::backend::TestBackend;
    use ratatui::Terminal;
    use std::sync::mpsc::channel;

    fn app() -> App {
        let (tx, _rx) = channel::<Event>();
        let mut store = Store::open_in_memory().unwrap();
        store
            .import_deck(
                &parse_deck("# Deck: Bio\nTags: cells\n\nQ: a?\nA: a\n\nC: {{x}} marks\n").unwrap(),
            )
            .unwrap();
        let llm = Arc::new(FakeLlm::ok([]));
        let factory: LlmFactory = Box::new(move |_| llm.clone() as Arc<dyn Llm>);
        App::new(store, Config::default(), None, Jobs::new(tx), factory).unwrap()
    }

    fn key(app: &mut App, c: char) {
        app.on_key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE));
    }

    fn screen_text(app: &App) -> String {
        let mut t = Terminal::new(TestBackend::new(110, 40)).unwrap();
        t.draw(|f| crate::ui::draw(f, app)).unwrap();
        let buf = t.backend().buffer().clone();
        (0..buf.area.height)
            .map(|y| {
                (0..buf.area.width)
                    .map(|x| buf[(x, y)].symbol().to_string())
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    #[test]
    fn stats_screen_shows_decks_streak_and_returns() {
        let mut a = app();
        key(&mut a, 'f');
        for _ in 0..2 {
            key(&mut a, ' '); // reveal
            key(&mut a, '3'); // good
        }
        a.on_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)); // results -> deck
        a.on_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)); // -> library
        key(&mut a, 'S');
        assert!(matches!(a.screen, Screen::Stats(_)));
        let text = screen_text(&a);
        assert!(text.contains("1 day streak"), "{text}");
        assert!(text.contains("Bio") && text.contains("100%"), "{text}");
        assert!(
            text.contains("cells"),
            "deck tag appears in accuracy by tag: {text}"
        );
        assert!(text.contains("due, next 7 days"));
        a.on_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
        assert!(matches!(a.screen, Screen::Library(_)));
    }

    #[test]
    fn exports_for_anki_from_the_deck_screen() {
        let mut a = app();
        a.on_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        key(&mut a, 'E');
        assert!(matches!(a.modal, Some(Modal::Prompt { .. })));
        let out = std::env::temp_dir().join(format!("meno-anki-{}.txt", std::process::id()));
        // Replace the default file name with our temp path.
        a.on_key(KeyEvent::new(KeyCode::Char('u'), KeyModifiers::CONTROL));
        for c in out.to_str().unwrap().chars() {
            key(&mut a, c);
        }
        a.on_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        assert!(
            a.status.as_ref().unwrap().text.contains("2 notes"),
            "{:?}",
            a.status.as_ref().map(|s| &s.text)
        );
        let text = std::fs::read_to_string(&out).unwrap();
        assert!(text.starts_with("#separator:tab"));
        assert!(text.contains("Cloze\t{{c1::x}} marks"));
        std::fs::remove_file(&out).ok();
    }
}

#[cfg(test)]
mod managed_config_tests {
    use super::*;
    use meno_core::llm::FakeLlm;
    use std::sync::mpsc::channel;

    #[test]
    fn symlinked_config_is_left_alone_and_the_user_is_told_why() {
        let dir = std::env::temp_dir().join(format!("meno-managed-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let target = dir.join("store-config.toml");
        std::fs::write(&target, "[llm]\nmodel = \"managed\"\n").unwrap();
        let link = dir.join("config.toml");
        std::os::unix::fs::symlink(&target, &link).unwrap();

        let (tx, _rx) = channel();
        let llm = Arc::new(FakeLlm::ok([]));
        let factory: LlmFactory = Box::new(move |_| llm.clone() as Arc<dyn Llm>);
        let mut app = App::new(
            Store::open_in_memory().unwrap(),
            Config::load(&link).unwrap(),
            Some(link.clone()),
            Jobs::new(tx),
            factory,
        )
        .unwrap();
        let key = |app: &mut App, c: KeyCode| app.on_key(KeyEvent::new(c, KeyModifiers::NONE));
        key(&mut app, KeyCode::Char('s')); // settings
        key(&mut app, KeyCode::Char('j')); // Model
        key(&mut app, KeyCode::Enter);
        app.on_key(KeyEvent::new(KeyCode::Char('u'), KeyModifiers::CONTROL));
        for c in "session-only".chars() {
            key(&mut app, KeyCode::Char(c));
        }
        key(&mut app, KeyCode::Enter);
        key(&mut app, KeyCode::Char('s')); // save

        let status = app.status.as_ref().unwrap();
        assert!(
            !status.error && status.text.contains("this session only"),
            "{}",
            status.text
        );
        assert_eq!(app.cfg.llm.model, "session-only", "applied in memory");
        assert!(
            std::fs::read_to_string(&target)
                .unwrap()
                .contains("managed"),
            "the managed file is untouched"
        );
        assert!(
            std::fs::symlink_metadata(&link)
                .unwrap()
                .file_type()
                .is_symlink(),
            "still a symlink"
        );
        std::fs::remove_dir_all(&dir).ok();
    }
}

#[cfg(test)]
mod offline_tests {
    use super::*;
    use meno_core::format::parse_deck;
    use meno_core::llm::FakeLlm;
    use std::sync::mpsc::channel;
    use std::time::Duration;

    #[test]
    fn everything_but_the_model_features_works_with_the_server_down() {
        let (tx, rx) = channel();
        let llm = Arc::new(FakeLlm::ok([])); // every call fails as unreachable
        let factory: LlmFactory = Box::new(move |_| llm.clone() as Arc<dyn Llm>);
        let mut store = Store::open_in_memory().unwrap();
        store
            .import_deck(&parse_deck("# Deck: D\n\nQ: 2+2?\nA: 4\n").unwrap())
            .unwrap();
        let mut cfg = Config::default();
        cfg.study.ask_confidence = false;
        cfg.generation.count = 3;
        let mut app = App::new(store, cfg, None, Jobs::new(tx), factory).unwrap();
        let key = |app: &mut App, c: KeyCode| app.on_key(KeyEvent::new(c, KeyModifiers::NONE));

        key(&mut app, KeyCode::Enter); // open deck
        key(&mut app, KeyCode::Char('t'));
        key(&mut app, KeyCode::Char('4'));
        key(&mut app, KeyCode::Enter); // submit
        key(&mut app, KeyCode::Enter); // next -> results
        assert!(
            matches!(app.screen, Screen::Results(_)),
            "the test finished normally"
        );
        assert_eq!(
            app.store.session_summary(1).unwrap().correct,
            1,
            "and was recorded"
        );

        let ev = rx
            .recv_timeout(Duration::from_secs(5))
            .expect("generation attempt reports back");
        app.on_event(ev);
        let status = app.status.as_ref().unwrap();
        assert!(
            status.error && status.text.starts_with("Generation skipped:"),
            "{}",
            status.text
        );
        assert_eq!(app.running_jobs, 0, "no stuck spinner");
        assert!(matches!(&app.screen, Screen::Results(r) if !r.generating));
        assert_eq!(app.store.items(1).unwrap().len(), 1, "deck unchanged");
    }
}
