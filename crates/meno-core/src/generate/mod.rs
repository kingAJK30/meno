//! LLM-backed features: question generation with a quality gate (verifier
//! pass plus text-similarity dedupe), answer judging and explanations. All of it is pure with respect to the
//! database: callers pass items in and insert the accepted drafts themselves.

use std::collections::HashSet;

use serde::Deserialize;

use crate::config::{Difficulty, GenerationConfig, QuestionType};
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
    /// A fact to memorise (true) or an idea to understand (false).
    #[serde(default)]
    rote: Option<bool>,
    /// The topics of the notes the question is about.
    #[serde(default)]
    concepts: Vec<String>,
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

/// The tags a written question carries: its topics and how it may repeat.
fn tags_of(w: &WireItem) -> Vec<String> {
    let mut tags: Vec<String> = Vec::new();
    for c in w.concepts.iter().take(2) {
        let c = clean(c);
        let tag = format!("{}{c}", crate::mastery::TAG);
        if !c.is_empty() && c.chars().count() <= 40 && !tags.contains(&tag) {
            tags.push(tag);
        }
    }
    match w.rote {
        Some(true) => tags.push(crate::meta::EXACT.into()),
        Some(false) => tags.push(crate::meta::REWORD.into()),
        None => {}
    }
    tags
}

fn wire_to_item(w: WireItem) -> Option<ItemDraft> {
    let tags = tags_of(&w);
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
        // Why an answer is wrong is written when it is wrong, from the learner's
        // own answer, not stored with the question.
        explanation: None,
        // Tags are only used for what the study engine needs: the topic (for
        // Mastery) and whether the question may be asked word for word again.
        tags,
    })
}

/// The `{...}` objects of `text`, found by matching braces outside strings.
/// Used when a reply is not valid JSON as a whole (a missing comma, a stray
/// brace, a reply cut off by the token limit): an object that is itself
/// well-formed can still be read. Stray closing braces are ignored, and an
/// object that never closes is dropped.
fn objects(text: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let (mut depth, mut start) = (0usize, 0usize);
    let (mut in_string, mut escaped) = (false, false);
    for (i, c) in text.char_indices() {
        if in_string {
            match c {
                _ if escaped => escaped = false,
                '\\' => escaped = true,
                '"' => in_string = false,
                _ => {}
            }
            continue;
        }
        match c {
            '"' if depth > 0 => in_string = true,
            '{' => {
                if depth == 0 {
                    start = i;
                }
                depth += 1;
            }
            '}' if depth > 0 => {
                depth -= 1;
                if depth == 0 {
                    out.push(&text[start..=i]);
                }
            }
            _ => {}
        }
    }
    out
}

/// Whether a JSON key (`"name":`) starts at `chars[from..]`, after any whitespace.
fn key_follows(chars: &[char], from: usize) -> bool {
    let mut i = from;
    while chars.get(i).is_some_and(|c| c.is_whitespace()) {
        i += 1;
    }
    if chars.get(i) != Some(&'"') {
        return false;
    }
    i += 1;
    let mut escaped = false;
    while let Some(&c) = chars.get(i) {
        i += 1;
        match c {
            _ if escaped => escaped = false,
            '\\' => escaped = true,
            '"' => break,
            _ => {}
        }
    }
    while chars.get(i).is_some_and(|c| c.is_whitespace()) {
        i += 1;
    }
    chars.get(i) == Some(&':')
}

/// Mend the slips small models make when they write one JSON object: an
/// array that was never closed before the next key (`"options":[{..},"concepts":..`),
/// an object closed too early with more keys after it, a closer of the wrong
/// kind, and stray closers. Nothing is added at the very end, so an object
/// cut off by the token limit stays broken and is dropped.
fn mend(chunk: &str) -> String {
    let chars: Vec<char> = chunk.chars().collect();
    let mut out = String::with_capacity(chunk.len() + 8);
    let mut stack: Vec<char> = Vec::new();
    let (mut in_string, mut escaped) = (false, false);
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        i += 1;
        if in_string {
            out.push(c);
            match c {
                _ if escaped => escaped = false,
                '\\' => escaped = true,
                '"' => in_string = false,
                _ => {}
            }
            continue;
        }
        match c {
            '"' => {
                in_string = true;
                out.push(c);
            }
            '{' | '[' => {
                stack.push(c);
                out.push(c);
            }
            ',' if stack.last() == Some(&'[') && key_follows(&chars, i) => {
                // An array that holds a key next was never closed.
                stack.pop();
                out.push_str("],");
            }
            '}' | ']' => {
                let want = if c == '}' { '{' } else { '[' };
                if !stack.contains(&want) {
                    continue; // a stray closer
                }
                while let Some(top) = stack.pop() {
                    if top == want {
                        break;
                    }
                    out.push(if top == '[' { ']' } else { '}' });
                }
                // An object closed early, with another key of it still to come.
                let mut j = i;
                while chars.get(j).is_some_and(|c| c.is_whitespace()) {
                    j += 1;
                }
                if c == '}'
                    && stack.is_empty()
                    && chars.get(j) == Some(&',')
                    && key_follows(&chars, j + 1)
                {
                    stack.push('{');
                } else {
                    out.push(c);
                }
            }
            _ => out.push(c),
        }
    }
    out
}

