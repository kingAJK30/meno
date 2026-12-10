//! The settings screen: a form over `Config`.

use meno_core::config::Config;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use crate::input::TextInput;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Field {
    BaseUrl,
    Model,
    ApiKeyEnv,
    ApiKey,
    Temperature,
    MaxTokens,
    Reasoning,
    Timeout,
    GenCount,
    GenMinScore,
    GenDup,
    Retention,
    NewPerDeck,
    Interleave,
    TestLength,
    AskConfidence,
    AutoAdvance,
}

pub const FIELDS: &[(Field, &str, &str)] = &[
    (Field::BaseUrl, "Server URL", "OpenAI-compatible base URL"),
    (Field::Model, "Model", "model id as the server lists it"),
    (
        Field::ApiKeyEnv,
        "API key variable",
        "name of an environment variable holding the key",
    ),
    (
        Field::ApiKey,
        "API key",
        "literal key (prefer the variable); blank for local servers",
    ),
    (Field::Temperature, "Temperature", "0.0 to 2.0"),
    (
        Field::MaxTokens,
        "Max tokens",
        "reply budget; raise for reasoning models",
    ),
    (
        Field::Reasoning,
        "Reasoning effort",
        "none / low / medium / high; blank to omit",
    ),
    (Field::Timeout, "Timeout (s)", "per request"),
    (
        Field::GenCount,
        "Questions per test",
        "auto-generated after each test; 0 turns it off",
    ),
    (
        Field::GenMinScore,
        "Quality threshold",
        "verifier score 1-5 required on every criterion",
    ),
    (
        Field::GenDup,
        "Duplicate threshold",
        "text similarity 0-1 at which a question is a duplicate",
    ),
    (
        Field::Retention,
        "Target retention",
        "0.70-0.99; higher means more frequent reviews",
    ),
    (
        Field::NewPerDeck,
        "New cards per deck",
        "introduced per flashcard session",
    ),
    (
        Field::Interleave,
        "Interleave decks",
        "mix decks in flashcard sessions",
    ),
    (Field::TestLength, "Test length", "questions per test"),
    (
        Field::AskConfidence,
        "Ask confidence",
        "rate how sure you are before seeing the result",
    ),
    (
        Field::AutoAdvance,
        "Endless auto-advance (ms)",
        "pause before a correct answer moves on in endless mode; 0 waits for Enter",
    ),
];

pub fn is_bool(f: Field) -> bool {
    matches!(f, Field::Interleave | Field::AskConfidence)
}

pub fn get(c: &Config, f: Field) -> String {
    match f {
        Field::BaseUrl => c.llm.base_url.clone(),
        Field::Model => c.llm.model.clone(),
        Field::ApiKeyEnv => c.llm.api_key_env.clone(),
        Field::ApiKey => c.llm.api_key.clone(),
        Field::Temperature => c.llm.temperature.to_string(),
        Field::MaxTokens => c.llm.max_tokens.to_string(),
        Field::Reasoning => c.llm.reasoning_effort.clone(),
        Field::Timeout => c.llm.timeout_secs.to_string(),
        Field::GenCount => c.generation.count.to_string(),
        Field::GenMinScore => c.generation.min_score.to_string(),
        Field::GenDup => c.generation.duplicate_threshold.to_string(),
        Field::Retention => c.study.retention.to_string(),
        Field::NewPerDeck => c.study.new_per_deck.to_string(),
        Field::Interleave => if c.study.interleave { "yes" } else { "no" }.into(),
        Field::TestLength => c.study.test_length.to_string(),
        Field::AskConfidence => if c.study.ask_confidence { "yes" } else { "no" }.into(),
        Field::AutoAdvance => c.study.endless_auto_advance_ms.to_string(),
    }
}

fn num<T: std::str::FromStr>(s: &str, what: &str) -> Result<T, String> {
    s.trim()
        .parse()
        .map_err(|_| format!("{what}: \"{s}\" is not a valid number"))
}

fn range<T: PartialOrd + std::fmt::Display>(v: T, lo: T, hi: T, what: &str) -> Result<T, String> {
    if v < lo || v > hi {
        Err(format!("{what} must be between {lo} and {hi}"))
    } else {
        Ok(v)
    }
}

