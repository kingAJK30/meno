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
    select(&mut t, "Temperature");
    edit(&mut t, "99");
    assert!(t.status_is_error(), "an out-of-range value is rejected");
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
fn a_change_takes_effect_at_once_and_leaving_does_not_ask() {
    let mut t = TestApp::new(DECK, quiet(), vec![]);
    t.key('s');
    select(&mut t, "Test length");
    edit(&mut t, "7");
    assert_eq!(
        t.app.cfg.study.test_length, 7,
        "applied as soon as it is made"
    );
    t.code(meno_core::input::KeyCode::Esc);
    assert!(t.app.modal.is_none());
    assert_eq!(t.screen_name(), "library");
    assert_eq!(t.app.cfg.study.test_length, 7);
}

#[test]
fn the_advanced_row_expands_in_place() {
    let mut t = TestApp::new(DECK, quiet(), vec![]);
    t.key('s');
    assert!(!t.text().contains("Temperature"));
    assert!(t.text().contains("Advanced settings ▸"));
    if let Screen::Settings(sv) = &mut t.app.screen {
        sv.sel = crate::settings::all().len();
    }
    t.enter();
    assert!(t.text().contains("Temperature"), "{}", t.text());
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
    assert!(
        t.text().contains("Can't reach your AI model"),
        "{}",
        t.text()
    );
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

    assert!(
        !t.status_is_error() && t.status_text().contains("for this session"),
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

/// A stand-in `tesseract` that has English, French and Spanish.
fn fake_tesseract(tag: &str) -> (std::path::PathBuf, String) {
    use std::os::unix::fs::PermissionsExt;
    let dir = std::env::temp_dir().join(format!("meno-tui-tess-{tag}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let script = dir.join("tesseract");
    std::fs::write(
        &script,
        "#!/bin/sh\necho 'List of available languages in \"/x\" (4):'\necho eng\necho fra\necho osd\necho spa\n",
    )
    .unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    let cmd = script.to_string_lossy().to_string();
    (dir, cmd)
}

#[test]
fn ocr_languages_are_ticked_from_a_list_of_names() {
    let (dir, cmd) = fake_tesseract("tick");
    let path = dir.join("config.toml");
    let mut t = TestApp::new(DECK, quiet(), vec![]);
    t.app.config_path = Some(path.clone());
    t.key('s');
    if let Screen::Settings(sv) = &mut t.app.screen {
        sv.draft.ocr.command = cmd;
    }
    select(&mut t, "OCR languages");
    assert!(
        t.text().contains("English"),
        "the row says English, not eng: {}",
        t.text()
    );

    t.enter(); // opens the list
    let s = t.text();
    assert!(
        s.contains("[x] English") && s.contains("[ ] French") && s.contains("[ ] Spanish"),
        "{s}"
    );
    assert!(!s.contains("osd"), "orientation data is not a language");
    assert!(s.contains("Space tick"), "the footer says how: {s}");

    // Down to French, Down to Spanish (alphabetical: English, French, Spanish).
    t.code(meno_core::input::KeyCode::Down);
    t.code(meno_core::input::KeyCode::Down);
    t.key(' ');
    assert!(t.text().contains("[x] Spanish"));
    // Untick English, then confirm.
    t.code(meno_core::input::KeyCode::Up);
    t.code(meno_core::input::KeyCode::Up);
    t.key(' ');
    t.enter();
    let Screen::Settings(sv) = &t.app.screen else {
        panic!("left settings")
    };
    assert!(sv.picking.is_none(), "the list closed");
    assert_eq!(sv.draft.ocr.languages, "spa", "stored as the code");
    assert!(t.text().contains("Spanish"), "{}", t.text());

    // Reopen (the cursor starts on the first ticked language, Spanish) and tick
    // English again: it is stored last.
    t.enter();
    t.code(meno_core::input::KeyCode::Up);
    t.code(meno_core::input::KeyCode::Up);
    t.key(' ');
    t.enter();
    t.key('s');
    assert_eq!(Config::load(&path).unwrap().ocr.languages, "spa+eng");
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn ticking_nothing_is_refused_and_escape_changes_nothing() {
    let (dir, cmd) = fake_tesseract("none");
    let mut t = TestApp::new(DECK, quiet(), vec![]);
    t.key('s');
    if let Screen::Settings(sv) = &mut t.app.screen {
        sv.draft.ocr.command = cmd;
    }
    select(&mut t, "OCR languages");
    t.enter();
    t.key(' '); // untick English, the only one
    t.enter();
    assert!(t.status_is_error(), "{}", t.status_text());
    assert!(t.status_text().contains("choose at least one"));
    let Screen::Settings(sv) = &t.app.screen else {
        panic!()
    };
    assert!(sv.picking.is_some(), "still open, to tick one");
    assert_eq!(sv.draft.ocr.languages, "eng");

    t.code(meno_core::input::KeyCode::Esc);
    let Screen::Settings(sv) = &t.app.screen else {
        panic!()
    };
    assert!(sv.picking.is_none(), "cancelled, nothing changed");
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn without_tesseract_the_languages_row_says_why_instead_of_opening() {
    let mut t = TestApp::new(DECK, quiet(), vec![]); // quiet() has OCR off
    t.key('s');
    select(&mut t, "OCR languages");
    t.enter();
    assert!(t.status_is_error(), "{}", t.status_text());
    assert!(
        t.status_text().contains("OCR is turned off"),
        "{}",
        t.status_text()
    );
    let Screen::Settings(sv) = &t.app.screen else {
        panic!()
    };
    assert!(sv.picking.is_none());
}
