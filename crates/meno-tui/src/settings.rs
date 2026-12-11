//! The settings screen: a form over `Config`, built from the shared table.

use meno_core::config::Config;
use meno_core::input::{KeyCode, KeyEvent, TextInput};
pub use meno_core::settings::{all, Setting};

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