/// Where the entries of a reply start: each `{"type"` (or `["type"`, which
/// small models write by mistake), the first key every entry has.
fn entry_starts(reply: &str) -> Vec<usize> {
    let mut starts = Vec::new();
    for (p, _) in reply.match_indices("\"type\"") {
        let before = reply[..p].trim_end();
        let after = reply[p + 6..].trim_start();
        if (before.ends_with('{') || before.ends_with('[')) && after.starts_with(':') {
            starts.push(before.len() - 1);
        }
    }
    starts
}

/// The first JSON value in `text`, ignoring whatever follows it.
fn first_value(text: &str) -> Option<serde_json::Value> {
    serde_json::Deserializer::from_str(text)
        .into_iter::<serde_json::Value>()
        .next()?
        .ok()
}

/// Whether `text` stops inside a string or with a bracket still open: an entry
/// cut off by the token limit, as opposed to one written wrongly.
fn cut_off(text: &str) -> bool {
    let (mut depth, mut in_string, mut escaped) = (0i32, false, false);
    for c in text.chars() {
        if in_string {
            match c {
                _ if escaped => escaped = false,
                '\\' => escaped = true,
                '"' => in_string = false,
                _ => {}
            }
        } else {
            match c {
                '"' => in_string = true,
                '{' | '[' => depth += 1,
                '}' | ']' => depth -= 1,
                _ => {}
            }
        }
    }
    in_string || depth > 0
}

/// Read a reply entry by entry, mending the slips in each. Returns the
/// readable entries and how many could not be read at all. A last entry that
/// was cut off is not counted: it is not an entry that was written wrongly.
fn read_entries(reply: &str, starts: &[usize]) -> (Vec<serde_json::Value>, usize) {
    let (mut ok, mut broken) = (Vec::new(), 0);
    for (n, &start) in starts.iter().enumerate() {
        let last = n + 1 == starts.len();
        let end = starts.get(n + 1).copied().unwrap_or(reply.len());
        let mut chunk = reply[start..end].to_string();
        chunk.replace_range(0..1, "{");
        match first_value(&mend(&chunk)).or_else(|| first_value(&chunk)) {
            Some(v) => ok.push(v),
            None if last && cut_off(&chunk) => {}
            None => broken += 1,
        }
    }
    (ok, broken)
}

/// Parse a model reply into items; entries that are malformed are skipped.
/// The count of skipped entries is returned alongside.
///
/// A reply that is not valid JSON as a whole is not thrown away: the
/// questions in it that are well-formed are kept, and the rest counted as
/// skipped. Small models slip like this often enough to matter, and one
/// missing comma used to cost the whole batch.
fn parse_candidates(reply: &str) -> (Vec<ItemDraft>, usize) {
    let Some(open) = reply.find('[') else {
        return (vec![], 0);
    };
    let entries: Vec<serde_json::Value> = match extract(reply, '[', ']')
        .and_then(|json| serde_json::from_str::<Vec<serde_json::Value>>(json).ok())
    {
        Some(all) => all,
        None => {
            // Broken as a whole: read it entry by entry, mending what can be mended.
            let starts = entry_starts(&reply[open..]);
            if !starts.is_empty() {
                let starts: Vec<usize> = starts.iter().map(|s| s + open).collect();
                let (ok, broken) = read_entries(reply, &starts);
                let (items, skipped) = parse_values(ok);
                return (items, skipped + broken);
            }
            // No entry names its type first: read it object by object.
            let objs = objects(&reply[open + 1..]);
            let total = objs.len();
            let ok: Vec<serde_json::Value> = objs
                .into_iter()
                .filter_map(|o| serde_json::from_str(o).ok())
                .collect();
            let broken = total - ok.len();
            let (items, skipped) = parse_values(ok);
            return (items, skipped + broken);
        }
    };
    parse_values(entries)
}

