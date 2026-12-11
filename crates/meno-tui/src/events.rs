//! What the terminal front-end's main loop receives, and the one place
//! crossterm's key types are turned into the core's.

use meno_core::input::{KeyCode, KeyEvent, KeyModifiers};
use meno_core::session::jobs::JobResult;
use ratatui::crossterm::event as ct;

#[derive(Debug)]
pub enum Event {
    Key(KeyEvent),
    Resize,
    /// A steady heartbeat; carries the time so timing logic is testable.
    Tick(std::time::Instant),
    Job(JobResult),
}

/// Translate a terminal key press; `None` for keys Meno has no use for.
pub fn key_from_terminal(k: ct::KeyEvent) -> Option<KeyEvent> {
    let code = match k.code {
        ct::KeyCode::Char(c) => KeyCode::Char(c),
        ct::KeyCode::Enter => KeyCode::Enter,
        ct::KeyCode::Esc => KeyCode::Esc,
        ct::KeyCode::Tab => KeyCode::Tab,
        ct::KeyCode::BackTab => KeyCode::BackTab,
        ct::KeyCode::Backspace => KeyCode::Backspace,
        ct::KeyCode::Delete => KeyCode::Delete,
        ct::KeyCode::Left => KeyCode::Left,
        ct::KeyCode::Right => KeyCode::Right,
        ct::KeyCode::Up => KeyCode::Up,
        ct::KeyCode::Down => KeyCode::Down,
        ct::KeyCode::Home => KeyCode::Home,
        ct::KeyCode::End => KeyCode::End,
        ct::KeyCode::PageUp => KeyCode::PageUp,
        ct::KeyCode::PageDown => KeyCode::PageDown,
        _ => return None,
    };
    let mut modifiers = KeyModifiers::NONE;
    for (from, to) in [
        (ct::KeyModifiers::SHIFT, KeyModifiers::SHIFT),
        (ct::KeyModifiers::CONTROL, KeyModifiers::CONTROL),
        (ct::KeyModifiers::ALT, KeyModifiers::ALT),
    ] {
        if k.modifiers.contains(from) {
            modifiers = modifiers | to;
        }
    }
    Some(KeyEvent::new(code, modifiers))
}