pub fn set(c: &mut Config, f: Field, s: &str) -> Result<(), String> {
    let s = s.trim();
    match f {
        Field::BaseUrl => {
            if !(s.starts_with("http://") || s.starts_with("https://")) {
                return Err("Server URL must start with http:// or https://".into());
            }
            c.llm.base_url = s.to_string();
        }
        Field::Model => c.llm.model = s.to_string(),
        Field::ApiKeyEnv => c.llm.api_key_env = s.to_string(),
        Field::ApiKey => c.llm.api_key = s.to_string(),
        Field::Temperature => {
            c.llm.temperature = range(num(s, "Temperature")?, 0.0, 2.0, "Temperature")?
        }
        Field::MaxTokens => {
            c.llm.max_tokens = range(num(s, "Max tokens")?, 16, 200_000, "Max tokens")?
        }
        Field::Reasoning => c.llm.reasoning_effort = s.to_string(),
        Field::Timeout => c.llm.timeout_secs = range(num(s, "Timeout")?, 1, 3600, "Timeout")?,
        Field::GenCount => {
            c.generation.count = range(num(s, "Questions per test")?, 0, 50, "Questions per test")?
        }
        Field::GenMinScore => {
            c.generation.min_score = range(num(s, "Quality threshold")?, 1, 5, "Quality threshold")?
        }
        Field::GenDup => {
            c.generation.duplicate_threshold = range(
                num(s, "Duplicate threshold")?,
                0.1,
                1.0,
                "Duplicate threshold",
            )?
        }
        Field::Retention => {
            c.study.retention = range(num(s, "Target retention")?, 0.7, 0.99, "Target retention")?
        }
        Field::NewPerDeck => {
            c.study.new_per_deck =
                range(num(s, "New cards per deck")?, 0, 500, "New cards per deck")?
        }
        Field::TestLength => {
            c.study.test_length = range(num(s, "Test length")?, 1, 500, "Test length")?
        }
        Field::AutoAdvance => {
            c.study.endless_auto_advance_ms = range(
                num(s, "Endless auto-advance")?,
                0,
                10_000,
                "Endless auto-advance",
            )?
        }
        Field::Interleave => c.study.interleave = !c.study.interleave,
        Field::AskConfidence => c.study.ask_confidence = !c.study.ask_confidence,
    }
    Ok(())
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
}

pub enum Action {
    None,
    Back,
    Save,
    TestConnection,
    Error(String),
}

pub fn handle_key(sv: &mut SettingsView, key: KeyEvent) -> Action {
    let field = FIELDS[sv.sel].0;
    if let Some(input) = &mut sv.editing {
        match key.code {
            KeyCode::Esc => sv.editing = None,
            KeyCode::Enter => {
                let value = input.value().to_string();
                sv.editing = None;
                let before = sv.draft.clone();
                return match set(&mut sv.draft, field, &value) {
                    Ok(()) => {
                        sv.dirty |= sv.draft != before;
                        Action::None
                    }
                    Err(e) => Action::Error(e),
                };
            }
            _ => {
                input.handle(key);
            }
        }
        return Action::None;
    }
    let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
    match key.code {
        KeyCode::Down | KeyCode::Char('j') => sv.sel = (sv.sel + 1) % FIELDS.len(),
        KeyCode::Up | KeyCode::Char('k') => sv.sel = (sv.sel + FIELDS.len() - 1) % FIELDS.len(),
        KeyCode::Enter | KeyCode::Char(' ') | KeyCode::Char('e') => {
            if is_bool(field) {
                let _ = set(&mut sv.draft, field, "");
                sv.dirty = true;
            } else {
                sv.editing = Some(TextInput::new(&get(&sv.draft, field)));
            }
        }
        KeyCode::Char('s') => return Action::Save,
        KeyCode::Char('t') => return Action::TestConnection,
        KeyCode::Char('c') if ctrl => {}
        KeyCode::Esc | KeyCode::Char('q') => return Action::Back,
        _ => {}
    }
    Action::None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_field_round_trips_through_get_and_set() {
        let original = Config::default();
        for (f, label, _) in FIELDS {
            let mut c = original.clone();
            if is_bool(*f) {
                set(&mut c, *f, "").unwrap();
                assert_ne!(get(&c, *f), get(&original, *f), "{label}");
            } else {
                set(&mut c, *f, &get(&original, *f)).unwrap_or_else(|e| panic!("{label}: {e}"));
                assert_eq!(c, original, "{label}");
            }
        }
    }

    #[test]
    fn rejects_bad_values_without_changing_config() {
        let mut c = Config::default();
        assert!(set(&mut c, Field::BaseUrl, "localhost:11434").is_err());
        assert!(set(&mut c, Field::Temperature, "hot").is_err());
        assert!(set(&mut c, Field::Temperature, "9").is_err());
        assert!(set(&mut c, Field::Retention, "1.5").is_err());
        assert!(set(&mut c, Field::GenMinScore, "0").is_err());
        assert_eq!(c, Config::default());
    }
}
