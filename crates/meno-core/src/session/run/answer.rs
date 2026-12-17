//! The answer field for one question, independent of what happens to the answer.

use crate::grade::Given;
use crate::input::{KeyCode, KeyEvent, KeyModifiers};
use crate::model::{ItemDraft, Kind};

use crate::input::TextInput;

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
    ///
    /// Enter on an empty answer does nothing, and Ctrl-G is the deliberate "I
    /// don't know": a session flows on by itself, and a late Enter must never
    /// answer the next question with nothing.
    pub fn on_key(&mut self, kind: &Kind, key: KeyEvent) -> Option<Given> {
        let give_up =
            key.code == KeyCode::Char('g') && key.modifiers.contains(KeyModifiers::CONTROL);
        if give_up {
            // A multiple-choice question has no text to leave blank, so giving up
            // is an empty text answer, which grades as a miss.
            return Some(match kind {
                Kind::Choice { .. } => Given::Text(String::new()),
                _ => self.given(kind),
            });
        }
        if key.code == KeyCode::Enter && self.is_blank(kind) {
            return None;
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
    use crate::format::parse_deck;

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
            assert_eq!(a.on_key(kind, k(KeyCode::Char(c))), None);
        }
    }

    #[test]
    fn short_answers_submit_on_enter() {
        let d = item("Q: q?\nA: a\n");
        let mut a = AnswerState::new(&d);
        typed(&mut a, &d.kind, "hi");
        assert_eq!(
            a.on_key(&d.kind, k(KeyCode::Enter)),
            Some(Given::Text("hi".into()))
        );
    }

    #[test]
    fn an_empty_enter_is_ignored_and_whitespace_counts_as_empty() {
        let d = item("Q: q?\nA: a\n");
        let mut a = AnswerState::new(&d);
        assert_eq!(a.on_key(&d.kind, k(KeyCode::Enter)), None);
        typed(&mut a, &d.kind, "  ");
        assert_eq!(
            a.on_key(&d.kind, k(KeyCode::Enter)),
            None,
            "whitespace is still blank"
        );
        typed(&mut a, &d.kind, "x");
        assert!(a.on_key(&d.kind, k(KeyCode::Enter)).is_some());
    }

    #[test]
    fn ctrl_g_gives_up_on_every_kind_and_never_picks_an_option() {
        let d = item("Q: q?\nA: a\n");
        let mut a = AnswerState::new(&d);
        assert_eq!(
            a.on_key(&d.kind, ctrl_g()),
            Some(Given::Text(String::new()))
        );
        let c = item("Q: pick\n- [ ] a\n- [x] b\n");
        let mut a = AnswerState::new(&c);
        assert_eq!(
            a.on_key(&c.kind, ctrl_g()),
            Some(Given::Text(String::new())),
            "a give-up, not the highlighted option"
        );
    }

    #[test]
    fn cloze_moves_between_blanks_then_submits() {
        let d = item("C: {{one}} and {{two}}.\n");
        let mut a = AnswerState::new(&d);
        typed(&mut a, &d.kind, "1");
        assert_eq!(a.on_key(&d.kind, k(KeyCode::Enter)), None);
        assert_eq!(a.cur, 1);
        typed(&mut a, &d.kind, "2");
        assert_eq!(
            a.on_key(&d.kind, k(KeyCode::Enter)),
            Some(Given::Blanks(vec!["1".into(), "2".into()]))
        );
    }

    #[test]
    fn an_empty_cloze_ignores_enter_without_moving_the_cursor() {
        let d = item("C: {{one}} and {{two}}.\n");
        let mut a = AnswerState::new(&d);
        for _ in 0..3 {
            assert_eq!(a.on_key(&d.kind, k(KeyCode::Enter)), None);
        }
        assert_eq!(
            a.cur, 0,
            "a stray Enter must not send the first answer into the second blank"
        );
        assert_eq!(
            a.on_key(&d.kind, ctrl_g()),
            Some(Given::Blanks(vec![String::new(), String::new()]))
        );
    }

    #[test]
    fn choices_move_wrap_and_submit_by_number_or_enter() {
        let d = item("Q: pick\n- [ ] a\n- [x] b\n- [ ] c\n");
        let mut a = AnswerState::new(&d);
        assert_eq!(a.on_key(&d.kind, k(KeyCode::Up)), None);
        assert_eq!(a.choice, 2, "wraps upward");
        assert_eq!(a.on_key(&d.kind, k(KeyCode::Char('j'))), None);
        assert_eq!(a.choice, 0);
        assert_eq!(
            a.on_key(&d.kind, k(KeyCode::Enter)),
            Some(Given::Choice(0)),
            "a choice is never blank"
        );
        assert_eq!(
            a.on_key(&d.kind, k(KeyCode::Char('2'))),
            Some(Given::Choice(1))
        );
        assert_eq!(
            a.on_key(&d.kind, k(KeyCode::Char('9'))),
            None,
            "no such option"
        );
    }
}