fn parse_values(raw: Vec<serde_json::Value>) -> (Vec<ItemDraft>, usize) {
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
{"type":"short","question":"...","answers":["canonical answer","accepted variant"]}
{"type":"cloze","text":"Mount {{Everest}} is the highest mountain above sea level."}
{"type":"choice","question":"...","options":[{"text":"...","correct":true},{"text":"...","correct":false},{"text":"...","correct":false}]}
Exactly one option is correct in a choice question.
In a cloze, put the real missing term inside the double braces (as {{Everest}} above), never a placeholder such as "answer" or "blank".
A cloze is one sentence (two at most), taken or adapted from the notes, never a whole paragraph.
Write mathematics as TeX between dollar signs, for example $x^2 + 1$ or $\frac{a}{b}$.
Every element also has "rote": true when the question is a fact to memorise (a term, name, date, number or formula) and false when it asks why or how, or to apply, compare or explain; and "concepts": one or two short topic names (two to four words) from the notes, for example "concepts":["Cell respiration"]. Never leave out "rote" or "concepts".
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
    // A missed question is listed below as one to write about again, so it is not
    // also listed here as one not to repeat.
    let sample: Vec<String> = req
        .existing
        .iter()
        .rev()
        .filter(|i| !req.misses.contains(i))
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
            if req.misses.is_empty() {
                "Cover different parts of the notes."
            } else {
                "Stay with the facts the learner missed (listed below): use the notes only to write new questions about them."
            },
            notes_block(req.notes)
        ));
    }
    if !req.misses.is_empty() {
        let missed: Vec<String> = req.misses.iter().take(10).map(describe).collect();
        user.push_str(&format!("\nThe learner just got these wrong. Every new question must test the SAME fact or idea as one of them, never a different fact from the notes. Ask it in a very different way: other wording, another angle (an example, a cause, a comparison, an application) or another format, so it cannot be answered by remembering how the old one was phrased. Never copy or lightly reword a missed question.\n{}\n", missed.join("\n")));
    }
    // Rotate the angle with each request so a deck does not fill with one kind of question.
    // (Not after a miss: those questions are about the missed fact, from any angle.)
    if req.misses.is_empty() {
        user.push_str(&format!(
            "\nThis time lean toward questions about {}.\n",
            ANGLES[req.existing.len() % ANGLES.len()]
        ));
    }
    if !cfg.concepts.is_empty() {
        user.push_str(&format!(
            "\nTopics this deck already uses (reuse these names where a question fits; add a new name only for a topic not listed): {}.\n",
            cfg.concepts.join(", ")
        ));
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
    let (candidates, malformed) = parse_candidates(&reply);
    report.malformed = malformed;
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
            .filter(|n| !req.misses.contains(n))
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

// ------------------------------------------------------- other LLM helpers

/// How the judge decides. Small models are lenient with a vague answer unless
/// told plainly what counts as one, so the rejections come with examples.
const JUDGE_RULES: &str = "You grade a learner's answer against a reference answer. Accept it when it means the same as the reference: different wording, a synonym, an abbreviation, a symbol or formula, a number written another way, a description that clearly identifies exactly the same thing (for example 'the powerhouse of the cell' for mitochondria), or the right answer with extra correct detail. Ignore minor typos and spelling. Reject it when it is too vague or generic to show the learner knows the answer (for example 'a gas' for oxygen, 'something legal', 'it depends', 'a change'), when it only names a category or says it is important, when it gives only part of what the reference asks for (for example 'red' for 'red and blue'), or when it names or describes something else. First write one line starting KEY: the essential fact of the reference answer, in a few words. Then, on a new line, write VERDICT: CORRECT if the learner's answer states that fact, in any wording, or VERDICT: INCORRECT if it does not.";

/// Ask the model whether a typed answer is acceptable. Used for answers the
/// fuzzy grader called `Ambiguous`. Anything but a clear "correct" is `Incorrect`.
pub fn judge_answer(llm: &dyn Llm, item: &ItemDraft, given: &str) -> Result<Verdict, LlmError> {
    let msgs = [
        Message::system(JUDGE_RULES),
        Message::user(format!("{}\nLearner's answer: {}", describe(item), given)),
    ];
    let reply = llm.complete_quick(&msgs)?.to_uppercase();
    // The sentence before the verdict may use either word; only the verdict counts.
    let verdict = reply
        .rfind("VERDICT")
        .map_or(reply.as_str(), |i| &reply[i..]);
    Ok(if verdict.contains("INCORRECT") {
        Verdict::Incorrect
    } else if verdict.contains("CORRECT") {
        Verdict::Correct
    } else {
        Verdict::Incorrect
    })
}

/// What the explainer says when it finds the learner's answer was right after
/// all. The run then marks the answer correct instead of showing an explanation.
pub const EXPLAINER_AGREES: &str = "CORRECT";

/// Whether an explainer reply says the answer was actually right.
pub fn explainer_says_correct(reply: &str) -> bool {
    let r = reply
        .trim_start_matches(|c: char| {
            matches!(c, '*' | '_' | '`' | '"' | '\'' | '#' | '>') || c.is_whitespace()
        })
        .to_uppercase();
    r.starts_with(EXPLAINER_AGREES) && !r.starts_with("CORRECTION")
}

/// Why the learner's answer was wrong, written for that answer. `source` is
/// the passage of the learner's notes the question came from, when there is
/// one, so the explanation agrees with what they are studying.
///
/// The reply is `CORRECT` alone when the answer was in fact right (it differs
/// from the reference but means the same), so a wrong mark can be undone. An
/// empty answer is never called right.
pub fn explain_wrong(
    llm: &dyn Llm,
    item: &ItemDraft,
    given: &str,
    source: Option<&str>,
) -> Result<String, LlmError> {
    let notes = source.map_or(String::new(), |s| {
        format!("\nThe learner's notes say:\n{s}\n\nBase the explanation on the notes where they cover it.\n")
    });
    let gave_up = given.trim().is_empty();
    // Whether the answer was right after all is not left to the tutor's own
    // wording. A model asked to decide and explain in one reply either waves
    // wrong answers through or writes "Your answer is correct..." in place of
    // the one word the run looks for. The judge decides; a tutor that is told
    // the answer is wrong explains it.
    if !gave_up && judge_answer(llm, item, given)? == Verdict::Correct {
        return Ok(EXPLAINER_AGREES.to_string());
    }
    let system = if gave_up {
        "You are a concise tutor. The learner gave no answer. In at most two sentences, give the right answer and the idea behind it. Speak to the learner. No preamble, no restating the question."
    } else {
        "You are a concise tutor. The learner's answer is wrong. In at most two sentences, say what is wrong with the learner's particular answer (the specific mistake or confusion it shows) and what the right idea is. Speak to the learner. No preamble, no restating the question."
    };
    let shown = if gave_up { "(no answer)" } else { given };
    let msgs = [
        Message::system(system),
        Message::user(format!(
            "{}\nLearner's answer: {}\n{notes}",
            describe(item),
            shown
        )),
    ];
    llm.complete_quick(&msgs)
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod answer_dedupe_tests;

#[cfg(test)]
mod semantic_dedupe_tests;

#[cfg(test)]
mod placeholder_blank_tests;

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
mod notes_tests;

// ------------------------------------------------------- unclear and follow-up

/// Write an unclear question again, so it asks for the same thing plainly. The
/// answer stays the same; the topics and repeat tags are kept.
pub fn reword_question(llm: &dyn Llm, item: &ItemDraft) -> Result<ItemDraft, LlmError> {
    let msgs = [
        Message::system(format!(
            "You rewrite a study question the learner found unclear. Keep the same fact and the same answer; make clear exactly what is being asked (say what kind of answer is wanted, remove ambiguity, one idea per question).\n{SCHEMA}\nReply with an array of exactly one element."
        )),
        Message::user(format!("The unclear question:\n{}", describe(item))),
    ];
    let reply = llm.complete(&msgs)?;
    let (mut drafts, _) = parse_candidates(&reply);
    let mut new = drafts
        .drain(..)
        .next()
        .ok_or_else(|| LlmError::BadResponse("the model did not rewrite the question".into()))?;
    // The same fact: keep what the study engine knows about it.
    new.tags = item.tags.clone();
    new.explanation = item.explanation.clone();
    Ok(new)
}

/// Answer a learner's question about an explanation of their wrong answer.
pub fn answer_followup(
    llm: &dyn Llm,
    item: &ItemDraft,
    given: &str,
    explanation: &str,
    question: &str,
) -> Result<String, LlmError> {
    let msgs = [
        Message::system("You are a concise tutor. The learner got a question wrong and was given an explanation; now they are asking about it. Answer their question directly in at most four sentences, using the question's reference answer as the truth. Speak to the learner."),
        Message::user(format!(
            "{}\nLearner's answer: {}\nExplanation they were given: {}\n\nThe learner asks: {}",
            describe(item),
            given,
            explanation,
            question
        )),
    ];
    llm.complete_quick(&msgs)
}

/// Why the learner's answer was right: the idea behind it, in a line or two, so
/// a right answer is understood and not only recalled. `source` is the passage
/// of the notes the question came from, when there is one.
pub fn explain_right(
    llm: &dyn Llm,
    item: &ItemDraft,
    given: &str,
    source: Option<&str>,
) -> Result<String, LlmError> {
    let notes = source.map_or(String::new(), |s| {
        format!("\nThe learner's notes say:\n{s}\n\nBase the explanation on the notes where they cover it.\n")
    });
    let msgs = [
        Message::system("You are a concise tutor. The learner answered correctly. In at most two sentences, say why the answer is right: the idea or reason behind it, so they understand it and do not only recall it. If their wording differed from the reference answer, you may note that it means the same. Speak to the learner. No preamble, no restating the question, and do not just repeat the answer."),
        Message::user(format!(
            "{}\nLearner's answer: {}\n{notes}",
            describe(item),
            given
        )),
    ];
    llm.complete_quick(&msgs)
}
