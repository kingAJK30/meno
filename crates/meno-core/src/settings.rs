//! The settings table: every setting once, with how to read and write it.
//! Front-ends build their forms from it.
//!
//! Each setting is one entry in [`all`]: its label, help text, and how to read
//! and write it. Adding a setting means adding one entry there.

use std::fmt::Display;
use std::str::FromStr;
use std::sync::LazyLock;

use crate::config::Config;

type Getter = Box<dyn Fn(&Config) -> String + Send + Sync>;
type Setter = Box<dyn Fn(&mut Config, &str) -> Result<(), String> + Send + Sync>;

/// One option of a pick-from-a-list setting.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pick {
    /// What is stored (a language code).
    pub value: String,
    /// What the person reads.
    pub label: String,
    pub on: bool,
    /// Chosen but no longer available, so it can only be unticked.
    pub missing: bool,
}

/// How a setting is chosen by ticking options.
pub struct Picks {
    /// The options and which are ticked, or why they cannot be listed.
    options: fn(&Config) -> Result<Vec<Pick>, String>,
    /// The current value in words, for the row of the form.
    summary: fn(&Config) -> String,
}

pub struct Setting {
    /// The group it is listed under; filled in by `group`.
    pub section: &'static str,
    pub label: &'static str,
    pub help: &'static str,
    /// Shown masked.
    pub secret: bool,
    /// Chosen by ticking options in a list rather than typed.
    pub picks: Option<Picks>,
    get: Getter,
    set: Setter,
}

impl Setting {
    /// A stable name for this setting in a form, from its label, so a form
    /// keeps working when settings are added or reordered.
    pub fn key(&self) -> String {
        let slug: String = self
            .label
            .to_lowercase()
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
            .collect();
        format!("set-{}", slug.trim_matches('-'))
    }

    pub fn get(&self, c: &Config) -> String {
        (self.get)(c)
    }

    /// Set from typed text.
    pub fn set(&self, c: &mut Config, text: &str) -> Result<(), String> {
        (self.set)(c, text.trim())
    }

    /// The options of a pick-from-a-list setting, and which are on. None for
    /// a setting that is typed or flipped; an error says why the list is not
    /// available (for example, Tesseract is not installed).
    pub fn options(&self, c: &Config) -> Option<Result<Vec<Pick>, String>> {
        self.picks.as_ref().map(|p| (p.options)(c))
    }

    /// The value as a person reads it: the names of the chosen options for a
    /// pick-from-a-list setting, the stored text otherwise.
    pub fn shown(&self, c: &Config) -> String {
        match &self.picks {
            Some(p) => (p.summary)(c),
            None => self.get(c),
        }
    }

