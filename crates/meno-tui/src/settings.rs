//! The settings screen: a form over `Config`, built from the shared table.

use meno_core::config::Config;
use meno_core::input::{KeyCode, KeyEvent, TextInput};
pub use meno_core::settings::{all, Pick, Setting};

/// A list of options being ticked: the languages for OCR.
pub struct Picker {
    pub options: Vec<Pick>,
    pub cursor: usize,
}

pub struct SettingsView {
    pub draft: Config,
    pub sel: usize,
    pub editing: Option<TextInput>,
    pub picking: Option<Picker>,
    pub show_advanced: bool,
    pub conn_status: Option<String>,
}

impl SettingsView {
    pub fn new(draft: Config) -> Self {
        Self {
            draft,
            sel: 0,
            editing: None,
            picking: None,
            show_advanced: false,
            conn_status: None,
        }
    }

    /// The selected setting; None on the "Advanced settings" row.
    pub fn selected(&self) -> Option<&'static Setting> {
        all().get(self.sel)
    }

    /// Indices of the rows shown, ending with the "Advanced" row (`all().len()`).
    pub fn rows(&self) -> Vec<usize> {
        let mut v: Vec<usize> = all()
            .iter()
            .enumerate()
            .filter(|(_, s)| self.show_advanced || !s.advanced)
            .map(|(i, _)| i)
            .collect();
        v.push(all().len());
        v
    }

    fn step(&mut self, forward: bool) {
        let rows = self.rows();
        let at = rows.iter().position(|&r| r == self.sel).unwrap_or(0);
        let n = rows.len();
        self.sel = rows[if forward {
            (at + 1) % n
        } else {
            (at + n - 1) % n
        }];
    }

    /// Apply the ticked options to the selected setting.
    fn apply_picked(&mut self, values: &[String]) -> Result<(), String> {
        let s = self.selected().ok_or("not a setting")?;
        s.set_picked(&mut self.draft, values)
    }

    /// Apply `text` to the selected setting, tracking whether anything changed.
    fn apply(&mut self, text: &str) -> Result<(), String> {
        let s = self.selected().ok_or("not a setting")?;
        s.set(&mut self.draft, text)
    }
}

pub enum Action {
    None,
    Back,
    /// A change was made: apply and save it now.
    Applied,
    Save,
    TestConnection,
    Error(String),
}

pub fn handle_key(sv: &mut SettingsView, key: KeyEvent) -> Action {
    if let Some(p) = &mut sv.picking {
        let n = p.options.len().max(1);
        match key.code {
            KeyCode::Esc => sv.picking = None,
            KeyCode::Down | KeyCode::Char('j') => p.cursor = (p.cursor + 1) % n,
            KeyCode::Up | KeyCode::Char('k') => p.cursor = (p.cursor + n - 1) % n,
            KeyCode::Char(' ') => {
                if let Some(o) = p.options.get_mut(p.cursor) {
                    o.on = !o.on;
                }
            }
            KeyCode::Enter => {
                let values: Vec<String> = p
                    .options
                    .iter()
                    .filter(|o| o.on)
                    .map(|o| o.value.clone())
                    .collect();
                // Refused (none ticked) leaves the list open to fix it.
                return match sv.apply_picked(&values) {
                    Ok(()) => {
                        sv.picking = None;
                        Action::Applied
                    }
                    Err(e) => Action::Error(e),
                };
            }
            _ => {}
        }
        return Action::None;
    }
    if let Some(input) = &mut sv.editing {
        match key.code {
            KeyCode::Esc => sv.editing = None,
            KeyCode::Enter => {
                let value = input.value().to_string();
                sv.editing = None;
                return match sv.apply(&value) {
                    Ok(()) => Action::Applied,
                    Err(e) => Action::Error(e),
                };
            }
            _ => {
                input.handle(key);
            }
        }
        return Action::None;
    }
    match key.code {
        KeyCode::Down | KeyCode::Char('j') => sv.step(true),
        KeyCode::Up | KeyCode::Char('k') => sv.step(false),
        KeyCode::Enter | KeyCode::Char(' ') | KeyCode::Char('e') => {
            let Some(setting) = sv.selected() else {
                sv.show_advanced = !sv.show_advanced;
                return Action::None;
            };
            if setting.toggle {
                return match sv.apply("") {
                    Ok(()) => Action::Applied,
                    Err(e) => Action::Error(e),
                };
            } else if let Some(options) = setting.options(&sv.draft) {
                match options {
                    Ok(options) if !options.is_empty() => {
                        let cursor = options.iter().position(|o| o.on).unwrap_or(0);
                        sv.picking = Some(Picker { options, cursor });
                    }
                    Ok(_) => return Action::Error("Nothing to choose from".into()),
                    Err(why) => return Action::Error(why),
                }
            } else {
                sv.editing = Some(TextInput::new(&setting.get(&sv.draft)));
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
    fn every_setting_has_a_section_and_sections_are_contiguous() {
        let mut seen: Vec<&str> = Vec::new();
        for s in all() {
            assert!(!s.section.is_empty(), "{} has no section", s.label);
            if seen.last() != Some(&s.section) {
                assert!(!seen.contains(&s.section), "{} is split", s.section);
                seen.push(s.section);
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
        assert!(by_label("Question quality bar").set(&mut c, "0").is_err());
        assert!(by_label("Endless auto-advance (seconds)")
            .set(&mut c, "-1")
            .is_err());
        assert_eq!(c, Config::default());
        // And good ones land where they should.
        by_label("Endless auto-advance (seconds)")
            .set(&mut c, "1.5")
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
