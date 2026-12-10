//! The settings screen: a form over `Config`.
//!
//! Each setting is one entry in [`all`]: its label, help text, and how to read
//! and write it. Adding a setting means adding one entry there.

use std::fmt::Display;
use std::str::FromStr;
use std::sync::LazyLock;

use meno_core::config::Config;
use ratatui::crossterm::event::{KeyCode, KeyEvent};

use crate::input::TextInput;

type Getter = Box<dyn Fn(&Config) -> String + Send + Sync>;
type Setter = Box<dyn Fn(&mut Config, &str) -> Result<(), String> + Send + Sync>;

pub struct Setting {
    pub label: &'static str,
    pub help: &'static str,
    /// On/off: Enter flips it instead of opening an editor.
    pub toggle: bool,
    /// Shown masked.
    pub secret: bool,
    get: Getter,
    set: Setter,
}

impl Setting {
    pub fn get(&self, c: &Config) -> String {
        (self.get)(c)
    }

    /// Set from typed text. For a toggle the text is ignored and the value flips.
    pub fn set(&self, c: &mut Config, text: &str) -> Result<(), String> {
        (self.set)(c, text.trim())
    }

    fn secret(mut self) -> Self {
        self.secret = true;
        self
    }
}

fn text(
    label: &'static str,
    help: &'static str,
    get: fn(&Config) -> &str,
    set: fn(&mut Config, String),
) -> Setting {
    Setting {
        label,
        help,
        toggle: false,
        secret: false,
        get: Box::new(move |c| get(c).to_string()),
        set: Box::new(move |c, s| {
            set(c, s.to_string());
            Ok(())
        }),
    }
}

fn number<T>(
    label: &'static str,
    help: &'static str,
    (lo, hi): (T, T),
    get: fn(&Config) -> T,
    set: fn(&mut Config, T),
) -> Setting
where
    T: FromStr + Display + PartialOrd + Copy + Send + Sync + 'static,
{
    Setting {
        label,
        help,
        toggle: false,
        secret: false,
        get: Box::new(move |c| get(c).to_string()),
        set: Box::new(move |c, s| {
            let v: T = s
                .parse()
                .map_err(|_| format!("{label}: \"{s}\" is not a valid number"))?;
            if v < lo || v > hi {
                return Err(format!("{label} must be between {lo} and {hi}"));
            }
            set(c, v);
            Ok(())
        }),
    }
}

fn toggle(
    label: &'static str,
    help: &'static str,
    get: fn(&Config) -> bool,
    set: fn(&mut Config, bool),
) -> Setting {
    Setting {
        label,
        help,
        toggle: true,
        secret: false,
        get: Box::new(move |c| if get(c) { "yes" } else { "no" }.into()),
        set: Box::new(move |c, _| {
            let flipped = !get(c);
            set(c, flipped);
            Ok(())
        }),
    }
}

fn url(
    label: &'static str,
    help: &'static str,
    get: fn(&Config) -> &str,
    set: fn(&mut Config, String),
) -> Setting {
    let plain = text(label, help, get, set);
    let inner = plain.set;
    Setting {
        set: Box::new(move |c, s| {
            if !(s.starts_with("http://") || s.starts_with("https://")) {
                return Err(format!("{label} must start with http:// or https://"));
            }
            inner(c, s)
        }),
        ..plain
    }
}

static ALL: LazyLock<Vec<Setting>> = LazyLock::new(|| {
    vec![
        url(
            "Server URL",
            "OpenAI-compatible base URL",
            |c| &c.llm.base_url,
            |c, v| c.llm.base_url = v,
        ),
        text(
            "Model",
            "model id as the server lists it",
            |c| &c.llm.model,
            |c, v| c.llm.model = v,
        ),
        text(
            "API key variable",
            "name of an environment variable holding the key",
            |c| &c.llm.api_key_env,
            |c, v| c.llm.api_key_env = v,
        ),
        text(
            "API key",
            "literal key (prefer the variable); blank for local servers",
            |c| &c.llm.api_key,
            |c, v| c.llm.api_key = v,
        )
        .secret(),
        number(
            "Temperature",
            "0.0 to 2.0",
            (0.0, 2.0),
            |c| c.llm.temperature,
            |c, v| c.llm.temperature = v,
        ),
        number(
            "Max tokens",
            "reply budget; raise for reasoning models",
            (16, 200_000),
            |c| c.llm.max_tokens,
            |c, v| c.llm.max_tokens = v,
        ),
        text(
            "Reasoning effort",
            "none / low / medium / high; blank to omit",
            |c| &c.llm.reasoning_effort,
            |c, v| c.llm.reasoning_effort = v,
        ),
        number(
            "Timeout (s)",
            "per request",
            (1, 3600),
            |c| c.llm.timeout_secs,
            |c, v| c.llm.timeout_secs = v,
        ),
        number(
            "Questions per test",
            "auto-generated after each test; 0 turns it off",
            (0, 50),
            |c| c.generation.count,
            |c, v| c.generation.count = v,
        ),
        number(
            "Quality threshold",
            "verifier score 1-5 required on every criterion",
            (1, 5),
            |c| c.generation.min_score,
            |c, v| c.generation.min_score = v,
        ),
        number(
            "Duplicate threshold",
            "text similarity 0-1 at which a question is a duplicate",
            (0.1, 1.0),
            |c| c.generation.duplicate_threshold,
            |c, v| c.generation.duplicate_threshold = v,
        ),
        number(
            "Target retention",
            "0.70-0.99; higher means more frequent reviews",
            (0.7, 0.99),
            |c| c.study.retention,
            |c, v| c.study.retention = v,
        ),
        number(
            "New cards per deck",
            "introduced per flashcard session",
            (0, 500),
            |c| c.study.new_per_deck,
            |c, v| c.study.new_per_deck = v,
        ),
        toggle(
            "Interleave decks",
            "mix decks in flashcard sessions",
            |c| c.study.interleave,
            |c, v| c.study.interleave = v,
        ),
        number(
            "Test length",
            "questions per test",
            (1, 500),
            |c| c.study.test_length,
            |c, v| c.study.test_length = v,
        ),
        toggle(
            "Ask confidence",
            "rate how sure you are before seeing the result",
            |c| c.study.ask_confidence,
            |c, v| c.study.ask_confidence = v,
        ),
        number(
            "Endless auto-advance (ms)",
            "pause before a correct answer moves on in endless mode; 0 waits for Enter",
            (0, 10_000),
            |c| c.study.endless_auto_advance_ms,
            |c, v| c.study.endless_auto_advance_ms = v,
        ),
    ]
});

