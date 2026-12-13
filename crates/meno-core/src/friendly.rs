//! Plain-language messages for model failures. The one place a failed model
//! call becomes text a person reads; raw detail never reaches the screen.

use std::path::Path;

use rusqlite::ErrorCode;

use crate::llm::LlmError;
use crate::store::StoreError;

/// What to tell the person when saving to the database failed.
pub const SAVE_FAILED: &str = "Something went wrong saving your data.";

/// The SQLite failure inside a store error, if there is one.
fn sqlite_code(e: &StoreError) -> Option<ErrorCode> {
    match e {
        StoreError::Db(rusqlite::Error::SqliteFailure(f, _)) => Some(f.code),
        _ => None,
    }
}

/// What to tell the person when the library file could not be opened. Says what
/// is wrong in plain words and what to do, and that Meno has not changed the
/// file. `path` is the library; a backup copy is named when one exists.
pub fn library_problem(path: &Path, e: &StoreError) -> String {
    let shown = path.display();
    let backup = crate::store::backup_path(path);
    let restore = if backup.exists() {
        format!(
            " Meno keeps a daily copy of your library at {}; to go back to it, close Meno, move the damaged file aside and rename the copy to {}.",
            backup.display(),
            path.file_name().unwrap_or_default().to_string_lossy()
        )
    } else {
        " If you have a backup of it, copy that over this file; a deck exported from Meno can be imported into a new library.".to_string()
    };
    match (e, sqlite_code(e)) {
        (StoreError::TooNew(_), _) => format!(
            "{shown} was made by a newer Meno than this one, so this Meno will not open it. Update Meno, or use --db to choose another file."
        ),
        (StoreError::Corrupt(_), _)
        | (_, Some(ErrorCode::NotADatabase | ErrorCode::DatabaseCorrupt)) => format!(
            "{shown} is damaged, or is not a Meno library. Meno has not changed it.{restore}"
        ),
        (_, Some(ErrorCode::CannotOpen | ErrorCode::PermissionDenied | ErrorCode::ReadOnly)) => {
            format!(
                "Meno can't open {shown} for writing. Check that the folder exists and that you are allowed to write to it (or choose another place with --db)."
            )
        }
        (_, Some(ErrorCode::DatabaseBusy | ErrorCode::DatabaseLocked)) => format!(
            "{shown} is in use by another program. Is Meno (or meno-web) already running?"
        ),
        (_, Some(ErrorCode::DiskFull)) => format!(
            "There is no room on the disk to open {shown}. Free some space and try again."
        ),
        _ => format!("Meno couldn't open {shown}: {e}"),
    }
}

/// What to tell the person when the settings file could not be read. The file
/// is never rewritten while it is broken, so fixing it by hand is safe.
pub fn config_problem(path: &Path, e: &crate::config::ConfigError) -> String {
    use crate::config::ConfigError;
    match e {
        ConfigError::Parse(inner) => format!(
            "The settings file {} has a mistake in it. Meno has not changed it; fix the line below, or move the file away to start again with the defaults.\n\n{}",
            path.display(),
            inner.to_string().trim_end()
        ),
        ConfigError::Io(io) => format!("Meno can't read the settings file {}: {io}", path.display()),
        ConfigError::Write(_) => format!("Meno can't write the settings file {}.", path.display()),
    }
}

/// What to tell the person when saving failed, and whether it is something
/// they can fix. Nothing saved earlier is affected.
pub fn save_problem(e: &StoreError) -> String {
    match sqlite_code(e) {
        Some(ErrorCode::DiskFull) => {
            "Your disk is full, so that was not saved. Free some space and try again. Everything saved before is safe.".into()
        }
        Some(ErrorCode::ReadOnly | ErrorCode::PermissionDenied) => {
            "Meno can't write to its library file (is it read-only?), so that was not saved.".into()
        }
        Some(ErrorCode::DatabaseBusy | ErrorCode::DatabaseLocked) => {
            "The library is busy (is another Meno using it?), so that was not saved. Try again in a moment.".into()
        }
        _ => SAVE_FAILED.into(),
    }
}

