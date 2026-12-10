//! Flashcards: reveal the answer, then rate your recall.

use chrono::Utc;
use meno_core::schedule::Rating;
use meno_core::store::DeckId;
use meno_core::study::QueueOptions;
use ratatui::crossterm::event::{KeyCode, KeyEvent};

use super::{Active, Phase, Questions, RunKind, Step};
use crate::app::{App, Screen};

impl App {
    pub(in crate::app) fn start_cards(&mut self, decks: Vec<DeckId>, title: String) {
        let opts = QueueOptions {
            new_per_deck: self.cfg.study.new_per_deck,
            interleave: self.cfg.study.interleave,
        };
        let r = self.store.study_queue(&decks, Utc::now(), &opts);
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
            Questions::fixed(items),
        );
    }

    pub(super) fn front_key(&mut self, key: KeyEvent) {
        if !matches!(key.code, KeyCode::Enter | KeyCode::Char(' ')) {
            return;
        }
        let Screen::Run(run) = &mut self.screen else {
            return;
        };
        if let Phase::Active(Active { step, .. }) = &mut run.phase {
            *step = Step::Back;
        }
    }

    pub(super) fn card_back_key(&mut self, key: KeyEvent) {
        let rating = match key.code {
            KeyCode::Char('1') => Rating::Again,
            KeyCode::Char('2') => Rating::Hard,
            KeyCode::Char('3') | KeyCode::Enter | KeyCode::Char(' ') => Rating::Good,
            KeyCode::Char('4') => Rating::Easy,
            KeyCode::Char('x') => return self.toggle_current_flag(),
            _ => return,
        };
        self.record_answer(rating, rating != Rating::Again, None, None);
    }
}