/// Every setting, in display order.
pub fn all() -> &'static [Setting] {
    &ALL
}

pub struct SettingsView {
    pub draft: Config,
    pub sel: usize,
    pub editing: Option<TextInput>,
    pub dirty: bool,
    pub conn_status: Option<String>,
}

impl SettingsView {
    pub fn new(draft: Config) -> Self {
        Self {
            draft,
            sel: 0,
            editing: None,
            dirty: false,
            conn_status: None,
        }
    }

    pub fn selected(&self) -> &'static Setting {
        &all()[self.sel]
    }

    /// Apply `text` to the selected setting, tracking whether anything changed.
    fn apply(&mut self, text: &str) -> Result<(), String> {
        let before = self.draft.clone();
        self.selected().set(&mut self.draft, text)?;
        self.dirty |= self.draft != before;
        Ok(())
    }
}

pub enum Action {
    None,
    Back,
    Save,
    TestConnection,
    Error(String),
}

pub fn handle_key(sv: &mut SettingsView, key: KeyEvent) -> Action {
    if let Some(input) = &mut sv.editing {
        match key.code {
            KeyCode::Esc => sv.editing = None,
            KeyCode::Enter => {
                let value = input.value().to_string();
                sv.editing = None;
                return match sv.apply(&value) {
                    Ok(()) => Action::None,
                    Err(e) => Action::Error(e),
                };
            }
            _ => {
                input.handle(key);
            }
        }
        return Action::None;
    }
    let n = all().len();
    match key.code {
        KeyCode::Down | KeyCode::Char('j') => sv.sel = (sv.sel + 1) % n,
        KeyCode::Up | KeyCode::Char('k') => sv.sel = (sv.sel + n - 1) % n,
        KeyCode::Enter | KeyCode::Char(' ') | KeyCode::Char('e') => {
            if sv.selected().toggle {
                let _ = sv.apply("");
            } else {
                sv.editing = Some(TextInput::new(&sv.selected().get(&sv.draft)));
            }
        }
        KeyCode::Char('s') => return Action::Save,
        KeyCode::Char('t') => return Action::TestConnection,
        KeyCode::Esc | KeyCode::Char('q') => return Action::Back,
        _ => {}
    }
    Action::None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn by_label(l: &str) -> &'static Setting {
        all()
            .iter()
            .find(|s| s.label == l)
            .unwrap_or_else(|| panic!("no setting {l}"))
    }

    #[test]
    fn every_setting_round_trips_its_own_value() {
        let original = Config::default();
        for s in all() {
            let mut c = original.clone();
            if s.toggle {
                s.set(&mut c, "").unwrap();
                assert_ne!(s.get(&c), s.get(&original), "{} should flip", s.label);
                s.set(&mut c, "").unwrap();
                assert_eq!(c, original, "{} should flip back", s.label);
            } else {
                s.set(&mut c, &s.get(&original))
                    .unwrap_or_else(|e| panic!("{}: {e}", s.label));
                assert_eq!(c, original, "{}", s.label);
            }
        }
    }

    #[test]
    fn labels_are_unique_and_documented() {
        let mut seen = std::collections::HashSet::new();
        for s in all() {
            assert!(seen.insert(s.label), "duplicate label {}", s.label);
            assert!(!s.help.is_empty(), "{} has no help", s.label);
        }
        assert_eq!(
            all().iter().filter(|s| s.secret).count(),
            1,
            "only the API key is masked"
        );
    }

    #[test]
    fn rejects_bad_values_without_changing_config() {
        let mut c = Config::default();
        assert!(by_label("Server URL")
            .set(&mut c, "localhost:11434")
            .is_err());
        assert!(by_label("Temperature").set(&mut c, "hot").is_err());
        assert!(by_label("Temperature").set(&mut c, "9").is_err());
        assert!(by_label("Target retention").set(&mut c, "1.5").is_err());
        assert!(by_label("Quality threshold").set(&mut c, "0").is_err());
        assert!(by_label("Endless auto-advance (ms)")
            .set(&mut c, "-1")
            .is_err());
        assert_eq!(c, Config::default());
        // And good ones land where they should.
        by_label("Endless auto-advance (ms)")
            .set(&mut c, "1500")
            .unwrap();
        assert_eq!(c.study.endless_auto_advance_ms, 1500);
        by_label("Server URL")
            .set(&mut c, " https://api.example.com/v1 ")
            .unwrap();
        assert_eq!(c.llm.base_url, "https://api.example.com/v1");
    }

    #[test]
    fn error_messages_name_the_setting() {
        let mut c = Config::default();
        let t = by_label("Temperature");
        assert_eq!(
            t.set(&mut c, "hot").unwrap_err(),
            "Temperature: \"hot\" is not a valid number"
        );
        assert_eq!(
            t.set(&mut c, "9").unwrap_err(),
            "Temperature must be between 0 and 2"
        );
    }
}
