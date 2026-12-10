//! The settings screen: saving, applying and testing the connection.
//! The form itself (fields, validation, editing keys) is `crate::settings`.

use meno_core::schedule::Scheduler;
use ratatui::crossterm::event::KeyEvent;

use super::modals::Purpose;
use super::{App, Modal, Screen};
use crate::settings::{self, SettingsView};

pub fn hint(sv: &SettingsView) -> String {
    if sv.editing.is_some() {
        "Enter apply · Esc cancel".into()
    } else {
        "↑↓ select · Enter edit · s save · t test connection · Esc back".into()
    }
}

impl App {
    pub(super) fn open_settings(&mut self) {
        self.screen = Screen::Settings(Box::new(SettingsView::new(self.cfg.clone())));
    }

    pub(super) fn settings_key(&mut self, key: KeyEvent) {
        let Screen::Settings(sv) = &mut self.screen else {
            return;
        };
        match settings::handle_key(sv, key) {
            settings::Action::None => {}
            settings::Action::Error(e) => self.set_error(e),
            settings::Action::Back => {
                if sv.dirty {
                    self.modal = Some(Modal::Confirm {
                        text: "Discard unsaved settings? (y/n)".into(),
                        purpose: Purpose::DiscardSettings,
                    });
                } else {
                    let r = self.show_library(0);
                    self.report(r);
                }
            }
            settings::Action::Save => {
                let draft = sv.draft.clone();
                self.apply_settings(draft);
            }
            settings::Action::TestConnection => {
                sv.conn_status = Some("Testing connection…".into());
                let llm_cfg = sv.draft.llm.clone();
                self.running_jobs += 1;
                self.jobs.test_connection(llm_cfg);
            }
        }
    }

    /// Make `draft` the live configuration and write it to disk.
    fn apply_settings(&mut self, draft: meno_core::config::Config) {
        // A symlinked config is managed elsewhere (e.g. Home Manager, which
        // links into the read-only Nix store): apply it for this session only.
        let managed = self.config_path.as_ref().is_some_and(|p| {
            std::fs::symlink_metadata(p).is_ok_and(|m| m.file_type().is_symlink())
        });
        if let (Some(path), false) = (&self.config_path, managed) {
            if let Err(e) = draft.save(path) {
                self.set_error(format!("Could not save settings: {e}"));
                return;
            }
        }
        self.llm = (self.factory)(&draft.llm);
        self.scheduler = Scheduler::new(draft.study.retention);
        self.cfg = draft;
        if let Screen::Settings(sv) = &mut self.screen {
            sv.dirty = false;
        }
        if managed {
            self.set_status(
                "Applied for this session only: config.toml is a symlink (managed by Nix?). Edit your Nix configuration to make it permanent.",
            );
        } else {
            self.set_status("Settings saved");
        }
    }
}
