//! Reading a model's reply into question drafts. A reply is meant to be one
//! JSON array, but small models slip (a `[` where a `{` belongs, an options
//! list never closed, an object closed before its last keys), so the reply is
//! read entry by entry and mended where it can be. The one thing callers need
//! is [`parse_candidates`].

use serde::Deserialize;

use crate::grade::normalise;
use crate::model::{Choice, ItemDraft, Kind};

/// The slice of `s` from the first `open` to the last `close`, which skips
/// prose and code fences around a JSON payload.
pub(super) fn extract(s: &str, open: char, close: char) -> Option<&str> {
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

/// Where a scan of JSON text stands: inside a string or not. One scan state for
/// every function here that walks a reply character by character.
#[derive(Default)]
struct Strings {
    open: bool,
    escaped: bool,
}

impl Strings {
    /// Take the next character; true when it belongs to a string, the quotes
    /// that open and close it included.
    fn take(&mut self, c: char) -> bool {
        if self.open {
            match c {
                _ if self.escaped => self.escaped = false,
                '\\' => self.escaped = true,
                '"' => self.open = false,
                _ => {}
            }
            true
        } else if c == '"' {
            self.open = true;
            true
        } else {
            false
        }
    }
}

/// The `{...}` objects of `text`, found by matching braces outside strings.
/// Used when a reply is not valid JSON as a whole (a missing comma, a stray
/// brace, a reply cut off by the token limit): an object that is itself
/// well-formed can still be read. Stray closing braces are ignored, and an
/// object that never closes is dropped.
fn objects(text: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let (mut depth, mut start) = (0usize, 0usize);
    let mut strings = Strings::default();
    for (i, c) in text.char_indices() {
        // A quote outside an object is prose, not the start of a string.
        if depth > 0 && strings.take(c) {
            continue;
        }
        match c {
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
    let mut strings = Strings::default();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        i += 1;
        if strings.take(c) {
            out.push(c);
            continue;
        }
        match c {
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
    let (mut depth, mut strings) = (0i32, Strings::default());
    for c in text.chars() {
        if strings.take(c) {
            continue;
        }
        match c {
            '{' | '[' => depth += 1,
            '}' | ']' => depth -= 1,
            _ => {}
        }
    }
    strings.open || depth > 0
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
pub(super) fn parse_candidates(reply: &str) -> (Vec<ItemDraft>, usize) {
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
