//! Application state and key handling. Rendering lives in `ui/`.
//!
//! `App` owns the data every screen shares; each screen's behaviour (its
//! state, its keys and its key hint) lives in its own module.

mod deck;
mod generation;
mod job_events;
mod keys;
mod library;
mod modals;
mod notes;
mod prefs;
mod results;

mod run_host;
mod stats;
#[cfg(test)]
mod tests;

use std::path::PathBuf;
use std::sync::Arc;

use meno_core::config::Config;
use meno_core::input::{KeyCode, KeyEvent, KeyModifiers};
use meno_core::llm::Llm;
use meno_core::schedule::Scheduler;
use meno_core::store::{DeckId, Store};

use crate::events::Event;
use crate::settings::SettingsView;
use meno_core::session::jobs::{Jobs, LlmFactory};

pub use deck::{DeckView, ItemRow, Pane};
pub use library::Library;
pub use meno_core::session::desk::Results;
pub use meno_core::session::run::{
    Active, AnswerState, Explanation, Feedback, Mark, Phase, Run, RunKind, Step,
};
pub use modals::Modal;

#[allow(clippy::large_enum_variant)] // one screen at a time
pub enum Screen {
    Library(Library),
    Deck(DeckView),
    Run(Box<Run>),
    Results(Box<Results>),
    Settings(Box<SettingsView>),
    Stats(Box<meno_core::stats::Stats>),
}

pub struct Status {
    pub text: String,
    pub error: bool,
}

/// Everything that follows from the configuration. It is built in exactly one
/// place, so a setting that changes it cannot be applied to only some of it.
struct Derived {
    llm: Arc<dyn Llm>,
    scheduler: Scheduler,
}

impl Derived {
    fn from(cfg: &Config, factory: &LlmFactory) -> Self {
        Derived {
            llm: factory(&cfg.llm),
            scheduler: Scheduler::new(cfg.study.retention),
        }
    }
}

pub struct App {
    pub store: Store,
    pub cfg: Config,
    pub config_path: Option<PathBuf>,
    pub screen: Screen,
    pub modal: Option<Modal>,
    pub status: Option<Status>,
    pub quit: bool,
    pub spinner: usize,
    /// Where the file picker opens: the folder of the last import, else the working directory.
    pub import_dir: PathBuf,
    /// Where the folder browser for an export opens: the last one used, else the setting.
    pub export_dir: PathBuf,
    /// Set when the AI model cannot be reached or lacks the chosen model; shown
    /// on the library until a connection test succeeds.
    pub model_problem: Option<String>,
    jobs: Jobs,
    factory: LlmFactory,
    derived: Derived,
    /// A merge of categories the model proposed, waiting for the learner's yes.
    pending_merge: Option<(meno_core::store::DeckId, Vec<(String, String)>)>,
    rng: fastrand::Rng,
}

impl App {
    pub fn new(
        store: Store,
        cfg: Config,
        config_path: Option<PathBuf>,
        jobs: Jobs,
        factory: LlmFactory,
    ) -> anyhow::Result<Self> {
        let derived = Derived::from(&cfg, &factory);
        let mut app = App {
            store,
            cfg,
            config_path,
            screen: Screen::Library(Library::default()),
            modal: None,
            status: None,
            quit: false,
            spinner: 0,
            import_dir: std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")),
            export_dir: PathBuf::new(),
            model_problem: None,
            jobs,
            factory,
            derived,
            pending_merge: None,
            rng: fastrand::Rng::new(),
        };
        app.show_library(0)?;
        Ok(app)
    }

    /// Check the AI model in the background; a problem is shown on the library.
    pub fn check_connection(&mut self) {
        self.jobs.test_connection(self.cfg.llm.clone());
    }

    /// Background jobs started whose reply has not been handled yet.
    pub fn running_jobs(&self) -> usize {
        self.jobs.pending()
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

    /// Show an error in the status bar and return `None`, or pass the value through.
    fn report<T, E: Into<anyhow::Error>>(&mut self, r: Result<T, E>) -> Option<T> {
        match r {
            Ok(v) => Some(v),
            Err(e) => {
                self.set_error(format!("{:#}", e.into()));
                None
            }
        }
    }

    /// Return to a deck, or to the library when there is none.
    fn back_to(&mut self, deck: Option<DeckId>) {
        let r = match deck {
            Some(d) => self.show_deck(d, 0),
            None => self.show_library(0),
        };
        self.report(r);
    }

    /// Reload the deck or library screen in place, keeping the selection.
    fn refresh_current(&mut self) {
        let r = match &self.screen {
            Screen::Deck(dv) => self.show_deck(dv.deck.id, dv.sel),
            Screen::Library(l) => self.show_library(l.sel),
            _ => Ok(()),
        };
        self.report(r);
    }

    // ------------------------------------------------------------- events

    pub fn on_event(&mut self, ev: Event) {
        match ev {
            Event::Key(k) => self.on_key(k),
            Event::Resize => {}
            Event::Tick(now) => {
                if self.running_jobs() > 0 {
                    self.spinner = self.spinner.wrapping_add(1);
                }
                self.tick_run(now);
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
        if self.running_jobs() == 0 {
            self.status = None;
        }
        match &self.screen {
            Screen::Library(_) => self.library_key(key),
            Screen::Deck(_) => self.deck_key(key),
            Screen::Run(_) => self.run_key(key),
            Screen::Results(_) => self.results_key(key),
            Screen::Settings(_) => self.settings_key(key),
            Screen::Stats(_) => self.stats_key(key),
        }
    }

    /// The key hint for whatever is on screen, written next to the handlers it describes.
    pub fn hint(&self) -> String {
        if let Some(m) = &self.modal {
            return modals::hint(m);
        }
        match &self.screen {
            Screen::Library(_) => library::hint(),
            Screen::Deck(dv) => deck::hint(dv),
            Screen::Run(r) => r.hint(),
            Screen::Results(_) => results::hint(),
            Screen::Settings(sv) => prefs::hint(sv),
            Screen::Stats(_) => stats::hint(),
        }
    }
}
