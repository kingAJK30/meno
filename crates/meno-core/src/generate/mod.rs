//! LLM-backed features: question generation with a quality gate (verifier
//! pass plus text-similarity dedupe), answer judging and explanations. All of it is pure with respect to the
//! database: callers pass items in and insert the accepted drafts themselves.

use std::collections::HashSet;

use serde::Deserialize;

use crate::config::{Difficulty, GenerationConfig, QuestionType};
use crate::grade::normalise;
use crate::llm::{Llm, LlmError, Message};
use crate::model::{ItemDraft, Kind};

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

/// How alike two questions are, from 0 to 1 (trigram overlap of prompt and answers).
pub fn similarity(a: &ItemDraft, b: &ItemDraft) -> f64 {
    jaccard(&trigrams(&item_text(a)), &trigrams(&item_text(b)))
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

mod from_notes;
mod parse;
mod tutor;

pub use from_notes::{generate_from_notes, generate_from_notes_with, Grouped, NoteGroup};
use parse::{extract, parse_candidates};
pub use tutor::{answer_followup, explain_right, explain_wrong, judge_answer, reword_question};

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

impl GenRequest<'_> {
    /// Whether an existing question is one the writer and the verifier must not
    /// repeat. A missed question is the opposite: new questions are written
    /// about it, so it is neither listed as one to avoid nor a duplicate that a
    /// new question about the same fact can be refused for.
    fn must_not_repeat(&self, item: &ItemDraft) -> bool {
        !self.misses.contains(item)
    }

    /// What the notes are for in this request.
    fn notes_scope(&self) -> &'static str {
        if self.misses.is_empty() {
            "Cover different parts of the notes."
        } else {
            "Stay with the facts the learner missed (listed below): use the notes only to write new questions about them."
        }
    }

    /// The prompt's paragraph about what the learner just got wrong, if anything.
    fn missed_paragraph(&self) -> Option<String> {
        if self.misses.is_empty() {
            return None;
        }
        let missed: Vec<String> = self.misses.iter().take(10).map(describe).collect();
        Some(format!("\nThe learner just got these wrong. Every new question must test the SAME fact or idea as one of them, never a different fact from the notes. Ask it in a very different way: other wording, another angle (an example, a cause, a comparison, an application) or another format, so it cannot be answered by remembering how the old one was phrased. Never copy or lightly reword a missed question.\n{}\n", missed.join("\n")))
    }

    /// The angle to lean toward, rotated with each request so a deck does not
    /// fill with one kind of question. None after a miss: those questions are
    /// about the missed fact, from any angle.
    fn angle_line(&self) -> Option<String> {
        self.misses.is_empty().then(|| {
            format!(
                "\nThis time lean toward questions about {}.\n",
                ANGLES[self.existing.len() % ANGLES.len()]
            )
        })
    }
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
{"type":"short","question":"...","answers":["canonical answer","accepted variant"]}
{"type":"cloze","text":"Mount {{Everest}} is the highest mountain above sea level."}
{"type":"choice","question":"...","options":[{"text":"...","correct":true},{"text":"...","correct":false},{"text":"...","correct":false}]}
Exactly one option is correct in a choice question.
Never write a true/false or yes/no question, and never make "true" or "false" an answer or an option: ask for the fact itself.
In a cloze, put the real missing term inside the double braces (as {{Everest}} above), never a placeholder such as "answer" or "blank".
A cloze is one sentence (two at most), taken or adapted from the notes, never a whole paragraph.
Write mathematics as TeX between dollar signs, for example $x^2 + 1$ or $\frac{a}{b}$; always use dollar signs for formulas, exponents and subscripts ($10^{-3}$, $H_2O$), and plain words for everything else. The only formatting allowed is **bold** for a key term, *italic* and `code`; no headings, tables or links.
Every element also has "rote": true when the question is a fact to memorise (a term, name, date, number or formula) and false when it asks why or how, or to apply, compare or explain; and "concepts": the category from the Categories list below when there is one, otherwise one or two short topic names (two to four words) from the notes, for example "concepts":["Cell respiration"]. Never leave out "rote" or "concepts".
Every element is one complete JSON object that starts with {"type":..., and every [ and { you open is closed."#;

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

/// What each difficulty level asks of a question.
fn difficulty_rule(d: Difficulty) -> &'static str {
    match d {
        Difficulty::Easy => "EASY: recall of one stated fact (a term, name, number or definition), asked directly, with a short and obvious answer",
        Difficulty::Medium => "MEDIUM: understanding, not look-up. Ask why something happens, what causes it or follows from it, what it is for, or how it differs from something else. The answer is an explanation of a sentence or less, never a bare name or term",
        Difficulty::Hard => "HARD: reasoning across the material. Never ask for a single fact that one sentence states: a question that opens \"What is\", \"Which\" or \"Name\" is a look-up and is not allowed at this level. Instead ask the learner to compare or contrast two things, predict what would happen if something changed, apply an idea to a new situation, or combine two separate facts to reach a conclusion. The answer follows from the notes without being quoted from them. For multiple choice, make every wrong option plausible",
    }
}

/// One fact asked at each level. Small models follow a worked contrast far more
/// closely than a description of it. The topic is deliberately not one a
/// learner is likely to be studying, so it is not copied.
const LEVEL_EXAMPLE: &str = "The same fact asked at each level (the fact: water boils at a lower temperature on a mountain because the air pressure is lower). This shows the style only; write about the learner's material, not about water:\n\
- EASY: At what temperature does water boil at sea level?\n\
- MEDIUM: Why does water boil at a lower temperature on a mountain?\n\
- HARD: A hiker's pasta takes much longer to cook at a high camp than at home, even though the pot is boiling hard. Explain why.\n";

/// The instructions for how hard the questions are and what kinds to write.
fn style_rules(cfg: &GenerationConfig) -> String {
    let mut out = String::new();
    if !cfg.difficulty.is_empty() {
        let mut levels = cfg.difficulty.clone();
        levels.sort();
        levels.dedup();
        out.push_str("\nDifficulty. ");
        out.push_str(if levels.len() == 1 {
            "Write every question at this level:\n"
        } else {
            "Spread the questions over these levels:\n"
        });
        for d in levels {
            out.push_str(&format!("- {}\n", difficulty_rule(d)));
        }
        out.push_str("Ignore the difficulty of the existing questions.\n");
        out.push_str(LEVEL_EXAMPLE);
    }
    let types = cfg.allowed_types();
    if types.len() < QuestionType::ALL.len() {
        let names: Vec<&str> = types.iter().map(|t| t.word()).collect();
        out.push_str(&format!(
            "\nQuestion types. Write ONLY these types: {}. Any other type is discarded.\n",
            names.join(", ")
        ));
    }
    if !cfg.avoid.is_empty() {
        out.push_str(
            "\nStanding rules from the learner. Never write a question that breaks one:\n",
        );
        for rule in &cfg.avoid {
            out.push_str(&format!("- {rule}\n"));
        }
    }
    out
}

/// Angles a batch can lean toward, so one fact is not asked the same way twice.
const ANGLES: [&str; 6] = [
    "what things are and how they are defined",
    "causes and effects",
    "comparisons and differences",
    "applying an idea to a new situation",
    "examples and cases",
    "numbers, order and conditions",
];

fn generation_prompt(req: &GenRequest, cfg: &GenerationConfig, n: usize) -> Vec<Message> {
    let sample: Vec<String> = req
        .existing
        .iter()
        .rev()
        .filter(|i| req.must_not_repeat(i))
        .take(25)
        .map(describe)
        .collect();
    let existing_rule = if cfg.difficulty.is_empty() {
        "do not repeat them; match their level and style"
    } else {
        "do not repeat them"
    };
    let mut user = format!(
        "Deck: {}\n\nExisting questions ({existing_rule}):\n{}\n",
        req.deck_name,
        if sample.is_empty() {
            "(none yet)".to_string()
        } else {
            sample.join("\n")
        }
    );
    // A demanding question may need two statements put together, so at the
    // harder levels the answer may follow from the notes instead of being quoted.
    let answer_rule = if cfg.difficulty.iter().any(|d| *d != Difficulty::Easy) {
        "every answer must be stated in them or follow directly from what they state"
    } else {
        "every answer must be stated in them"
    };
    if !req.notes.is_empty() {
        user.push_str(&format!(
            "\nThe learner's own notes. Write the questions from these notes: every question must be answerable from them, and {answer_rule}. Do not add facts from elsewhere. {}\n\n{}\n",
            req.notes_scope(),
            notes_block(req.notes)
        ));
    }
    user.push_str(&req.missed_paragraph().unwrap_or_default());
    user.push_str(&req.angle_line().unwrap_or_default());
    if !cfg.concepts.is_empty() {
        user.push_str(&format!(
            "\nCategories. Give every question exactly one of these as its \"concepts\", copied exactly: {}.\n",
            cfg.concepts.join(", ")
        ));
        // Cover the whole deck: lean toward the categories with the fewest questions.
        let mut by_load: Vec<(usize, &String)> = cfg
            .concepts
            .iter()
            .enumerate()
            .map(|(i, c)| (cfg.concept_load.get(i).copied().unwrap_or(0), c))
            .collect();
        by_load.sort_by_key(|(n, _)| *n);
        if by_load.first().map(|(n, _)| *n) != by_load.last().map(|(n, _)| *n) {
            let thin: Vec<String> = by_load
                .iter()
                .take(3)
                .map(|(n, c)| format!("{c} ({n} so far)"))
                .collect();
            user.push_str(&format!(
                "Spread the questions over all the categories, and write most about the ones with the fewest questions: {}.\n",
                thin.join(", ")
            ));
        }
    }
    if let Some(focus) = &cfg.focus {
        user.push_str(&format!(
            "\nThe learner knows the topic \"{focus}\" least: write most of the questions about it.\n"
        ));
    }
    user.push_str(&style_rules(cfg));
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
            "You are a strict reviewer of study questions. Score the question on three things, each from 1 (worst) to 5 (best), so a good question scores 5 on all three: \
             correct (the stated answer is factually right), clear (unambiguous wording), \
             answerable (a learner can answer from the question alone, and exactly one answer fits). \
             Also set duplicate to true if it tests the same fact or idea as ANY existing question \
             listed, even when worded differently or in another format (cloze vs short answer). \
             For a cloze, the text inside {{double braces}} is the answer: score correct 1 if it is a \
             placeholder such as \"answer\" or \"blank\" instead of the actual missing term. \
             Reply with ONLY JSON, for example for a good question that repeats nothing: {\"correct\":5,\"clear\":5,\"answerable\":5,\"duplicate\":false,\"reason\":\"short\"}",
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

/// A question the learner could pass by guessing between two words: a short
/// answer or blank that is only true/false or yes/no, or a choice whose options
/// are all such words.
fn is_true_false(item: &ItemDraft) -> bool {
    let word = |s: &str| {
        matches!(
            s.trim().trim_end_matches('.').to_lowercase().as_str(),
            "true" | "false" | "yes" | "no" | "t" | "f"
        )
    };
    match &item.kind {
        Kind::Short { answers } => answers.iter().all(|a| word(a)),
        Kind::Cloze => {
            let blanks = item.cloze_blanks();
            !blanks.is_empty() && blanks.iter().all(|b| word(b))
        }
        Kind::Choice { options } => options.iter().all(|o| word(&o.text)),
    }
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
    let reply = llm.complete(&generation_prompt(req, cfg, ask))?;
    let (mut candidates, malformed) = parse_candidates(&reply);
    report.malformed = malformed;
    // Questions go under the deck's categories and no others.
    if !cfg.concepts.is_empty() {
        let mut load = cfg.concept_load.clone();
        load.resize(cfg.concepts.len(), 0);
        for c in &mut candidates {
            crate::categories::file_under(c, &cfg.concepts, &load);
            if let Some(i) = crate::mastery::concepts_of(c)
                .first()
                .and_then(|n| cfg.concepts.iter().position(|k| k == n))
            {
                load[i] += 1;
            }
        }
    }
    // The model is asked for the chosen types, but not trusted to obey.
    let allowed = cfg.allowed_types();
    let (candidates, unwanted): (Vec<_>, Vec<_>) = candidates
        .into_iter()
        .partition(|c| allowed.contains(&QuestionType::of(&c.kind)));
    report
        .rejected
        .extend(unwanted.into_iter().map(|item| Rejected {
            item,
            reason: "not one of the question types asked for".into(),
        }));

    let (candidates, guessable): (Vec<_>, Vec<_>) =
        candidates.into_iter().partition(|c| !is_true_false(c));
    report
        .rejected
        .extend(guessable.into_iter().map(|item| Rejected {
            item,
            reason: "a true/false question can be passed by guessing".into(),
        }));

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
        // A new question about a missed fact is wanted, so the missed question is not
        // one the verifier may call it a duplicate of (an exact copy was refused above).
        let neighbours: Vec<&ItemDraft> = known
            .nearest(&scores)
            .into_iter()
            .filter(|n| req.must_not_repeat(n))
            .collect();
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

#[cfg(test)]
mod tests;

#[cfg(test)]
mod answer_dedupe_tests;

#[cfg(test)]
mod semantic_dedupe_tests;

#[cfg(test)]
mod placeholder_blank_tests;

#[cfg(test)]
mod notes_tests;
