//! The answer field for one question, independent of what happens to the answer.

use meno_core::grade::Given;
use meno_core::model::{ItemDraft, Kind};
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use crate::input::TextInput;

/// What Enter does on an empty answer.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Blank {
    /// Submit it: an empty answer is a way of giving up.
    Submit,
    /// Ignore it, and let Ctrl-G be the deliberate "I don't know". Sessions that
    /// flow on by themselves need this, or a late Enter would answer the next question.
    Ignore,
}

pub struct AnswerState {
    pub input: TextInput,
    pub blanks: Vec<TextInput>,
    pub cur: usize,
    pub choice: usize,
}

impl AnswerState {
    pub fn new(item: &ItemDraft) -> Self {
        let blanks = if matches!(item.kind, Kind::Cloze) {
            vec![TextInput::default(); item.cloze_blanks().len()]
        } else {
            vec![]
        };
        Self {
            input: TextInput::default(),
            blanks,
            cur: 0,
            choice: 0,
        }
    }

    /// The answer as it stands.
    pub fn given(&self, kind: &Kind) -> Given {
        match kind {
            Kind::Short { .. } => Given::Text(self.input.value().to_string()),
            Kind::Cloze => {
                Given::Blanks(self.blanks.iter().map(|b| b.value().to_string()).collect())
            }
            Kind::Choice { .. } => Given::Choice(self.choice),
        }
    }

    fn is_blank(&self, kind: &Kind) -> bool {
        match kind {
            Kind::Short { .. } => self.input.value().trim().is_empty(),
            Kind::Cloze => self.blanks.iter().all(|b| b.value().trim().is_empty()),
            Kind::Choice { .. } => false,
        }
    }

