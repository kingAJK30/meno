//! Plain data types shared across the core.

/// One choice of a multiple-choice item.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Choice {
    pub text: String,
    pub correct: bool,
}

/// What kind of question an item is, and its answer data.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Kind {
    /// Typed answer; any of `answers` is accepted (first is canonical).
    Short { answers: Vec<String> },
    /// Cloze: the prompt contains `{{blank}}` markers.
    Cloze,
    /// Multiple choice; always has at least two options, exactly one correct.
    Choice { options: Vec<Choice> },
}

/// An item as written in a deck file, before it has a database identity.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ItemDraft {
    pub prompt: String,
    pub kind: Kind,
    pub explanation: Option<String>,
    pub tags: Vec<String>,
}

/// A deck as written in a deck file.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct DeckDraft {
    pub name: String,
    pub tags: Vec<String>,
    pub items: Vec<ItemDraft>,
}

impl ItemDraft {
    /// The blanks of a cloze prompt, in order.
    pub fn cloze_blanks(&self) -> Vec<String> {
        let mut out = Vec::new();
        let mut rest = self.prompt.as_str();
        while let Some(start) = rest.find("{{") {
            let after = &rest[start + 2..];
            let Some(end) = after.find("}}") else { break };
            out.push(after[..end].to_string());
            rest = &after[end + 2..];
        }
        out
    }
}

impl ItemDraft {
    /// The prompt with each `{{blank}}` replaced by `[…]`, for display.
    pub fn cloze_masked(&self) -> String {
        let mut out = String::new();
        let mut rest = self.prompt.as_str();
        while let Some(start) = rest.find("{{") {
            out.push_str(&rest[..start]);
            let after = &rest[start + 2..];
            let Some(end) = after.find("}}") else {
                out.push_str(&rest[start..]);
                return out;
            };
            out.push_str("[…]");
            rest = &after[end + 2..];
        }
        out.push_str(rest);
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn masks_and_lists_blanks() {
        let d = ItemDraft {
            prompt: "A {{b}} and {{c}}.".into(),
            kind: Kind::Cloze,
            explanation: None,
            tags: vec![],
        };
        assert_eq!(d.cloze_masked(), "A […] and […].");
        assert_eq!(d.cloze_blanks(), vec!["b", "c"]);
    }
}
