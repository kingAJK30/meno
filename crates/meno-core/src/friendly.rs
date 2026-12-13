//! Plain-language messages for model failures. The one place a failed model
//! call becomes text a person reads; raw detail never reaches the screen.

use crate::llm::LlmError;

/// What to tell the person when saving to the database failed.
pub const SAVE_FAILED: &str = "Something went wrong saving your data.";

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
}
