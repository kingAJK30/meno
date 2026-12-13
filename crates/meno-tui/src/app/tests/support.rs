//! One harness for every scenario test: an app over an in-memory store, a
//! scripted model, and a clock the test controls.

use std::sync::mpsc::{channel, Receiver};
use std::sync::Arc;
use std::time::{Duration, Instant};

use meno_core::config::{Config, LlmConfig};
use meno_core::format::parse_deck;
use meno_core::input::{KeyCode, KeyEvent, KeyModifiers};
use meno_core::llm::{FakeLlm, Llm};
use meno_core::model::Kind;
use meno_core::store::{Item, Store};
use ratatui::backend::TestBackend;
use ratatui::Terminal;

use crate::app::{App, Feedback, Phase, Run, Screen};
use crate::events::Event;
use meno_core::session::jobs::{Jobs, LlmFactory};

/// A verifier reply that passes everything.
pub const GOOD: &str = r#"{"correct":5,"clear":5,"answerable":5,"duplicate":false,"reason":"ok"}"#;

pub struct TestApp {
    pub app: App,
    pub llm: Arc<FakeLlm>,
    rx: Receiver<Event>,
    clock: Instant,
}

/// Config with generation off, which is what most scenarios want.
pub fn quiet() -> Config {
    let mut c = Config::default();
    c.ocr.command = String::new(); // no real Tesseract in scenario tests
    c.generation.count = 0;
    c.study.ask_confidence = true;
    c
}

/// `quiet()` without the confidence prompt.
pub fn quick() -> Config {
    let mut c = quiet();
    c.study.ask_confidence = false;
    c
}

impl TestApp {
    /// `deck` is deck-file text to import ("" for none). `replies` are what the model says, in order;
    /// once they run out the model is unreachable.
    pub fn new(deck: &str, cfg: Config, replies: Vec<&'static str>) -> Self {
        let (tx, rx) = channel();
        let llm = Arc::new(FakeLlm::ok(replies));
        let shared = llm.clone();
        let factory: LlmFactory = Box::new(move |_: &LlmConfig| shared.clone() as Arc<dyn Llm>);
        let mut store = Store::open_in_memory().unwrap();
        if !deck.is_empty() {
            store.import_deck(&parse_deck(deck).unwrap()).unwrap();
        }
        let app = App::new(
            store,
            cfg,
            None,
            Jobs::new({
                let tx = tx.clone();
                move |r| {
                    let _ = tx.send(Event::Job(r));
                }
            }),
            factory,
        )
        .unwrap();
        TestApp {
            app,
            llm,
            rx,
            clock: Instant::now(),
        }
    }

    // ----------------------------------------------------------------- input

    pub fn key(&mut self, c: char) {
        self.code(KeyCode::Char(c));
    }

    pub fn code(&mut self, k: KeyCode) {
        self.app.on_key(KeyEvent::new(k, KeyModifiers::NONE));
    }

