//! LLM-backed features: question generation with a quality gate (verifier
//! pass plus text-similarity dedupe), answer judging and explanations. All of it is pure with respect to the
//! database: callers pass items in and insert the accepted drafts themselves.

use std::collections::HashSet;

use serde::Deserialize;

use crate::config::GenerationConfig;
use crate::grade::{normalise, Verdict};
use crate::llm::{Llm, LlmError, Message};
use crate::model::{Choice, ItemDraft, Kind};

/// Text used to compare items for duplication: the prompt plus the answers.
fn item_text(item: &ItemDraft) -> String {
    format!("{} {}", item.prompt, item.accepted_answers().join(" "))
}

fn trigrams(s: &str) -> HashSet<String> {
    let padded: Vec<char> = format!("  {} ", normalise(s)).chars().collect();
    padded.windows(3).map(|w| w.iter().collect()).collect()
}

fn jaccard(a: &HashSet<String>, b: &HashSet<String>) -> f64 {
    let union = a.union(b).count();
    if union == 0 {
        return 1.0;
    }
    a.intersection(b).count() as f64 / union as f64
}

/// The deck's questions with each one's trigrams worked out once, so checking a
/// candidate costs one pass over them instead of re-normalising every text.
struct Known {
    items: Vec<ItemDraft>,
    grams: Vec<HashSet<String>>,
}

impl Known {
    fn new(items: &[ItemDraft]) -> Self {
        Known {
            grams: items.iter().map(|i| trigrams(&item_text(i))).collect(),
            items: items.to_vec(),
        }
    }

    fn push(&mut self, item: ItemDraft) {
        self.grams.push(trigrams(&item_text(&item)));
        self.items.push(item);
    }

    /// How similar `item` is to each known question, in order.
    fn scores(&self, item: &ItemDraft) -> Vec<f64> {
        let grams = trigrams(&item_text(item));
        self.grams.iter().map(|k| jaccard(&grams, k)).collect()
    }

    /// The questions closest to whatever `scores` was computed for, closest first.
    fn nearest(&self, scores: &[f64]) -> Vec<&ItemDraft> {
        let mut order: Vec<usize> = (0..self.items.len()).collect();
        order.sort_by(|&a, &b| scores[b].total_cmp(&scores[a]));
        order
            .into_iter()
            .take(NEIGHBOURS)
            .map(|i| &self.items[i])
            .collect()
    }
}

// ---------------------------------------------------------------- parsing

/// The slice of `s` from the first `open` to the last `close`, which skips
/// prose and code fences around a JSON payload.
fn extract(s: &str, open: char, close: char) -> Option<&str> {
    let a = s.find(open)?;
    let b = s.rfind(close)?;
    (b > a).then(|| &s[a..=b])
}

#[derive(Deserialize)]
struct WireItem {
    #[serde(rename = "type", default)]
    kind: String,
    question: Option<String>,
    text: Option<String>,
    answers: Option<Vec<String>>,
    options: Option<Vec<WireOption>>,
    explanation: Option<String>,
    tags: Option<Vec<String>>,
}

#[derive(Deserialize)]
struct WireOption {
    text: String,
    #[serde(default)]
    correct: bool,
}

fn clean(s: &str) -> String {
    s.trim().to_string()
}

/// Words a model writes inside a cloze's braces instead of the missing term.
fn is_placeholder_blank(blank: &str) -> bool {
    const PLACEHOLDERS: &[&str] = &[
        "",
        "answer",
        "answers",
        "blank",
        "blanks",
        "word",
        "term",
        "missing",
        "missing word",
        "missing term",
        "fill in",
        "fill in the blank",
        "your answer",
        "correct answer",
        "the answer",
    ];
    PLACEHOLDERS.contains(&normalise(blank).as_str())
}

