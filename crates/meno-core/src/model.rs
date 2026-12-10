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

/// A piece of a cloze prompt.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClozePart<'a> {
    Text(&'a str),
    Blank(&'a str),
}

/// Split a cloze prompt at its `{{blanks}}`. The one place that knows this
/// grammar; an unterminated `{{` is ordinary text.
pub fn cloze_parts(prompt: &str) -> Vec<ClozePart<'_>> {
    let mut parts = Vec::new();
    let mut rest = prompt;
    while let Some(start) = rest.find("{{") {
        let after = &rest[start + 2..];
        let Some(end) = after.find("}}") else { break };
        if start > 0 {
            parts.push(ClozePart::Text(&rest[..start]));
        }
        parts.push(ClozePart::Blank(&after[..end]));
        rest = &after[end + 2..];
    }
    if !rest.is_empty() {
        parts.push(ClozePart::Text(rest));
    }
    parts
}

impl ItemDraft {
    /// The blanks of a cloze prompt, in order.
    pub fn cloze_blanks(&self) -> Vec<String> {
        cloze_parts(&self.prompt)
            .into_iter()
            .filter_map(|p| match p {
                ClozePart::Blank(b) => Some(b.to_string()),
                ClozePart::Text(_) => None,
            })
            .collect()
    }

    /// The prompt with each `{{blank}}` replaced by `[…]`, for display.
    pub fn cloze_masked(&self) -> String {
        cloze_parts(&self.prompt)
            .into_iter()
            .map(|p| match p {
                ClozePart::Text(t) => t,
                ClozePart::Blank(_) => "[…]",
            })
            .collect()
    }

    /// The prompt with the blanks filled in and the braces gone.
    pub fn cloze_filled(&self) -> String {
        cloze_parts(&self.prompt)
            .into_iter()
            .map(|p| match p {
                ClozePart::Text(t) | ClozePart::Blank(t) => t,
            })
            .collect()
    }

    /// The question as the learner sees it: a cloze shows its blanks as `[…]`.
    pub fn display_prompt(&self) -> String {
        match self.kind {
            Kind::Cloze => self.cloze_masked(),
            Kind::Short { .. } | Kind::Choice { .. } => self.prompt.clone(),
        }
    }

    /// Every answer that counts: the accepted answers of a short question, the
    /// blanks of a cloze, the correct option of a multiple-choice one.
    pub fn accepted_answers(&self) -> Vec<String> {
        match &self.kind {
            Kind::Short { answers } => answers.clone(),
            Kind::Cloze => self.cloze_blanks(),
            Kind::Choice { options } => options
                .iter()
                .filter(|o| o.correct)
                .map(|o| o.text.clone())
                .collect(),
        }
    }

    /// The one answer to show or ask about first.
    pub fn canonical_answer(&self) -> String {
        match &self.kind {
            Kind::Short { answers } => answers[0].clone(),
            Kind::Cloze | Kind::Choice { .. } => self.accepted_answers().join(", "),
        }
    }

    /// All the answers in one line, for showing what was expected: alternatives
    /// are separated by a slash, the blanks of a cloze by commas.
    pub fn answer_summary(&self) -> String {
        match &self.kind {
            Kind::Short { answers } => answers.join("  /  "),
            Kind::Cloze | Kind::Choice { .. } => self.accepted_answers().join(", "),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::format::parse_deck;

    fn item(src: &str) -> ItemDraft {
        parse_deck(src).unwrap().items.remove(0)
    }

    #[test]
    fn the_cloze_grammar_is_scanned_in_one_place() {
        assert_eq!(
            cloze_parts("A {{b}} and {{c}}."),
            vec![
                ClozePart::Text("A "),
                ClozePart::Blank("b"),
                ClozePart::Text(" and "),
                ClozePart::Blank("c"),
                ClozePart::Text(".")
            ]
        );
        assert_eq!(cloze_parts("{{x}}"), vec![ClozePart::Blank("x")]);
        assert_eq!(cloze_parts("no blanks"), vec![ClozePart::Text("no blanks")]);
        assert_eq!(
            cloze_parts("open {{ never closed"),
            vec![ClozePart::Text("open {{ never closed")],
            "unterminated stays text"
        );
        assert_eq!(
            cloze_parts("a {{b}} c {{ d"),
            vec![
                ClozePart::Text("a "),
                ClozePart::Blank("b"),
                ClozePart::Text(" c {{ d")
            ]
        );
        assert!(cloze_parts("").is_empty());
    }

    #[test]
    fn views_of_a_cloze() {
        let c = item("C: Water is {{polar}} and {{bent}}.\n");
        assert_eq!(c.cloze_blanks(), vec!["polar", "bent"]);
        assert_eq!(c.display_prompt(), "Water is […] and […].");
        assert_eq!(c.cloze_filled(), "Water is polar and bent.");
        assert_eq!(c.accepted_answers(), vec!["polar", "bent"]);
        assert_eq!(c.answer_summary(), "polar, bent");
        assert_eq!(
            c.canonical_answer(),
            "polar, bent",
            "every blank is needed, so the canonical answer is all of them"
        );
    }

    #[test]
    fn views_of_short_and_choice_items() {
        let s = item("Q: Capital?\nA: Paris\nAlt: paris fr\n");
        assert_eq!(s.display_prompt(), "Capital?");
        assert_eq!(s.accepted_answers(), vec!["Paris", "paris fr"]);
        assert_eq!(s.canonical_answer(), "Paris");
        assert_eq!(
            s.answer_summary(),
            "Paris  /  paris fr",
            "alternatives read as alternatives"
        );
        let c = item("Q: Pick\n- [ ] no\n- [x] yes\n");
        assert_eq!(c.accepted_answers(), vec!["yes"]);
        assert_eq!(c.canonical_answer(), "yes");
        assert_eq!(c.answer_summary(), "yes");
    }
}