    pub fn ctrl(&mut self, c: char) {
        self.app
            .on_key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::CONTROL));
    }

    pub fn type_str(&mut self, s: &str) {
        for c in s.chars() {
            self.key(c);
        }
    }

    /// Enter. On the library it opens the deck (as `o`), so scenarios that
    /// predate Enter-starts-studying keep their meaning; use `press_enter`
    /// for the real key there.
    pub fn enter(&mut self) {
        if matches!(self.app.screen, crate::app::Screen::Library(_)) && self.app.modal.is_none() {
            self.key('o');
        } else {
            self.code(KeyCode::Enter);
        }
    }

    pub fn press_enter(&mut self) {
        self.code(KeyCode::Enter);
    }

    /// Let `ms` of fake time pass, delivering one tick at the end.
    pub fn tick(&mut self, ms: u64) {
        self.clock += Duration::from_millis(ms);
        self.app.on_event(Event::Tick(self.clock));
    }

    /// Wait for one background job to finish and apply its result.
    pub fn job(&mut self) {
        let ev = self.take_job();
        self.app.on_event(ev);
    }

    /// Wait for one background job to finish, but hold its result back so a test
    /// can choose exactly when it lands.
    pub fn take_job(&mut self) -> Event {
        self.rx
            .recv_timeout(Duration::from_secs(5))
            .expect("a job result")
    }

    pub fn apply(&mut self, ev: Event) {
        self.app.on_event(ev);
    }

    // ---------------------------------------------------------------- reading

    pub fn screen_name(&self) -> &'static str {
        match self.app.screen {
            Screen::Library(_) => "library",
            Screen::Deck(_) => "deck",
            Screen::Run(_) => "run",
            Screen::Results(_) => "results",
            Screen::Settings(_) => "settings",
            Screen::Stats(_) => "stats",
        }
    }

    pub fn run(&self) -> &Run {
        match &self.app.screen {
            Screen::Run(r) => r,
            _ => panic!("not in a run (on the {} screen)", self.screen_name()),
        }
    }

    /// The question on screen.
    pub fn item(&self) -> &Item {
        self.run().item().expect("a question is showing")
    }

    pub fn prompt(&self) -> String {
        self.item().draft.prompt.clone()
    }

    /// The first accepted answer of the short-answer question on screen.
    pub fn right_answer(&self) -> String {
        match &self.item().draft.kind {
            Kind::Short { answers } => answers[0].clone(),
            k => panic!("not a short-answer question: {k:?}"),
        }
    }

    pub fn feedback(&self) -> &Feedback {
        match &self.run().phase {
            Phase::Active(a) => match &a.step {
                crate::app::Step::Feedback(fb) => fb,
                _ => panic!("not showing feedback"),
            },
            Phase::Waiting => panic!("waiting for questions"),
        }
    }

    pub fn verdict(&self) -> Option<bool> {
        self.feedback().verdict()
    }

    pub fn in_feedback(&self) -> bool {
        matches!(&self.app.screen, Screen::Run(r) if matches!(&r.phase, Phase::Active(a) if matches!(a.step, crate::app::Step::Feedback(_))))
    }

    pub fn waiting(&self) -> bool {
        matches!(&self.app.screen, Screen::Run(r) if matches!(r.phase, Phase::Waiting))
    }

    pub fn status(&self) -> Option<&crate::app::Status> {
        self.app.status.as_ref()
    }

    pub fn status_text(&self) -> String {
        self.status().map(|s| s.text.clone()).unwrap_or_default()
    }

    pub fn status_is_error(&self) -> bool {
        self.status().is_some_and(|s| s.error)
    }

    /// Reviews recorded in session 1.
    pub fn recorded(&self) -> usize {
        self.app.store.session_summary(1).unwrap().total
    }

    /// What the whole screen shows, as text, at `w` x `h` cells.
    pub fn text_at(&self, w: u16, h: u16) -> String {
        let mut t = Terminal::new(TestBackend::new(w, h)).unwrap();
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

    pub fn text(&self) -> String {
        self.text_at(110, 34)
    }

    // ------------------------------------------------------------ endless flow

    /// Answer the question on screen the way an endless session is played: type the
    /// right answer (or a wrong one) and get past the feedback.
    pub fn answer(&mut self, correct: bool) {
        let typed = if correct {
            self.right_answer()
        } else {
            "zzz".to_string()
        };
        self.type_str(&typed);
        self.enter();
        assert!(
            self.in_feedback(),
            "endless asks no confidence question; it goes straight to feedback"
        );
        let ms = self.app.cfg.study.endless_auto_advance_ms;
        if correct {
            self.tick(0); // starts the pause
            self.tick(ms + 1); // the pause is over
        } else {
            self.tick(0);
            self.tick(ms + 1);
            assert!(self.in_feedback(), "a wrong answer waits for you");
            self.enter();
        }
    }
}