fn wire_to_item(w: WireItem) -> Option<ItemDraft> {
    let explanation = w.explanation.map(|e| clean(&e)).filter(|e| !e.is_empty());
    let tags = w
        .tags
        .unwrap_or_default()
        .into_iter()
        .map(|t| clean(&t))
        .filter(|t| !t.is_empty())
        .collect();
    let (prompt, kind) = match w.kind.as_str() {
        "short" => {
            let mut answers: Vec<String> = Vec::new();
            for a in w
                .answers?
                .iter()
                .map(|a| clean(a))
                .filter(|a| !a.is_empty())
            {
                if !answers.iter().any(|x| normalise(x) == normalise(&a)) {
                    answers.push(a);
                }
            }
            (
                clean(&w.question?),
                (!answers.is_empty()).then_some(Kind::Short { answers })?,
            )
        }
        "cloze" => {
            let text = clean(&w.text?);
            if !(text.contains("{{") && text.contains("}}")) {
                return None;
            }
            let probe = ItemDraft {
                prompt: text.clone(),
                kind: Kind::Cloze,
                explanation: None,
                tags: vec![],
            };
            // A blank that holds a placeholder instead of the missing term can
            // never be answered correctly.
            if probe.cloze_blanks().iter().any(|b| is_placeholder_blank(b)) {
                return None;
            }
            (text, Kind::Cloze)
        }
        "choice" => {
            let options: Vec<Choice> = w
                .options?
                .into_iter()
                .map(|o| Choice {
                    text: clean(&o.text),
                    correct: o.correct,
                })
                .collect();
            if options.len() < 2
                || options.iter().filter(|o| o.correct).count() != 1
                || options.iter().any(|o| o.text.is_empty())
            {
                return None;
            }
            (clean(&w.question?), Kind::Choice { options })
        }
        _ => return None,
    };
    (!prompt.is_empty()).then_some(ItemDraft {
        prompt,
        kind,
        explanation,
        tags,
    })
}

/// Parse a model reply into items; entries that are malformed are skipped.
/// The count of skipped entries is returned alongside.
fn parse_candidates(reply: &str) -> (Vec<ItemDraft>, usize) {
    let Some(json) = extract(reply, '[', ']') else {
        return (vec![], 0);
    };
    let Ok(raw) = serde_json::from_str::<Vec<serde_json::Value>>(json) else {
        return (vec![], 0);
    };
    let mut items = Vec::new();
    let mut skipped = 0;
    for v in raw {
        match serde_json::from_value::<WireItem>(v)
            .ok()
            .and_then(wire_to_item)
        {
            Some(i) => items.push(i),
            None => skipped += 1,
        }
    }
    (items, skipped)
}

// ------------------------------------------------------------- generation

#[derive(Debug, Clone)]
pub struct GenRequest<'a> {
    pub deck_name: &'a str,
    /// Existing items, used for style, scope and dedupe.
    pub existing: &'a [ItemDraft],
    /// Items the learner just missed; new questions should probe the same ideas.
    pub misses: &'a [ItemDraft],
    pub count: usize,
    /// Excerpts of the learner's own notes. When present, questions are written
    /// from them and from nothing else.
    pub notes: &'a [String],
}