    /// Set a pick-from-a-list setting from the values of the ticked options.
    pub fn set_picked(&self, c: &mut Config, values: &[String]) -> Result<(), String> {
        self.set(c, &values.join("+"))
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
        section: "",
        label,
        help,
        secret: false,
        picks: None,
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
        section: "",
        label,
        help,
        secret: false,
        picks: None,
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

/// The OCR languages: ticked from those Tesseract has, shown by name.
fn languages(
    label: &'static str,
    help: &'static str,
    get: fn(&Config) -> &str,
    set: fn(&mut Config, String),
    options: fn(&Config) -> Result<Vec<Pick>, String>,
    summary: fn(&Config) -> String,
) -> Setting {
    let plain = text(label, help, get, set);
    Setting {
        // Any way of writing a list is accepted (the config file allows "eng,spa"),
        // and it is kept in the order Tesseract reads best.
        set: Box::new(move |c, s| {
            let codes = crate::ocr::language_codes(s);
            if codes.is_empty() {
                return Err(format!("{label}: choose at least one language"));
            }
            set(c, crate::ocr::join_languages(&codes));
            Ok(())
        }),
        picks: Some(Picks { options, summary }),
        ..plain
    }
}

/// Stamp every setting in `items` with its section.
fn group(section: &'static str, items: Vec<Setting>) -> Vec<Setting> {
    items
        .into_iter()
        .map(|s| Setting { section, ..s })
        .collect()
}

/// A whole-seconds view of a setting stored in milliseconds.
fn seconds(
    label: &'static str,
    help: &'static str,
    max_secs: u64,
    get: fn(&Config) -> u64,
    set: fn(&mut Config, u64),
) -> Setting {
    let plain = text(label, help, |_| "", |_, _| {});
    Setting {
        get: Box::new(move |c| {
            let ms = get(c);
            if ms.is_multiple_of(1000) {
                (ms / 1000).to_string()
            } else {
                format!("{:.1}", ms as f64 / 1000.0)
            }
        }),
        set: Box::new(move |c, s| {
            let v: f64 = s
                .parse()
                .map_err(|_| format!("{label}: \"{s}\" is not a valid number"))?;
            if !(0.0..=max_secs as f64).contains(&v) {
                return Err(format!("{label} must be between 0 and {max_secs}"));
            }
            set(c, (v * 1000.0).round() as u64);
            Ok(())
        }),
        ..plain
    }
}

/// The settings, in the order people need them. Only what a person actually
/// changes is here; the tuning knobs (retention, the quality bar, token budgets,
/// OCR internals, and so on) live in the config file and are listed in
/// docs/configuration.md.
static ALL: LazyLock<Vec<Setting>> = LazyLock::new(|| {
    let mut all = Vec::new();
    all.extend(group(
        "AI model",
        vec![
            url(
                "Server URL",
                "where your AI model runs (any OpenAI-compatible server)",
                |c| &c.llm.base_url,
                |c, v| c.llm.base_url = v,
            ),
            text(
                "Model",
                "the model's name, as your server lists it",
                |c| &c.llm.model,
                |c, v| c.llm.model = v,
            ),
            text(
                "API key",
                "leave blank for a model running on your own computer",
                |c| &c.llm.api_key,
                |c, v| c.llm.api_key = v,
            )
            .secret(),
            text(
                "Model for images & scans",
                "reads photos and scanned pages; blank means images cannot be added",
                |c| &c.llm.vision_model,
                |c, v| c.llm.vision_model = v,
            ),
            languages(
                "OCR languages",
                "the languages your notes are written in. English is always read last, so accents in the other language win",
                |c| &c.ocr.languages,
                |c, v| c.ocr.languages = v,
                language_options,
                language_summary,
            ),
        ],
    ));
    all.extend(group(
        "Studying",
        vec![
            number(
                "Questions to write at first",
                "written when a deck is made from notes",
                (1, 100),
                |c| c.generation.first_batch,
                |c, v| c.generation.first_batch = v,
            ),
            text(
                "Export folder",
                "where exports are offered to be saved; empty means your Downloads folder",
                |c| &c.study.export_dir,
                |c, v| c.study.export_dir = v,
            ),
            seconds(
                "Endless auto-advance (seconds)",
                "pause before a correct answer moves on; 0 waits for Enter",
                10,
                |c| c.study.endless_auto_advance_ms,
                |c, v| c.study.endless_auto_advance_ms = v,
            ),
        ],
    ));
    all
});

/// Every setting, in display order, grouped by section.
pub fn all() -> &'static [Setting] {
    &ALL
}

/// Apply a submitted form to `cfg`: each field is named by [`Setting::key`].
/// A field the form did not send is left as it is, a blank secret keeps the
/// current one, a ticked list arrives as repeated values (with an empty one
/// that says the list was on the form).
/// Returns what was wrong; on any error `cfg` may be partly changed, so apply
/// to a copy.
pub fn apply_posted(cfg: &mut Config, fields: &[(String, String)]) -> Vec<String> {
    let mut errors = Vec::new();
    for setting in all() {
        let key = setting.key();
        let sent = || fields.iter().filter(|(k, _)| *k == key);
        let result = if setting.picks.is_some() {
            if sent().next().is_none() {
                continue;
            }
            let ticked: Vec<String> = sent()
                .map(|(_, v)| v.clone())
                .filter(|v| !v.is_empty())
                .collect();
            setting.set_picked(cfg, &ticked)
        } else {
            let Some((_, given)) = fields.iter().rev().find(|(k, _)| *k == key) else {
                continue;
            };
            if setting.secret && given.is_empty() {
                continue;
            }
            setting.set(cfg, given)
        };
        if let Err(e) = result {
            errors.push(e);
        }
    }
    errors
}

/// What became of writing the settings to disk.
#[derive(Debug, PartialEq, Eq)]
pub enum Saved {
    Written,
    /// The config file is a symlink (managed by Nix or Home Manager, into a
    /// read-only store): the change lasts for this session only.
    SessionOnly,
    /// There is no config file to write (tests, or none chosen).
    NoFile,
    Failed(String),
}

/// Write `cfg` to `path`, unless that file is managed elsewhere.
pub fn save(cfg: &Config, path: Option<&std::path::Path>) -> Saved {
    let Some(path) = path else {
        return Saved::NoFile;
    };
    if std::fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_symlink()) {
        return Saved::SessionOnly;
    }
    match cfg.save(path) {
        Ok(()) => Saved::Written,
        Err(e) => Saved::Failed(e.to_string()),
    }
}