/// What to tell the person about a failed model call.
pub fn llm_message(e: &LlmError) -> String {
    match e {
        LlmError::Unreachable(detail) => {
            let d = detail.to_lowercase();
            if d.contains("timed out") || d.contains("timeout") {
                TOO_SLOW.into()
            } else {
                "Can't reach your AI model. Is it running? (Settings → Test connection)".into()
            }
        }
        LlmError::Http { status, body } => match status {
            401 | 403 => "Your API key was rejected. Check it in Settings.".into(),
            404 => match missing_model(body) {
                Some(m) => format!("The model \"{m}\" isn't installed on your server."),
                None => "The model isn't installed on your server.".into(),
            },
            408 | 504 => TOO_SLOW.into(),
            _ => "The AI model returned an error. Try again.".into(),
        },
        LlmError::BadResponse(_) => "The AI model gave an answer Meno couldn't read.".into(),
    }
}

const TOO_SLOW: &str = "The AI model took too long. Try again.";

/// The model name in a "model 'x' not found" style body, when there is one.
fn missing_model(body: &str) -> Option<String> {
    let start = body.find(['\'', '"'])?;
    let rest = &body[start + 1..];
    let end = rest.find(['\'', '"'])?;
    let name = &rest[..end];
    (!name.is_empty() && body.to_lowercase().contains("not found")).then(|| name.to_string())
}

/// The outcome of a connection test: fine, or the one line to show.
/// `models` is what the server lists; `want` is the model in the settings.
pub fn connection_result(models: &Result<Vec<String>, String>, want: &str) -> Result<(), String> {
    match models {
        Ok(models) if models.iter().any(|m| m == want) => Ok(()),
        Ok(_) => Err(format!(
            "Connected, but model \"{want}\" isn't installed on your server"
        )),
        Err(message) => Err(message.clone()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn model_failures_become_plain_sentences() {
        let m = llm_message(&LlmError::Unreachable("connection refused".into()));
        assert!(m.starts_with("Can't reach your AI model"));
        let m = llm_message(&LlmError::Http {
            status: 401,
            body: "{\"error\":\"bad\"}".into(),
        });
        assert_eq!(m, "Your API key was rejected. Check it in Settings.");
        let m = llm_message(&LlmError::Http {
            status: 404,
            body: "model 'llama9' not found".into(),
        });
        assert_eq!(m, "The model \"llama9\" isn't installed on your server.");
        let m = llm_message(&LlmError::Unreachable("operation timed out".into()));
        assert_eq!(m, TOO_SLOW);
        let m = llm_message(&LlmError::BadResponse("{raw json".into()));
        assert!(!m.contains("raw json"));
    }

    #[test]
    fn the_connection_test_gives_one_line_without_the_model_list() {
        let ok = Ok(vec!["a".to_string(), "b".to_string()]);
        assert_eq!(connection_result(&ok, "a"), Ok(()));
        let m = connection_result(&ok, "zzz").unwrap_err();
        assert!(m.contains("zzz") && !m.contains("a, b"));
        let down = Err("Can't reach your AI model.".to_string());
        assert_eq!(
            connection_result(&down, "a").unwrap_err(),
            "Can't reach your AI model."
        );
    }

    #[test]
    fn a_broken_settings_file_names_the_file_the_line_and_what_to_do() {
        let err = crate::config::Config::load(&{
            let dir = std::env::temp_dir().join(format!("meno-cfg-{}", std::process::id()));
            std::fs::create_dir_all(&dir).unwrap();
            let p = dir.join("config.toml");
            std::fs::write(&p, "[llm]\nmodel = 5\n").unwrap();
            p
        })
        .unwrap_err();
        let msg = config_problem(Path::new("/x/config.toml"), &err);
        assert!(
            msg.contains("/x/config.toml") && msg.contains("has a mistake"),
            "{msg}"
        );
        assert!(
            msg.contains("line 2") && msg.contains("expected a string"),
            "{msg}"
        );
        assert!(msg.contains("has not changed it"), "{msg}");
        assert_eq!(
            msg.matches("expected a string").count(),
            1,
            "said once: {msg}"
        );
    }

    #[test]
    fn saving_problems_are_told_apart() {
        use rusqlite::ffi;
        let code =
            |c: i32| StoreError::Db(rusqlite::Error::SqliteFailure(ffi::Error::new(c), None));
        assert!(save_problem(&code(ffi::SQLITE_FULL)).contains("disk is full"));
        assert!(save_problem(&code(ffi::SQLITE_READONLY)).contains("read-only"));
        assert!(save_problem(&code(ffi::SQLITE_BUSY)).contains("busy"));
        assert_eq!(save_problem(&code(ffi::SQLITE_ERROR)), SAVE_FAILED);
    }
}