#[derive(Debug, Clone, PartialEq)]
pub struct Rejected {
    pub item: ItemDraft,
    pub reason: String,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Report {
    pub accepted: Vec<ItemDraft>,
    pub rejected: Vec<Rejected>,
    /// Entries the model produced that were not valid items at all.
    pub malformed: usize,
}

const SCHEMA: &str = r#"Reply with ONLY a JSON array. Each element is one of:
{"type":"short","question":"...","answers":["canonical answer","accepted variant"],"explanation":"one sentence","tags":["..."]}
{"type":"cloze","text":"Mount {{Everest}} is the highest mountain above sea level.","explanation":"...","tags":["..."]}
{"type":"choice","question":"...","options":[{"text":"...","correct":true},{"text":"...","correct":false},{"text":"...","correct":false}],"explanation":"...","tags":["..."]}
Exactly one option is correct in a choice question.
In a cloze, put the real missing term inside the double braces (as {{Everest}} above), never a placeholder such as "answer" or "blank".
Write mathematics as TeX between dollar signs, for example $x^2 + 1$ or $\frac{a}{b}$."#;

fn describe(item: &ItemDraft) -> String {
    match item.kind {
        Kind::Cloze => format!("C: {}", item.prompt),
        Kind::Short { .. } | Kind::Choice { .. } => {
            format!("Q: {} | A: {}", item.prompt, item.canonical_answer())
        }
    }
}

fn notes_block(notes: &[String]) -> String {
    notes
        .iter()
        .enumerate()
        .map(|(i, n)| format!("[excerpt {}]\n{n}", i + 1))
        .collect::<Vec<_>>()
        .join("\n\n")
}

fn generation_prompt(req: &GenRequest, n: usize) -> Vec<Message> {
    let sample: Vec<String> = req.existing.iter().rev().take(25).map(describe).collect();
    let mut user = format!(
        "Deck: {}\n\nExisting questions (do not repeat them; match their level and style):\n{}\n",
        req.deck_name,
        if sample.is_empty() {
            "(none yet)".to_string()
        } else {
            sample.join("\n")
        }
    );
    if !req.notes.is_empty() {
        user.push_str(&format!(
            "\nThe learner's own notes. Write the questions from these notes: every question must be answerable from them, and every answer must be stated in them. Do not add facts from elsewhere. Cover different parts of the notes.\n\n{}\n",
            notes_block(req.notes)
        ));
    }
    if !req.misses.is_empty() {
        let missed: Vec<String> = req.misses.iter().take(10).map(describe).collect();
        user.push_str(&format!("\nThe learner just got these wrong. Write questions on the same topics that test DIFFERENT facts: causes, consequences, comparisons, examples or related terms. Never restate a missed question in other words.\n{}\n", missed.join("\n")));
    }
    user.push_str(&format!("\nWrite {n} new questions. Mix question types where it fits. Every answer must be factually correct and unambiguous."));
    vec![
        Message::system(format!(
            "You write study questions for a spaced-repetition tool.\n{SCHEMA}"
        )),
        Message::user(user),
    ]
}

#[derive(Deserialize)]
struct Scores {
    correct: u8,
    clear: u8,
    answerable: u8,
    #[serde(default)]
    reason: String,
    /// The question tests the same fact as one of the listed existing questions.
    #[serde(default)]
    duplicate: bool,
}

/// How many of the closest existing questions the verifier is shown.
const NEIGHBOURS: usize = 4;

/// The verifier's decision on one candidate.
enum Review {
    Pass,
    Reject(String),
}

/// Ask the model to grade a candidate and to say whether it repeats one of
/// `neighbours`. Text similarity cannot see paraphrases ("which organelle
/// makes proteins" vs "what synthesises proteins"), so the model does.
/// Err only for connection-level failures; an unusable reply is a `Reject`.
fn verify(
    llm: &dyn Llm,
    item: &ItemDraft,
    neighbours: &[&ItemDraft],
    notes: &[String],
    min_score: u8,
) -> Result<Review, LlmError> {
    let source = if notes.is_empty() {
        String::new()
    } else {
        format!(
            "The learner's notes the question was written from:\n{}\n\nIf the stated answer is not supported by these notes, score correct 1.\n\n",
            notes_block(notes)
        )
    };
    let existing = if neighbours.is_empty() {
        "(none)".to_string()
    } else {
        neighbours
            .iter()
            .map(|n| describe(n))
            .collect::<Vec<_>>()
            .join("\n")
    };
    let msgs = [
        Message::system(
            "You are a strict reviewer of study questions. Score the question from 1 to 5 on: \
             correct (the stated answer is factually right), clear (unambiguous wording), \
             answerable (a learner can answer from the question alone, and exactly one answer fits). \
             Also set duplicate to true if it tests the same fact or idea as ANY existing question \
             listed, even when worded differently or in another format (cloze vs short answer). \
             For a cloze, the text inside {{double braces}} is the answer: score correct 1 if it is a \
             placeholder such as \"answer\" or \"blank\" instead of the actual missing term. \
             Reply with ONLY JSON: {\"correct\":n,\"clear\":n,\"answerable\":n,\"duplicate\":false,\"reason\":\"short\"}",
        ),
        Message::user(format!("{source}Existing questions:\n{existing}\n\nQuestion to review:\n{}", describe(item))),
    ];
    let reply = match llm.complete(&msgs) {
        Ok(r) => r,
        Err(e @ LlmError::Unreachable(_)) => return Err(e),
        Err(e) => return Ok(Review::Reject(format!("verifier failed: {e}"))),
    };
    let Some(s) = extract(&reply, '{', '}').and_then(|j| serde_json::from_str::<Scores>(j).ok())
    else {
        return Ok(Review::Reject("verifier reply was not valid JSON".into()));
    };
    Ok(if s.duplicate {
        Review::Reject(format!("repeats an existing question: {}", s.reason))
    } else if s.correct.min(s.clear).min(s.answerable) < min_score {
        Review::Reject(format!(
            "failed quality check (correct {}, clear {}, answerable {}): {}",
            s.correct, s.clear, s.answerable, s.reason
        ))
    } else {
        Review::Pass
    })
}

/// Generate, dedupe and verify new items. Returns at most `req.count` accepted.
///
/// Errors only when the model server cannot be reached; individual bad
/// candidates end up in `Report::rejected`.
pub fn generate(
    llm: &dyn Llm,
    req: &GenRequest,
    cfg: &GenerationConfig,
) -> Result<Report, LlmError> {
    let mut report = Report::default();
    if req.count == 0 {
        return Ok(report);
    }
    // Ask for extra: some will fail the gate.
    let ask = req.count + req.count.div_ceil(2);
    let reply = llm.complete(&generation_prompt(req, ask))?;
    let (candidates, malformed) = parse_candidates(&reply);
    report.malformed = malformed;

    let mut known = Known::new(req.existing);
    for cand in candidates {
        if report.accepted.len() >= req.count {
            break;
        }
        let scores = known.scores(&cand);
        let dup = scores.iter().copied().fold(0.0, f64::max);
        if dup >= cfg.duplicate_threshold {
            report.rejected.push(Rejected {
                item: cand,
                reason: format!("near-duplicate ({:.0}% similar)", dup * 100.0),
            });
            continue;
        }
        let neighbours = known.nearest(&scores);
        match verify(llm, &cand, &neighbours, req.notes, cfg.min_score)? {
            Review::Reject(reason) => report.rejected.push(Rejected { item: cand, reason }),
            Review::Pass => {
                known.push(cand.clone());
                report.accepted.push(cand);
            }
        }
    }
    Ok(report)
}

// ------------------------------------------------------- other LLM helpers

/// Ask the model whether a typed answer is acceptable. Used for answers the
/// fuzzy grader called `Ambiguous`. Anything but a clear "correct" is `Incorrect`.
pub fn judge_answer(llm: &dyn Llm, item: &ItemDraft, given: &str) -> Result<Verdict, LlmError> {
    let msgs = [
        Message::system("You grade a learner's answer. Accept answers that mean the same as the reference, ignoring wording and minor typos; reject wrong or missing key facts. Reply with exactly one word: CORRECT or INCORRECT."),
        Message::user(format!("{}\nLearner's answer: {}", describe(item), given)),
    ];
    let reply = llm.complete(&msgs)?.to_uppercase();
    Ok(if reply.contains("INCORRECT") {
        Verdict::Incorrect
    } else if reply.contains("CORRECT") {
        Verdict::Correct
    } else {
        Verdict::Incorrect
    })
}

/// A short explanation of why the learner's answer was wrong.
pub fn explain_wrong(llm: &dyn Llm, item: &ItemDraft, given: &str) -> Result<String, LlmError> {
    let msgs = [
        Message::system("You are a concise tutor. In at most two sentences, explain why the learner's answer is wrong and what the right idea is. No preamble."),
        Message::user(format!("{}\nLearner's answer: {}", describe(item), given)),
    ];
    llm.complete(&msgs)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::llm::FakeLlm;

    fn short(q: &str, a: &str) -> ItemDraft {
        ItemDraft {
            prompt: q.into(),
            kind: Kind::Short {
                answers: vec![a.into()],
            },
            explanation: None,
            tags: vec![],
        }
    }

    fn cfg() -> GenerationConfig {
        GenerationConfig::default()
    }

    const GOOD: &str = r#"{"correct":5,"clear":5,"answerable":5,"reason":"fine"}"#;
    const BAD: &str = r#"{"correct":2,"clear":5,"answerable":5,"reason":"answer is wrong"}"#;

    fn similarity(a: &str, b: &str) -> f64 {
        jaccard(&trigrams(a), &trigrams(b))
    }

    #[test]
    fn similarity_basics() {
        assert!(
            similarity(
                "What organelle makes ATP? Mitochondria",
                "what organelle makes ATP?? mitochondria"
            ) > 0.9
        );
        assert!(similarity("What organelle makes ATP?", "Capital of France?") < 0.2);
    }

    #[test]
    fn parses_all_kinds_tolerates_fences_and_counts_malformed() {
        let reply = "Sure! Here you go:\n```json\n[
          {\"type\":\"short\",\"question\":\"Q1?\",\"answers\":[\"a\"],\"explanation\":\"e\",\"tags\":[\"t\"]},
          {\"type\":\"cloze\",\"text\":\"The {{sun}} is a star.\"},
          {\"type\":\"choice\",\"question\":\"Q3?\",\"options\":[{\"text\":\"x\",\"correct\":true},{\"text\":\"y\",\"correct\":false}]},
          {\"type\":\"cloze\",\"text\":\"no blank\"},
          {\"type\":\"choice\",\"question\":\"two right\",\"options\":[{\"text\":\"x\",\"correct\":true},{\"text\":\"y\",\"correct\":true}]},
          {\"type\":\"mystery\"}
        ]\n```";
        let (items, skipped) = parse_candidates(reply);
        assert_eq!(items.len(), 3);
        assert_eq!(skipped, 3);
        assert_eq!(items[0].explanation.as_deref(), Some("e"));
        assert_eq!(items[0].tags, vec!["t"]);
        assert_eq!(parse_candidates("no json here"), (vec![], 0));
    }

    #[test]
    fn accepts_good_rejects_duplicates_and_low_quality() {
        let existing = vec![short("What organelle produces ATP?", "Mitochondria")];
        let gen = r#"[
          {"type":"short","question":"What organelle produces ATP?","answers":["Mitochondria"]},
          {"type":"short","question":"What is the powerhouse of nothing?","answers":["wrong"]},
          {"type":"short","question":"Which molecule carries genetic code?","answers":["DNA"]}
        ]"#;
        let llm = FakeLlm::ok([gen, BAD, GOOD]);
        let req = GenRequest {
            deck_name: "Bio",
            existing: &existing,
            misses: &[],
            count: 5,
            notes: &[],
        };
        let r = generate(&llm, &req, &cfg()).unwrap();
        assert_eq!(r.accepted.len(), 1);
        assert_eq!(r.accepted[0].prompt, "Which molecule carries genetic code?");
        assert_eq!(r.rejected.len(), 2);
        assert!(r.rejected[0].reason.contains("near-duplicate"));
        assert!(r.rejected[1].reason.contains("failed quality check"));
        assert_eq!(
            llm.seen.lock().unwrap().len(),
            3,
            "1 generate + 2 verifies (duplicate skipped verify)"
        );
    }

    #[test]
    fn dedupes_within_the_batch_and_caps_at_count() {
        let gen = r#"[
          {"type":"short","question":"Largest planet?","answers":["Jupiter"]},
          {"type":"short","question":"Largest planet?","answers":["Jupiter"]},
          {"type":"short","question":"Smallest planet?","answers":["Mercury"]},
          {"type":"short","question":"Closest star to Earth?","answers":["The Sun"]}
        ]"#;
        let llm = FakeLlm::ok([gen, GOOD, GOOD, GOOD]);
        let req = GenRequest {
            deck_name: "Space",
            existing: &[],
            misses: &[],
            count: 2,
            notes: &[],
        };
        let r = generate(&llm, &req, &cfg()).unwrap();
        assert_eq!(r.accepted.len(), 2);
        assert_eq!(r.accepted[1].prompt, "Smallest planet?");
    }

    #[test]
    fn prompt_includes_misses_and_asks_for_extra() {
        let missed = vec![short("Why is water polar?", "bent shape")];
        let llm = FakeLlm::ok(["[]"]);
        let req = GenRequest {
            deck_name: "Chem",
            existing: &[],
            misses: &missed,
            count: 4,
            notes: &[],
        };
        generate(&llm, &req, &cfg()).unwrap();
        let seen = llm.seen.lock().unwrap();
        let user = &seen[0][1].content;
        assert!(
            user.contains("Why is water polar?") && user.contains("Write 6 new questions"),
            "{user}"
        );
    }

    #[test]
    fn unreachable_server_aborts_but_bad_verifier_output_only_rejects() {
        let gen = r#"[{"type":"short","question":"Q?","answers":["a"]}]"#;
        let req = GenRequest {
            deck_name: "D",
            existing: &[],
            misses: &[],
            count: 1,
            notes: &[],
        };
        let down = FakeLlm::new([Err(LlmError::Unreachable("down".into()))]);
        assert!(generate(&down, &req, &cfg()).is_err());
        let mid = FakeLlm::new([
            Ok(gen.to_string()),
            Err(LlmError::Unreachable("died".into())),
        ]);
        assert!(generate(&mid, &req, &cfg()).is_err());
        let garbled = FakeLlm::ok([gen, "I think it is fine"]);
        let r = generate(&garbled, &req, &cfg()).unwrap();
        assert!(r.accepted.is_empty());
        assert!(r.rejected[0].reason.contains("not valid JSON"));
    }

    #[test]
    fn count_zero_makes_no_calls() {
        let llm = FakeLlm::ok([]);
        let req = GenRequest {
            deck_name: "D",
            existing: &[],
            misses: &[],
            count: 0,
            notes: &[],
        };
        assert_eq!(generate(&llm, &req, &cfg()).unwrap(), Report::default());
        assert!(llm.seen.lock().unwrap().is_empty());
    }

    #[test]
    fn judge_is_conservative() {
        let it = short("Q?", "a");
        assert_eq!(
            judge_answer(&FakeLlm::ok(["CORRECT"]), &it, "a").unwrap(),
            Verdict::Correct
        );
        assert_eq!(
            judge_answer(&FakeLlm::ok(["INCORRECT"]), &it, "a").unwrap(),
            Verdict::Incorrect
        );
        assert_eq!(
            judge_answer(&FakeLlm::ok(["hmm, maybe"]), &it, "a").unwrap(),
            Verdict::Incorrect
        );
    }
}

#[cfg(test)]
mod answer_dedupe_tests {
    use super::*;

    #[test]
    fn repeated_answers_are_collapsed() {
        let (items, _) = parse_candidates(
            r#"[{"type":"short","question":"Q?","answers":["Nucleus","nucleus"," the nucleus "]}]"#,
        );
        assert_eq!(
            items[0].kind,
            Kind::Short {
                answers: vec!["Nucleus".into()]
            }
        );
    }
}

#[cfg(test)]
mod semantic_dedupe_tests {
    use super::*;
    use crate::llm::FakeLlm;

    fn short(q: &str, a: &str) -> ItemDraft {
        ItemDraft {
            prompt: q.into(),
            kind: Kind::Short {
                answers: vec![a.into()],
            },
            explanation: None,
            tags: vec![],
        }
    }

    #[test]
    fn paraphrase_flagged_by_the_verifier_is_rejected_and_sees_neighbours() {
        let existing = vec![
            short("Which organelle synthesises proteins?", "Ribosome"),
            short("Capital of France?", "Paris"),
        ];
        let gen = r#"[
          {"type":"short","question":"Which organelle is involved in protein synthesis?","answers":["Ribosome"]},
          {"type":"short","question":"What carries oxygen in blood?","answers":["Haemoglobin"]}
        ]"#;
        let dup = r#"{"correct":5,"clear":5,"answerable":5,"duplicate":true,"reason":"same as the ribosome question"}"#;
        let fine = r#"{"correct":5,"clear":5,"answerable":5,"duplicate":false,"reason":"ok"}"#;
        let llm = FakeLlm::ok([gen, dup, fine]);
        let req = GenRequest {
            deck_name: "Bio",
            existing: &existing,
            misses: &[],
            count: 5,
            notes: &[],
        };
        let r = generate(&llm, &req, &GenerationConfig::default()).unwrap();
        assert_eq!(r.accepted.len(), 1);
        assert_eq!(r.accepted[0].prompt, "What carries oxygen in blood?");
        assert!(r.rejected[0]
            .reason
            .contains("repeats an existing question"));
        // The verifier was shown the closest existing question, ribosome first.
        let seen = llm.seen.lock().unwrap();
        let first_verify = &seen[1][1].content;
        assert!(
            first_verify.contains("Which organelle synthesises proteins?"),
            "{first_verify}"
        );
        assert!(first_verify.find("synthesises").unwrap() < first_verify.find("Capital").unwrap());
    }

    #[test]
    fn accepted_items_become_neighbours_for_later_candidates() {
        let gen = r#"[
          {"type":"short","question":"Largest planet?","answers":["Jupiter"]},
          {"type":"short","question":"Which planet is biggest?","answers":["Jupiter"]}
        ]"#;
        let ok = r#"{"correct":5,"clear":5,"answerable":5,"duplicate":false}"#;
        let dup = r#"{"correct":5,"clear":5,"answerable":5,"duplicate":true,"reason":"same"}"#;
        let llm = FakeLlm::ok([gen, ok, dup]);
        let req = GenRequest {
            deck_name: "S",
            existing: &[],
            misses: &[],
            count: 5,
            notes: &[],
        };
        let r = generate(&llm, &req, &GenerationConfig::default()).unwrap();
        assert_eq!(r.accepted.len(), 1);
        let seen = llm.seen.lock().unwrap();
        assert!(
            seen[2][1].content.contains("Largest planet?"),
            "second candidate is checked against the first"
        );
    }
}

#[cfg(test)]
mod placeholder_blank_tests {
    use super::*;

    fn cloze(text: &str) -> String {
        format!(r#"[{{"type":"cloze","text":"{text}"}}]"#)
    }

    #[test]
    fn clozes_whose_blank_is_a_placeholder_are_rejected_as_malformed() {
        for bad in [
            "{{answer}}",
            "{{ Answer }}",
            "{{blank}}",
            "{{...}}",
            "{{ }}",
            "{{the answer}}",
            "{{____}}",
        ] {
            let (items, skipped) = parse_candidates(&cloze(&format!(
                "Photosynthesis occurs in the {bad} of the plant cell."
            )));
            assert!(items.is_empty(), "{bad} should be rejected");
            assert_eq!(skipped, 1, "{bad}");
        }
        // One bad blank among good ones still spoils the question.
        let (items, _) = parse_candidates(&cloze("{{Plants}} make {{answer}}."));
        assert!(items.is_empty());
    }

    #[test]
    fn real_blanks_are_accepted_including_ones_that_merely_contain_a_placeholder_word() {
        let (items, skipped) = parse_candidates(&cloze(
            "Photosynthesis occurs in the {{chloroplast}} of the plant cell.",
        ));
        assert_eq!((items.len(), skipped), (1, 0));
        let (items, _) = parse_candidates(&cloze("The {{answer key}} is hidden."));
        assert_eq!(items.len(), 1, "only a bare placeholder word is rejected");
    }

    #[test]
    fn the_prompt_never_shows_the_model_a_placeholder_to_copy() {
        assert!(
            !SCHEMA.contains("{{answer}}"),
            "that example is what made the model write {{{{answer}}}} into real questions"
        );
        assert!(!SCHEMA.contains("{{blank}}"));
        let example = SCHEMA
            .lines()
            .find(|l| l.contains("\"type\":\"cloze\""))
            .unwrap();
        let (items, _) = parse_candidates(&format!("[{}]", example.replace("\"...\"", "\"x\"")));
        assert_eq!(
            items.len(),
            1,
            "the schema's own cloze example is a valid question: {example}"
        );
    }
}

// ------------------------------------------------------- generation from notes

/// A few chunks of the learner's notes that one model call is written from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NoteGroup {
    pub chunks: Vec<String>,
    /// The note all the chunks came from, when there is exactly one.
    pub note: Option<crate::notes::NoteId>,
}

/// The result of writing questions from several groups of notes.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Grouped {
    pub report: Report,
    /// The source note of each accepted question, in the same order.
    pub notes: Vec<Option<crate::notes::NoteId>>,
}

/// Write `count` questions, spreading them over the groups so that a large
/// set of notes is covered rather than one corner of it. With no groups this
/// is plain `generate`. A group that cannot reach the model ends the run, but
/// questions already accepted are kept.
pub fn generate_from_notes(
    llm: &dyn Llm,
    deck_name: &str,
    existing: &[ItemDraft],
    misses: &[ItemDraft],
    count: usize,
    groups: &[NoteGroup],
    cfg: &GenerationConfig,
) -> Result<Grouped, LlmError> {
    let mut out = Grouped::default();
    if groups.is_empty() {
        let req = GenRequest {
            deck_name,
            existing,
            misses,
            count,
            notes: &[],
        };
        out.report = generate(llm, &req, cfg)?;
        out.notes = vec![None; out.report.accepted.len()];
        return Ok(out);
    }
    let mut known: Vec<ItemDraft> = existing.to_vec();
    for (i, group) in groups.iter().enumerate() {
        let remaining = count.saturating_sub(out.report.accepted.len());
        if remaining == 0 {
            break;
        }
        let share = remaining.div_ceil(groups.len() - i);
        let req = GenRequest {
            deck_name,
            existing: &known,
            misses,
            count: share,
            notes: &group.chunks,
        };
        let report = match generate(llm, &req, cfg) {
            Ok(r) => r,
            Err(e) if out.report.accepted.is_empty() => return Err(e),
            Err(_) => break,
        };
        known.extend(report.accepted.iter().cloned());
        out.notes
            .extend(std::iter::repeat_n(group.note, report.accepted.len()));
        out.report.accepted.extend(report.accepted);
        out.report.rejected.extend(report.rejected);
        out.report.malformed += report.malformed;
    }
    Ok(out)
}

#[cfg(test)]
mod notes_tests {
    use super::*;
    use crate::llm::FakeLlm;

    fn cfg() -> GenerationConfig {
        GenerationConfig::default()
    }

    const PASS: &str = r#"{"correct":5,"clear":5,"answerable":5,"duplicate":false,"reason":"ok"}"#;

    fn one(q: &str) -> String {
        format!(r#"[{{"type":"short","question":"{q}","answers":["a"]}}]"#)
    }

    #[test]
    fn the_prompt_carries_the_notes_and_insists_on_them() {
        let req = GenRequest {
            deck_name: "D",
            existing: &[],
            misses: &[],
            count: 3,
            notes: &["Mitochondria make ATP.".to_string()],
        };
        let msgs = generation_prompt(&req, 3);
        let user = &msgs[1].content;
        assert!(
            user.contains("[excerpt 1]\nMitochondria make ATP."),
            "{user}"
        );
        assert!(user.contains("Do not add facts from elsewhere"));
        assert!(user.contains("(none yet)"), "an empty deck says so");
    }

    #[test]
    fn without_notes_the_prompt_is_unchanged() {
        let req = GenRequest {
            deck_name: "D",
            existing: &[],
            misses: &[],
            count: 3,
            notes: &[],
        };
        assert!(!generation_prompt(&req, 3)[1].content.contains("own notes"));
    }

    #[test]
    fn the_verifier_sees_the_notes_the_question_came_from() {
        let llm = FakeLlm::ok([PASS]);
        let item = ItemDraft {
            prompt: "Q?".into(),
            kind: Kind::Short {
                answers: vec!["a".into()],
            },
            explanation: None,
            tags: vec![],
        };
        verify(&llm, &item, &[], &["the source text".to_string()], 4).unwrap();
        let sent = llm.seen.lock().unwrap()[0][1].content.clone();
        assert!(sent.contains("the source text"));
        assert!(sent.contains("not supported by these notes"));
    }

    #[test]
    fn questions_are_spread_over_groups_and_remember_their_note() {
        let llm = FakeLlm::new([
            Ok(one("From one?")),
            Ok(PASS.into()),
            Ok(one("From two?")),
            Ok(PASS.into()),
        ]);
        let groups = [
            NoteGroup {
                chunks: vec!["alpha".into()],
                note: Some(1),
            },
            NoteGroup {
                chunks: vec!["beta".into()],
                note: None,
            },
        ];
        let got = generate_from_notes(&llm, "D", &[], &[], 2, &groups, &cfg()).unwrap();
        assert_eq!(got.report.accepted.len(), 2);
        assert_eq!(got.notes, vec![Some(1), None]);
        let seen = llm.seen.lock().unwrap();
        assert!(seen[0][1].content.contains("alpha"));
        assert!(seen[2][1].content.contains("beta"));
        assert!(
            seen[2][1].content.contains("From one?"),
            "the second group knows what the first wrote, so it does not repeat it"
        );
    }

    #[test]
    fn a_dead_server_after_some_success_keeps_what_was_made() {
        let llm = FakeLlm::new([
            Ok(one("Made?")),
            Ok(PASS.into()),
            Err(LlmError::Unreachable("gone".into())),
        ]);
        let groups = [
            NoteGroup {
                chunks: vec!["a".into()],
                note: Some(1),
            },
            NoteGroup {
                chunks: vec!["b".into()],
                note: Some(2),
            },
        ];
        let got = generate_from_notes(&llm, "D", &[], &[], 2, &groups, &cfg()).unwrap();
        assert_eq!(got.report.accepted.len(), 1);
        let none = FakeLlm::new([Err(LlmError::Unreachable("gone".into()))]);
        assert!(generate_from_notes(&none, "D", &[], &[], 2, &groups, &cfg()).is_err());
    }

    #[test]
    fn with_no_groups_it_is_plain_generation() {
        let llm = FakeLlm::new([Ok(one("Plain?")), Ok(PASS.into())]);
        let got = generate_from_notes(&llm, "D", &[], &[], 1, &[], &cfg()).unwrap();
        assert_eq!(got.report.accepted.len(), 1);
        assert_eq!(got.notes, vec![None]);
    }
}