/// The OCR languages to tick: those Tesseract has, with the chosen ones on.
fn language_options(c: &Config) -> Result<Vec<Pick>, String> {
    crate::ocr::language_choices(&c.ocr.command, &c.ocr.languages).map(|choices| {
        choices
            .into_iter()
            .map(|l| Pick {
                label: if l.missing {
                    format!("{} (not installed)", l.name)
                } else {
                    l.name
                },
                value: l.code,
                on: l.on,
                missing: l.missing,
            })
            .collect()
    })
}

/// The chosen languages by name, in the order they are read: "Spanish, English".
fn language_summary(c: &Config) -> String {
    let names: Vec<String> = crate::ocr::language_codes(&c.ocr.languages)
        .iter()
        .map(|code| crate::ocr::language_name(code))
        .collect();
    if names.is_empty() {
        "none chosen".into()
    } else {
        names.join(", ")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(unix)]
    use std::os::unix::fs::PermissionsExt;

    /// A stand-in `tesseract` that lists these languages.
    #[cfg(unix)]
    fn fake_tesseract(tag: &str, langs: &[&str]) -> (std::path::PathBuf, String) {
        let dir = std::env::temp_dir().join(format!("meno-set-tess-{tag}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let script = dir.join("tesseract");
        let mut body =
            String::from("#!/bin/sh\necho 'List of available languages in \"/x\" (9):'\n");
        for l in langs {
            body.push_str(&format!("echo {l}\n"));
        }
        std::fs::write(&script, body).unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        let cmd = script.to_string_lossy().to_string();
        (dir, cmd)
    }

    fn setting() -> &'static Setting {
        all().iter().find(|s| s.label == "OCR languages").unwrap()
    }

    fn posted(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    #[test]
    fn a_posted_form_changes_what_it_sends_and_keeps_the_rest() {
        let mut c = Config::default();
        c.llm.api_key = "secret".into();
        let errors = apply_posted(
            &mut c,
            &posted(&[
                ("set-model", "m2"),
                ("set-api-key", ""),
                ("set-questions-to-write-at-first", "30"),
            ]),
        );
        assert!(errors.is_empty(), "{errors:?}");
        assert_eq!(c.llm.model, "m2");
        assert_eq!(c.llm.api_key, "secret", "a blank secret is kept");
        assert_eq!(c.generation.first_batch, 30);
        let errors = apply_posted(&mut c, &posted(&[("set-server-url", "ftp://x")]));
        assert_eq!(errors.len(), 1);
    }

    #[cfg(unix)]
    #[test]
    fn a_symlinked_config_is_session_only_and_none_is_no_file() {
        let dir = std::env::temp_dir().join(format!("meno-save-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let target = dir.join("real.toml");
        std::fs::write(&target, "").unwrap();
        let link = dir.join("config.toml");
        std::os::unix::fs::symlink(&target, &link).unwrap();
        let c = Config::default();
        assert_eq!(save(&c, Some(&link)), Saved::SessionOnly);
        assert_eq!(std::fs::read_to_string(&target).unwrap(), "");
        assert_eq!(save(&c, Some(&dir.join("new.toml"))), Saved::Written);
        assert_eq!(save(&c, None), Saved::NoFile);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn every_setting_has_its_own_stable_form_key() {
        let keys: std::collections::HashSet<String> = all().iter().map(|s| s.key()).collect();
        assert_eq!(keys.len(), all().len());
        assert!(keys.contains("set-server-url"));
    }

    #[cfg(unix)]
    #[test]
    fn the_languages_are_listed_by_name_with_the_chosen_ones_ticked() {
        let (dir, cmd) =
            fake_tesseract("list", &["eng", "osd", "spa", "fra", "script/Latin", "xyz"]);
        let mut c = Config::default();
        c.ocr.command = cmd;
        c.ocr.languages = "eng,spa".into();
        let picks = setting().options(&c).unwrap().unwrap();
        let shown: Vec<(&str, &str, bool)> = picks
            .iter()
            .map(|p| (p.value.as_str(), p.label.as_str(), p.on))
            .collect();
        assert_eq!(
            shown,
            [
                ("eng", "English", true),
                ("fra", "French", false),
                ("spa", "Spanish", true),
                ("xyz", "xyz", false),
            ],
            "orientation data and script models are not languages; unknown codes show as they are"
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    #[cfg(unix)]
    #[test]
    fn a_chosen_language_that_is_not_installed_can_be_unticked() {
        let (dir, cmd) = fake_tesseract("missing", &["eng"]);
        let mut c = Config::default();
        c.ocr.command = cmd;
        c.ocr.languages = "spa+eng".into();
        let picks = setting().options(&c).unwrap().unwrap();
        let spa = picks.iter().find(|p| p.value == "spa").unwrap();
        assert!(spa.on && spa.missing && spa.label == "Spanish (not installed)");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn without_tesseract_the_reason_is_given_instead_of_a_list() {
        let mut c = Config::default();
        c.ocr.command = "definitely-not-a-tesseract".into();
        assert!(setting()
            .options(&c)
            .unwrap()
            .unwrap_err()
            .contains("not installed"));
        c.ocr.command = String::new();
        assert!(setting()
            .options(&c)
            .unwrap()
            .unwrap_err()
            .contains("turned off"));
        assert!(all().iter().filter(|s| s.picks.is_some()).count() == 1);
        assert!(all()
            .iter()
            .filter(|s| s.picks.is_none())
            .all(|s| s.options(&c).is_none()));
    }

    #[test]
    fn ticked_languages_are_stored_english_last_and_one_is_required() {
        let mut c = Config::default();
        let s = setting();
        s.set_picked(&mut c, &["eng".into(), "spa".into()]).unwrap();
        assert_eq!(c.ocr.languages, "spa+eng");
        s.set_picked(&mut c, &["eng".into()]).unwrap();
        assert_eq!(c.ocr.languages, "eng");
        s.set_picked(&mut c, &["fra".into(), "deu".into()]).unwrap();
        assert_eq!(c.ocr.languages, "fra+deu", "others keep the order given");
        let err = s.set_picked(&mut c, &[]).unwrap_err();
        assert_eq!(err, "OCR languages: choose at least one language");
        assert_eq!(c.ocr.languages, "fra+deu", "unchanged by the refusal");
        // Typed text still works, with any separator.
        s.set(&mut c, "eng, spa").unwrap();
        assert_eq!(c.ocr.languages, "spa+eng");
    }

    #[test]
    fn the_row_shows_names_not_codes() {
        let mut c = Config::default();
        assert_eq!(setting().shown(&c), "English");
        c.ocr.languages = "spa+eng".into();
        assert_eq!(setting().shown(&c), "Spanish, English");
        c.ocr.languages = "eng,spa".into();
        assert_eq!(setting().shown(&c), "English, Spanish", "as configured");
        c.ocr.languages = "zzz".into();
        assert_eq!(setting().shown(&c), "zzz");
        // Other settings show what they store.
        let url = all().iter().find(|s| s.label == "Server URL").unwrap();
        assert_eq!(url.shown(&c), url.get(&c));
    }
}
