//! Front-end-neutral key input, and a single-line text input built on it.
//!
//! The key types mirror the small part of crossterm's that Meno uses, so a
//! terminal front-end converts once at the edge and a web front-end can build
//! the same events from form posts.

use std::ops::BitOr;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyCode {
    Char(char),
    Enter,
    Esc,
    Tab,
    BackTab,
    Backspace,
    Delete,
    Left,
    Right,
    Up,
    Down,
    Home,
    End,
    PageUp,
    PageDown,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct KeyModifiers(u8);

impl KeyModifiers {
    pub const NONE: Self = Self(0);
    pub const SHIFT: Self = Self(1);
    pub const CONTROL: Self = Self(2);
    pub const ALT: Self = Self(4);

    pub fn contains(self, other: Self) -> bool {
        self.0 & other.0 == other.0
    }
}

impl BitOr for KeyModifiers {
    type Output = Self;
    fn bitor(self, rhs: Self) -> Self {
        Self(self.0 | rhs.0)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KeyEvent {
    pub code: KeyCode,
    pub modifiers: KeyModifiers,
}

impl KeyEvent {
    pub fn new(code: KeyCode, modifiers: KeyModifiers) -> Self {
        Self { code, modifiers }
    }
}

impl From<KeyCode> for KeyEvent {
    fn from(code: KeyCode) -> Self {
        Self::new(code, KeyModifiers::NONE)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TextInput {
    text: String,
    /// Cursor position in chars.
    cursor: usize,
}

impl TextInput {
    pub fn new(s: &str) -> Self {
        Self {
            text: s.to_string(),
            cursor: s.chars().count(),
        }
    }

    pub fn value(&self) -> &str {
        &self.text
    }

    pub fn cursor(&self) -> usize {
        self.cursor
    }

    fn byte_at(&self, chars: usize) -> usize {
        self.text
            .char_indices()
            .nth(chars)
            .map_or(self.text.len(), |(i, _)| i)
    }

    /// Apply an editing key. Returns true if the key was an editing key.
    pub fn handle(&mut self, key: KeyEvent) -> bool {
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        let len = self.text.chars().count();
        match key.code {
            KeyCode::Char('u') if ctrl => {
                self.text.drain(..self.byte_at(self.cursor));
                self.cursor = 0;
            }
            KeyCode::Char('w') if ctrl => {
                let before: Vec<char> = self.text.chars().take(self.cursor).collect();
                let mut i = before.len();
                while i > 0 && before[i - 1].is_whitespace() {
                    i -= 1;
                }
                while i > 0 && !before[i - 1].is_whitespace() {
                    i -= 1;
                }
                let (a, b) = (self.byte_at(i), self.byte_at(self.cursor));
                self.text.drain(a..b);
                self.cursor = i;
            }
            KeyCode::Char('a') if ctrl => self.cursor = 0,
            KeyCode::Char('e') if ctrl => self.cursor = len,
            KeyCode::Char(c) if !ctrl && !key.modifiers.contains(KeyModifiers::ALT) => {
                let at = self.byte_at(self.cursor);
                self.text.insert(at, c);
                self.cursor += 1;
            }
            KeyCode::Backspace if self.cursor > 0 => {
                let (a, b) = (self.byte_at(self.cursor - 1), self.byte_at(self.cursor));
                self.text.drain(a..b);
                self.cursor -= 1;
            }
            KeyCode::Delete if self.cursor < len => {
                let (a, b) = (self.byte_at(self.cursor), self.byte_at(self.cursor + 1));
                self.text.drain(a..b);
            }
            KeyCode::Left => self.cursor = self.cursor.saturating_sub(1),
            KeyCode::Right => self.cursor = (self.cursor + 1).min(len),
            KeyCode::Home => self.cursor = 0,
            KeyCode::End => self.cursor = len,
            KeyCode::Backspace | KeyCode::Delete => {}
            _ => return false,
        }
        true
    }
}

/// A small multi-line text editor: typing, Enter for a new line, arrows,
/// Backspace/Delete. Positions are in chars.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TextArea {
    text: String,
    cursor: usize,
}

impl TextArea {
    pub fn new(s: &str) -> Self {
        Self {
            text: s.to_string(),
            cursor: s.chars().count(),
        }
    }

    pub fn value(&self) -> &str {
        &self.text
    }

    /// The cursor as (line, column), both from zero.
    pub fn position(&self) -> (usize, usize) {
        let before: String = self.text.chars().take(self.cursor).collect();
        let line = before.matches('\n').count();
        let col = before.rsplit('\n').next().map_or(0, |l| l.chars().count());
        (line, col)
    }

    fn byte_at(&self, chars: usize) -> usize {
        self.text
            .char_indices()
            .nth(chars)
            .map_or(self.text.len(), |(i, _)| i)
    }

    /// Move to `col` on `line`, clamped to the line's length.
    fn move_to(&mut self, line: usize, col: usize) {
        let mut at = 0;
        for (i, l) in self.text.split('\n').enumerate() {
            let len = l.chars().count();
            if i == line {
                self.cursor = at + col.min(len);
                return;
            }
            at += len + 1;
        }
    }

    /// Apply an editing key. Returns true if the key was an editing key.
    pub fn handle(&mut self, key: KeyEvent) -> bool {
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        let len = self.text.chars().count();
        let (line, col) = self.position();
        match key.code {
            KeyCode::Enter => {
                let at = self.byte_at(self.cursor);
                self.text.insert(at, '\n');
                self.cursor += 1;
            }
            KeyCode::Char(c) if !ctrl && !key.modifiers.contains(KeyModifiers::ALT) => {
                let at = self.byte_at(self.cursor);
                self.text.insert(at, c);
                self.cursor += 1;
            }
            KeyCode::Backspace if self.cursor > 0 => {
                let (a, b) = (self.byte_at(self.cursor - 1), self.byte_at(self.cursor));
                self.text.drain(a..b);
                self.cursor -= 1;
            }
            KeyCode::Delete if self.cursor < len => {
                let (a, b) = (self.byte_at(self.cursor), self.byte_at(self.cursor + 1));
                self.text.drain(a..b);
            }
            KeyCode::Left => self.cursor = self.cursor.saturating_sub(1),
            KeyCode::Right => self.cursor = (self.cursor + 1).min(len),
            KeyCode::Up if line > 0 => self.move_to(line - 1, col),
            KeyCode::Down => self.move_to(line + 1, col),
            KeyCode::Home => self.move_to(line, 0),
            KeyCode::End => self.move_to(line, usize::MAX),
            KeyCode::Backspace | KeyCode::Delete | KeyCode::Up => {}
            _ => return false,
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn k(c: KeyCode) -> KeyEvent {
        KeyEvent::new(c, KeyModifiers::NONE)
    }
    fn ctrl(c: char) -> KeyEvent {
        KeyEvent::new(KeyCode::Char(c), KeyModifiers::CONTROL)
    }

    #[test]
    fn types_moves_and_deletes_with_multibyte_chars() {
        let mut t = TextInput::default();
        for c in "héllo".chars() {
            t.handle(k(KeyCode::Char(c)));
        }
        assert_eq!(t.value(), "héllo");
        t.handle(k(KeyCode::Left));
        t.handle(k(KeyCode::Left));
        t.handle(k(KeyCode::Backspace));
        assert_eq!(t.value(), "hélo");
        t.handle(k(KeyCode::Delete));
        assert_eq!(t.value(), "héo");
        t.handle(k(KeyCode::Home));
        t.handle(k(KeyCode::Char('X')));
        assert_eq!(t.value(), "Xhéo");
        assert_eq!(t.cursor(), 1);
    }

    #[test]
    fn ctrl_u_and_ctrl_w() {
        let mut t = TextInput::new("one two three");
        t.handle(ctrl('w'));
        assert_eq!(t.value(), "one two ");
        t.handle(ctrl('u'));
        assert_eq!(t.value(), "");
    }

    #[test]
    fn unhandled_keys_are_reported() {
        let mut t = TextInput::default();
        assert!(!t.handle(k(KeyCode::Enter)));
        assert!(!t.handle(k(KeyCode::Esc)));
        assert!(t.handle(k(KeyCode::Char('a'))));
    }
}

#[cfg(test)]
mod area_tests {
    use super::*;

    fn k(c: KeyCode) -> KeyEvent {
        KeyEvent::new(c, KeyModifiers::NONE)
    }

    #[test]
    fn lines_are_typed_and_the_cursor_moves_between_them() {
        let mut t = TextArea::default();
        for c in "ab".chars() {
            t.handle(k(KeyCode::Char(c)));
        }
        t.handle(k(KeyCode::Enter));
        for c in "cde".chars() {
            t.handle(k(KeyCode::Char(c)));
        }
        assert_eq!(t.value(), "ab\ncde");
        assert_eq!(t.position(), (1, 3));
        t.handle(k(KeyCode::Up));
        assert_eq!(t.position(), (0, 2), "clamped to the shorter line");
        t.handle(k(KeyCode::Down));
        t.handle(k(KeyCode::Home));
        t.handle(k(KeyCode::Backspace));
        assert_eq!(t.value(), "abcde", "backspace at a line start joins lines");
    }
}