    /// Apply a key. Returns the answer if the key submits it.
    pub fn on_key(&mut self, kind: &Kind, key: KeyEvent, blank: Blank) -> Option<Given> {
        let give_up =
            key.code == KeyCode::Char('g') && key.modifiers.contains(KeyModifiers::CONTROL);
        if blank == Blank::Ignore {
            if give_up && !matches!(kind, Kind::Choice { .. }) {
                return Some(self.given(kind));
            }
            if key.code == KeyCode::Enter && self.is_blank(kind) {
                return None;
            }
        }
        match kind {
            Kind::Short { .. } => {
                if key.code == KeyCode::Enter {
                    return Some(self.given(kind));
                }
                self.input.handle(key);
            }
            Kind::Cloze => match key.code {
                KeyCode::Enter if self.cur + 1 < self.blanks.len() => self.cur += 1,
                KeyCode::Enter => return Some(self.given(kind)),
                KeyCode::Tab | KeyCode::Down if self.cur + 1 < self.blanks.len() => self.cur += 1,
                KeyCode::BackTab | KeyCode::Up => self.cur = self.cur.saturating_sub(1),
                _ => {
                    self.blanks[self.cur].handle(key);
                }
            },
            Kind::Choice { options } => match key.code {
                KeyCode::Down | KeyCode::Char('j') => {
                    self.choice = (self.choice + 1) % options.len()
                }
                KeyCode::Up | KeyCode::Char('k') => {
                    self.choice = (self.choice + options.len() - 1) % options.len()
                }
                KeyCode::Char(c @ '1'..='9') if (c as usize - '1' as usize) < options.len() => {
                    self.choice = c as usize - '1' as usize;
                    return Some(self.given(kind));
                }
                KeyCode::Enter => return Some(self.given(kind)),
                _ => {}
            },
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use meno_core::format::parse_deck;

    fn item(src: &str) -> ItemDraft {
        parse_deck(src).unwrap().items.remove(0)
    }
    fn k(c: KeyCode) -> KeyEvent {
        KeyEvent::new(c, KeyModifiers::NONE)
    }
    fn ctrl_g() -> KeyEvent {
        KeyEvent::new(KeyCode::Char('g'), KeyModifiers::CONTROL)
    }
    fn typed(a: &mut AnswerState, kind: &Kind, s: &str) {
        for c in s.chars() {
            assert_eq!(a.on_key(kind, k(KeyCode::Char(c)), Blank::Submit), None);
        }
    }

    #[test]
    fn short_answers_submit_on_enter() {
        let d = item("Q: q?\nA: a\n");
        let mut a = AnswerState::new(&d);
        typed(&mut a, &d.kind, "hi");
        assert_eq!(
            a.on_key(&d.kind, k(KeyCode::Enter), Blank::Submit),
            Some(Given::Text("hi".into()))
        );
    }

    #[test]
    fn blank_policy_decides_whether_an_empty_enter_submits() {
        let d = item("Q: q?\nA: a\n");
        let mut a = AnswerState::new(&d);
        assert_eq!(
            a.on_key(&d.kind, k(KeyCode::Enter), Blank::Submit),
            Some(Given::Text(String::new()))
        );
        assert_eq!(a.on_key(&d.kind, k(KeyCode::Enter), Blank::Ignore), None);
        typed(&mut a, &d.kind, "  ");
        assert_eq!(
            a.on_key(&d.kind, k(KeyCode::Enter), Blank::Ignore),
            None,
            "whitespace is still blank"
        );
        typed(&mut a, &d.kind, "x");
        assert!(a
            .on_key(&d.kind, k(KeyCode::Enter), Blank::Ignore)
            .is_some());
    }

    #[test]
    fn ctrl_g_gives_up_only_where_blanks_are_ignored() {
        let d = item("Q: q?\nA: a\n");
        let mut a = AnswerState::new(&d);
        assert_eq!(
            a.on_key(&d.kind, ctrl_g(), Blank::Ignore),
            Some(Given::Text(String::new()))
        );
        assert_eq!(
            a.on_key(&d.kind, ctrl_g(), Blank::Submit),
            None,
            "elsewhere Ctrl-G is not a command"
        );
        let c = item("Q: pick\n- [ ] a\n- [x] b\n");
        let mut a = AnswerState::new(&c);
        assert_eq!(
            a.on_key(&c.kind, ctrl_g(), Blank::Ignore),
            None,
            "never submits a highlighted option by accident"
        );
    }

    #[test]
    fn cloze_moves_between_blanks_then_submits() {
        let d = item("C: {{one}} and {{two}}.\n");
        let mut a = AnswerState::new(&d);
        typed(&mut a, &d.kind, "1");
        assert_eq!(a.on_key(&d.kind, k(KeyCode::Enter), Blank::Submit), None);
        assert_eq!(a.cur, 1);
        typed(&mut a, &d.kind, "2");
        assert_eq!(
            a.on_key(&d.kind, k(KeyCode::Enter), Blank::Submit),
            Some(Given::Blanks(vec!["1".into(), "2".into()]))
        );
    }

    #[test]
    fn an_empty_cloze_ignores_enter_without_moving_the_cursor() {
        let d = item("C: {{one}} and {{two}}.\n");
        let mut a = AnswerState::new(&d);
        for _ in 0..3 {
            assert_eq!(a.on_key(&d.kind, k(KeyCode::Enter), Blank::Ignore), None);
        }
        assert_eq!(
            a.cur, 0,
            "a stray Enter must not send the first answer into the second blank"
        );
        assert_eq!(
            a.on_key(&d.kind, ctrl_g(), Blank::Ignore),
            Some(Given::Blanks(vec![String::new(), String::new()]))
        );
    }

    #[test]
    fn choices_move_wrap_and_submit_by_number_or_enter() {
        let d = item("Q: pick\n- [ ] a\n- [x] b\n- [ ] c\n");
        let mut a = AnswerState::new(&d);
        assert_eq!(a.on_key(&d.kind, k(KeyCode::Up), Blank::Ignore), None);
        assert_eq!(a.choice, 2, "wraps upward");
        assert_eq!(
            a.on_key(&d.kind, k(KeyCode::Char('j')), Blank::Ignore),
            None
        );
        assert_eq!(a.choice, 0);
        assert_eq!(
            a.on_key(&d.kind, k(KeyCode::Enter), Blank::Ignore),
            Some(Given::Choice(0)),
            "a choice is never blank"
        );
        assert_eq!(
            a.on_key(&d.kind, k(KeyCode::Char('2')), Blank::Ignore),
            Some(Given::Choice(1))
        );
        assert_eq!(
            a.on_key(&d.kind, k(KeyCode::Char('9')), Blank::Ignore),
            None,
            "no such option"
        );
    }
}
