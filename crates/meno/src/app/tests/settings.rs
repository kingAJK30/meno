//! The settings screen: editing, validating, saving, and Nix-managed configs.

use meno_core::config::Config;

use super::support::{quiet, TestApp};
use crate::app::Screen;

const DECK: &str = "# Deck: Bio\n\nQ: a?\nA: b\n";

/// Move the selection to the setting with this label.
fn select(t: &mut TestApp, label: &str) {
    let index = crate::settings::all()
        .iter()
        .position(|s| s.label == label)
        .unwrap_or_else(|| panic!("no setting {label}"));
    let Screen::Settings(sv) = &mut t.app.screen else {
        panic!("not on the settings screen")
    };
    sv.sel = index;
}

/// Replace the selected setting's text with `value` and apply it.
fn edit(t: &mut TestApp, value: &str) {
    t.enter();
    t.ctrl('u');
    t.type_str(value);
    t.enter();
}

#[test]
fn settings_can_be_edited_validated_and_saved_to_disk() {
    let dir = std::env::temp_dir().join(format!("meno-set-{}", std::process::id()));
    let path = dir.join("config.toml");
    let mut t = TestApp::new(DECK, quiet(), vec![]);
    t.app.config_path = Some(path.clone());
    t.key('s');
    assert_eq!(t.screen_name(), "settings");
    select(&mut t, "Model");
    edit(&mut t, "llama3");
    assert!(t.text().contains("unsaved"));
    select(&mut t, "Temperature");
    edit(&mut t, "99");
    assert!(t.status_is_error(), "an out-of-range value is rejected");
    t.key('s');
    let saved = Config::load(&path).unwrap();
    assert_eq!(saved.llm.model, "llama3");
    assert_eq!(
        t.app.cfg.llm.model, "llama3",
        "and applied to the running app"
    );
    assert_eq!(
        saved.llm.temperature,
        Config::default().llm.temperature,
        "the rejected value was not kept"
    );
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn leaving_with_unsaved_changes_asks_first() {
    let mut t = TestApp::new(DECK, quiet(), vec![]);
    t.key('s');
    select(&mut t, "Test length");
    edit(&mut t, "7");
    t.code(ratatui::crossterm::event::KeyCode::Esc);
    assert!(t.app.modal.is_some(), "discard prompt");
    t.key('n');
    assert_eq!(t.screen_name(), "settings");
    t.code(ratatui::crossterm::event::KeyCode::Esc);
    t.key('y');
    assert_eq!(t.screen_name(), "library");
    assert_eq!(
        t.app.cfg.study.test_length,
        Config::default().study.test_length,
        "discarded"
    );
}

#[test]
fn the_api_key_is_masked_on_screen() {
    let mut t = TestApp::new(DECK, quiet(), vec![]);
    t.key('s');
    select(&mut t, "API key");
    edit(&mut t, "sk-secret-value");
    let s = t.text();
    assert!(!s.contains("sk-secret-value") && s.contains("•••"), "{s}");
}

#[test]
fn the_connection_test_reports_through_the_job_channel() {
    let mut t = TestApp::new(DECK, quiet(), vec![]);
    t.key('s');
    if let Screen::Settings(sv) = &mut t.app.screen {
        sv.draft.llm.base_url = "http://127.0.0.1:1/v1".into();
        sv.draft.llm.timeout_secs = 2;
    }
    t.key('t');
    t.job();
    assert!(t.text().contains("Connection failed"), "{}", t.text());
}

#[test]
fn a_symlinked_config_is_left_alone_and_the_user_is_told_why() {
    let dir = std::env::temp_dir().join(format!("meno-managed-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let target = dir.join("store-config.toml");
    std::fs::write(&target, "[llm]\nmodel = \"managed\"\n").unwrap();
    let link = dir.join("config.toml");
    std::os::unix::fs::symlink(&target, &link).unwrap();

    let mut t = TestApp::new(DECK, Config::load(&link).unwrap(), vec![]);
    t.app.config_path = Some(link.clone());
    t.key('s');
    select(&mut t, "Model");
    edit(&mut t, "session-only");
    t.key('s');

    assert!(
        !t.status_is_error() && t.status_text().contains("this session only"),
        "{}",
        t.status_text()
    );
    assert_eq!(t.app.cfg.llm.model, "session-only", "applied in memory");
    assert!(
        std::fs::read_to_string(&target)
            .unwrap()
            .contains("managed"),
        "the managed file is untouched"
    );
    assert!(
        std::fs::symlink_metadata(&link)
            .unwrap()
            .file_type()
            .is_symlink(),
        "still a symlink"
    );
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn a_saved_retention_reaches_the_scheduler_that_records_reviews() {
    use chrono::Utc;
    use meno_core::schedule::{Rating, Scheduler};

    let mut t = TestApp::new(DECK, quiet(), vec![]);
    let gap_after_two_goods = |s: &Scheduler| {
        let now = Utc::now();
        let first = s.review(None, Rating::Good, now);
        let second = s.review(Some(&first), Rating::Good, first.due);
        second.due - first.due
    };
    let before = gap_after_two_goods(&t.app.derived.scheduler);
    t.key('s');
    select(&mut t, "Target retention");
    edit(&mut t, "0.97");
    t.key('s');
    assert!(
        gap_after_two_goods(&t.app.derived.scheduler) < before,
        "higher retention means shorter intervals, so the new value is live"
    );
}
