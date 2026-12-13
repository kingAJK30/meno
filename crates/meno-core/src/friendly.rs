//! Plain-language messages for errors. Front-ends show these instead of the
//! raw error; the full chain goes to the log (see [`log_error`]).

use crate::llm::LlmError;

/// What to tell the person about `err`.
pub fn user_message(err: &(dyn std::error::Error + 'static)) -> String {
    let mut cause: Option<&(dyn std::error::Error + 'static)> = Some(err);
    while let Some(c) = cause {
        if let Some(e) = c.downcast_ref::<LlmError>() {
            return llm_message(e);
        }
        cause = c.source();
    }
    from_text(&chain(err))
}

/// The message for an error that is only text (it crossed a thread as a string).
pub fn from_text(raw: &str) -> String {
    classify(raw).unwrap_or_else(|| "Something went wrong. Please try again.".into())
}

/// Like [`from_text`], but a message that is not a known failure is returned
/// as it is (for text the app wrote itself, such as "This deck has no notes").
pub fn from_text_or_self(raw: &str) -> String {
    classify(raw).unwrap_or_else(|| raw.to_string())
}

fn classify(raw: &str) -> Option<String> {
    let text = raw.to_lowercase();
    if text.contains("401") || text.contains("403") {
        return Some("Your API key was rejected. Check it in Settings.".into());
    }
    if text.contains("404") && text.contains("not found") {
        return Some("The model isn't installed on your server.".into());
    }
    if text.contains("timed out") || text.contains("timeout") {
        return Some("The AI model took too long. Try again.".into());
    }
    if text.contains("connection refused")
        || text.contains("error sending request")
        || text.contains("cannot reach the model server")
    {
        return Some(unreachable_message());
    }
    if text.contains("sqlite") || text.contains("database") || text.contains("i/o") {
        return Some("Something went wrong saving your data.".into());
    }
    None
}

/// What the settings screen says after a connection test.
pub fn connection_result(result: &Result<Vec<String>, String>, want: &str) -> String {
    match result {
        Ok(models) if models.iter().any(|m| m == want) => "Connected ✓".into(),
        Ok(_) => format!("Connected, but model \"{want}\" isn't installed on your server"),
        Err(e) => from_text(e),
    }
}

/// The message for a model-server failure.
pub fn llm_message(e: &LlmError) -> String {
    match e {
        LlmError::Unreachable(detail) => {
            let d = detail.to_lowercase();
            if d.contains("timed out") || d.contains("timeout") {
                "The AI model took too long. Try again.".into()
            } else {
                unreachable_message()
            }
        }
        LlmError::Http { status, body } => match status {
            401 | 403 => "Your API key was rejected. Check it in Settings.".into(),
            404 => match missing_model(body) {
                Some(m) => format!("The model \"{m}\" isn't installed on your server."),
                None => "The model isn't installed on your server.".into(),
            },
            408 | 504 => "The AI model took too long. Try again.".into(),
            _ => "The AI model returned an error. Try again.".into(),
        },
        LlmError::BadResponse(_) => "The AI model gave an answer Meno couldn't read.".into(),
    }
}

fn unreachable_message() -> String {
    "Can't reach your AI model. Is it running? (Settings → Test connection)".into()
}

/// The model name in a "model 'x' not found" style body, when there is one.
fn missing_model(body: &str) -> Option<String> {
    let start = body.find(['\'', '"'])?;
    let rest = &body[start + 1..];
    let end = rest.find(['\'', '"'])?;
    let name = &rest[..end];
    (!name.is_empty() && body.to_lowercase().contains("not found")).then(|| name.to_string())
}

/// The error and its causes on one line.
pub fn chain(err: &(dyn std::error::Error + 'static)) -> String {
    let mut out = err.to_string();
    let mut cause = err.source();
    while let Some(c) = cause {
        out.push_str(": ");
        out.push_str(&c.to_string());
        cause = c.source();
    }
    out
}

/// Append the full error chain to `meno.log` under `dir`, best effort.
pub fn log_error(dir: &std::path::Path, context: &str, err: &(dyn std::error::Error + 'static)) {
    use std::io::Write;
    let _ = std::fs::create_dir_all(dir);
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join("meno.log"))
    {
        let _ = writeln!(f, "{context}: {}", chain(err));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn llm_errors_become_plain_sentences() {
        let e = LlmError::Unreachable("connection refused".into());
        assert!(user_message(&e).starts_with("Can't reach your AI model"));
        let e = LlmError::Http {
            status: 401,
            body: "{\"error\":\"bad\"}".into(),
        };
        assert_eq!(
            user_message(&e),
            "Your API key was rejected. Check it in Settings."
        );
        let e = LlmError::Http {
            status: 404,
            body: "model 'llama9' not found".into(),
        };
        assert_eq!(
            user_message(&e),
            "The model \"llama9\" isn't installed on your server."
        );
        let e = LlmError::Unreachable("operation timed out".into());
        assert_eq!(user_message(&e), "The AI model took too long. Try again.");
    }

    #[test]
    fn the_connection_test_gives_one_line_without_the_model_list() {
        let ok = Ok(vec!["a".to_string(), "b".to_string()]);
        assert_eq!(connection_result(&ok, "a"), "Connected ✓");
        let m = connection_result(&ok, "zzz");
        assert!(m.contains("zzz") && !m.contains("a, b"));
        let down = Err("cannot reach the model server: connection refused".to_string());
        assert!(connection_result(&down, "a").starts_with("Can't reach"));
    }

    #[test]
    fn nothing_raw_leaks() {
        let e = std::io::Error::other("UNIQUE constraint failed: items.id (sqlite)");
        let m = user_message(&e);
        assert!(!m.contains("UNIQUE") && !m.to_lowercase().contains("sqlite"));
    }
}
