//! Categories: the short, broad list of topics a deck's mastery is kept under.
//!
//! A category is a concept name (see [`crate::mastery`]), but the list is closed:
//! the model proposes a handful when a deck is made, every question goes under
//! one of them, and the learner can add, rename, merge and delete them. A deck
//! that has no list yet (one made before categories existed) shows the concepts
//! its questions are tagged with, and the first edit keeps them as its list.

use rusqlite::params;

use crate::llm::{Llm, LlmError, Message};
use crate::mastery::{concepts_of, TAG};
use crate::model::ItemDraft;
use crate::store::{DeckId, Result, Store};

/// The most categories a deck is asked to have.
/// The fewest categories a deck is asked to have.
pub const MIN_CATEGORIES: usize = 10;
pub const MAX_CATEGORIES: usize = 15;
/// A deck with more concepts than this is offered a merge into broader ones.
pub const TOO_MANY: usize = 18;

impl Store {
    /// The deck's categories, in the order they were made. Without a saved list,
    /// the concepts its questions carry, most used first.
    pub fn categories(&self, deck: DeckId) -> Result<Vec<String>> {
        let mut stmt = self
            .conn()
            .prepare("SELECT name FROM categories WHERE deck_id = ?1 ORDER BY position, name")?;
        let saved: Vec<String> = stmt
            .query_map([deck], |r| r.get(0))?
            .collect::<std::result::Result<_, _>>()?;
        if !saved.is_empty() {
            return Ok(saved);
        }
        let mut counts: Vec<(String, usize)> = Vec::new();
        for item in self.items(deck)? {
            for c in concepts_of(&item.draft) {
                match counts.iter_mut().find(|(n, _)| *n == c) {
                    Some((_, n)) => *n += 1,
                    None => counts.push((c, 1)),
                }
            }
        }
        counts.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
        Ok(counts.into_iter().map(|(n, _)| n).collect())
    }

    /// Whether notes were added since the categories were last checked against them.
    pub fn categories_stale(&self, deck: DeckId) -> Result<bool> {
        Ok(self
            .conn()
            .query_row(
                "SELECT categories_stale FROM decks WHERE id = ?1",
                [deck],
                |r| r.get::<_, i64>(0),
            )
            .map(|n| n != 0)
            .unwrap_or(false))
    }

    pub fn set_categories_stale(&self, deck: DeckId, stale: bool) -> Result<()> {
        self.conn().execute(
            "UPDATE decks SET categories_stale = ?1 WHERE id = ?2",
            params![i64::from(stale), deck],
        )?;
        Ok(())
    }

    /// Whether the deck has a saved list (as opposed to the one read off its questions).
    pub fn has_saved_categories(&self, deck: DeckId) -> Result<bool> {
        Ok(self.conn().query_row(
            "SELECT EXISTS(SELECT 1 FROM categories WHERE deck_id = ?1)",
            [deck],
            |r| r.get(0),
        )?)
    }

    /// Keep the list the learner sees as the deck's saved list, so edits to it stick.
    fn save_list(&self, deck: DeckId) -> Result<Vec<String>> {
        let list = self.categories(deck)?;
        if !self.has_saved_categories(deck)? {
            for (i, name) in list.iter().enumerate() {
                self.conn().execute(
                    "INSERT OR IGNORE INTO categories (deck_id, name, position) VALUES (?1, ?2, ?3)",
                    params![deck, name, i as i64],
                )?;
            }
        }
        Ok(list)
    }

    /// Add categories that are not there yet (matched without regard to case).
    /// Returns how many were added.
    pub fn add_categories(&self, deck: DeckId, names: &[String]) -> Result<usize> {
        let mut list = self.save_list(deck)?;
        let mut added = 0;
        for name in names {
            let name = clean_name(name);
            if name.is_empty() || list.iter().any(|c| c.eq_ignore_ascii_case(&name)) {
                continue;
            }
            self.conn().execute(
                "INSERT INTO categories (deck_id, name, position) VALUES (?1, ?2, ?3)",
                params![deck, name, list.len() as i64],
            )?;
            list.push(name);
            added += 1;
        }
        Ok(added)
    }

    /// Rename a category. Naming it after another one merges the two: the
    /// questions go under the other, and mastery is combined by how many
    /// answers each had.
    pub fn rename_category(&mut self, deck: DeckId, old: &str, new: &str) -> Result<()> {
        let new = clean_name(new);
        if new.is_empty() || new == old {
            return Ok(());
        }
        self.save_list(deck)?;
        let target = self
            .categories(deck)?
            .into_iter()
            .find(|c| c.eq_ignore_ascii_case(&new))
            .filter(|c| c != old);
        match target {
            Some(existing) => self.move_questions(deck, old, Some(&existing)),
            None => {
                self.conn().execute(
                    "UPDATE categories SET name = ?1 WHERE deck_id = ?2 AND name = ?3",
                    params![new, deck, old],
                )?;
                self.retag(deck, old, Some(&new))?;
                self.conn().execute(
                    "UPDATE concept_state SET name = ?1 WHERE deck_id = ?2 AND name = ?3",
                    params![new, deck, old],
                )?;
                Ok(())
            }
        }
    }

    /// Delete a category. Its questions go under `into`, or under no category.
    pub fn delete_category(&mut self, deck: DeckId, name: &str, into: Option<&str>) -> Result<()> {
        self.save_list(deck)?;
        self.move_questions(deck, name, into.filter(|i| *i != name))
    }

    fn move_questions(&mut self, deck: DeckId, from: &str, into: Option<&str>) -> Result<()> {
        self.retag(deck, from, into)?;
        if let Some(into) = into {
            self.merge_concept_state(deck, from, into)?;
        } else {
            self.conn().execute(
                "DELETE FROM concept_state WHERE deck_id = ?1 AND name = ?2",
                params![deck, from],
            )?;
        }
        self.conn().execute(
            "DELETE FROM categories WHERE deck_id = ?1 AND name = ?2",
            params![deck, from],
        )?;
        Ok(())
    }

    /// Fold one concept's mastery into another's, weighted by evidence.
    fn merge_concept_state(&self, deck: DeckId, from: &str, into: &str) -> Result<()> {
        let get = |name: &str| -> Result<Option<(f64, i64, i64)>> {
            Ok(self
                .conn()
                .query_row(
                    "SELECT mastery, evidence, updated_at FROM concept_state WHERE deck_id = ?1 AND name = ?2",
                    params![deck, name],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )
                .ok())
        };
        if let Some((m1, n1, t1)) = get(from)? {
            let (m, n, t) = match get(into)? {
                Some((m2, n2, t2)) => {
                    let total = (n1 + n2).max(1) as f64;
                    (
                        (m1 * n1 as f64 + m2 * n2 as f64) / total,
                        n1 + n2,
                        t1.max(t2),
                    )
                }
                None => (m1, n1, t1),
            };
            self.conn().execute(
                "INSERT INTO concept_state (deck_id, name, mastery, evidence, updated_at) VALUES (?1,?2,?3,?4,?5)
                 ON CONFLICT(deck_id, name) DO UPDATE SET mastery = ?3, evidence = ?4, updated_at = ?5",
                params![deck, into, m, n, t],
            )?;
            self.conn().execute(
                "DELETE FROM concept_state WHERE deck_id = ?1 AND name = ?2",
                params![deck, from],
            )?;
        }
        Ok(())
    }

    /// Rewrite the `concept:` tags of the deck's questions: `old` becomes `new`
    /// (or is dropped).
    fn retag(&self, deck: DeckId, old: &str, new: Option<&str>) -> Result<()> {
        let old_tag = format!("{TAG}{old}");
        for item in self.items(deck)? {
            if !item.draft.tags.contains(&old_tag) {
                continue;
            }
            let mut tags: Vec<String> = Vec::new();
            for t in &item.draft.tags {
                let t = if *t == old_tag {
                    match new {
                        Some(n) => format!("{TAG}{n}"),
                        None => continue,
                    }
                } else {
                    t.clone()
                };
                if !tags.contains(&t) {
                    tags.push(t);
                }
            }
            self.conn().execute(
                "UPDATE items SET tags = ?1 WHERE id = ?2",
                params![serde_json::to_string(&tags)?, item.id],
            )?;
        }
        Ok(())
    }

    /// Put a question under one category, replacing the categories it was under.
    pub fn set_item_category(&self, item: crate::store::ItemId, name: &str) -> Result<()> {
        let Some(it) = self.item(item)? else {
            return Ok(());
        };
        let mut tags: Vec<String> = it
            .draft
            .tags
            .into_iter()
            .filter(|t| !t.starts_with(TAG))
            .collect();
        tags.insert(0, format!("{TAG}{name}"));
        self.conn().execute(
            "UPDATE items SET tags = ?1 WHERE id = ?2",
            params![serde_json::to_string(&tags)?, item],
        )?;
        Ok(())
    }

    /// Forget mastery kept under names that are not categories of the deck.
    pub fn drop_unlisted_mastery(&self, deck: DeckId) -> Result<()> {
        let list = self.categories(deck)?;
        let mut stmt = self
            .conn()
            .prepare("SELECT name FROM concept_state WHERE deck_id = ?1")?;
        let names: Vec<String> = stmt
            .query_map([deck], |r| r.get(0))?
            .collect::<std::result::Result<_, _>>()?;
        for n in names.into_iter().filter(|n| !list.contains(n)) {
            self.conn().execute(
                "DELETE FROM concept_state WHERE deck_id = ?1 AND name = ?2",
                params![deck, n],
            )?;
        }
        Ok(())
    }

    /// Apply a merge plan (`(old name, new name)` pairs), such as the model's
    /// proposal for tidying a deck with many narrow topics.
    pub fn apply_merge(&mut self, deck: DeckId, plan: &[(String, String)]) -> Result<()> {
        self.save_list(deck)?;
        for (old, new) in plan {
            if old != new {
                self.add_categories(deck, std::slice::from_ref(new))?;
                self.rename_category(deck, old, new)?;
            }
        }
        Ok(())
    }

    /// How many questions each category has, in the order of `categories`.
    pub fn category_counts(&self, deck: DeckId) -> Result<Vec<(String, usize)>> {
        let list = self.categories(deck)?;
        let mut counts = vec![0usize; list.len()];
        for item in self.items(deck)? {
            for c in concepts_of(&item.draft) {
                if let Some(i) = list.iter().position(|n| *n == c) {
                    counts[i] += 1;
                }
            }
        }
        Ok(list.into_iter().zip(counts).collect())
    }
}

/// A category name tidied: one line, no quotes, at most 40 characters.
fn clean_name(s: &str) -> String {
    let s: String = s
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .trim_matches(|c: char| c == '"' || c == '\'' || c == '.')
        .chars()
        .take(40)
        .collect();
    s.trim().to_string()
}

/// How much of `name` shows up in `text`: the share of the name's words that
/// some word of the text starts the same way as (so "genes" meets "Genetics").
fn similarity_of_text(text: &str, name: &str) -> f64 {
    let words = |s: &str| -> Vec<String> {
        s.to_lowercase()
            .split(|c: char| !c.is_alphanumeric())
            .filter(|w| w.chars().count() > 2)
            .map(|w| w.chars().take(4).collect())
            .collect()
    };
    let (t, n) = (words(text), words(name));
    if n.is_empty() {
        return 0.0;
    }
    n.iter().filter(|w| t.contains(w)).count() as f64 / n.len() as f64
}

/// Put a question under categories from `list`, and nothing else: names are
/// matched without regard to case, and a name that is not on the list is
/// replaced by the listed category the question's text is closest to (the
/// emptiest one when none is close). One category per question.
pub fn file_under(draft: &mut ItemDraft, list: &[String], load: &[usize]) {
    if list.is_empty() {
        return;
    }
    let named: Vec<String> = concepts_of(draft);
    let mut chosen: Option<usize> = named
        .iter()
        .find_map(|n| list.iter().position(|c| c.eq_ignore_ascii_case(n.trim())));
    if chosen.is_none() {
        let text = format!("{} {}", draft.prompt, named.join(" "));
        let best = list
            .iter()
            .enumerate()
            .map(|(i, c)| (i, similarity_of_text(&text, c)))
            .max_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal));
        chosen = match best {
            Some((i, s)) if s > 0.0 => Some(i),
            _ => (0..list.len()).min_by_key(|i| load.get(*i).copied().unwrap_or(0)),
        };
    }
    draft.tags.retain(|t| !t.starts_with(TAG));
    if let Some(i) = chosen {
        draft.tags.insert(0, format!("{TAG}{}", list[i]));
    }
}

/// How many categories a deck of this size is asked to have: a long document
/// (a course description, a textbook) has more to cover than a page of notes.
pub fn range_for(_chunks: usize) -> (usize, usize) {
    (MIN_CATEGORIES, MAX_CATEGORIES)
}

fn excerpts(sample: &[String]) -> String {
    sample
        .iter()
        .enumerate()
        .map(|(i, s)| {
            format!(
                "[{}] {}",
                i + 1,
                s.chars().take(450).collect::<String>().replace('\n', " ")
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Ask the model for broad categories that together cover everything in a
/// deck's notes. `sample` is spread over the whole of them, from start to end,
/// and `chunks` is how many pieces the notes have in all.
pub fn propose_categories(
    llm: &dyn Llm,
    deck_name: &str,
    sample: &[String],
    chunks: usize,
) -> std::result::Result<Vec<String>, LlmError> {
    let (lo, hi) = range_for(chunks);
    let msgs = [
        Message::system(format!(
            "You sort a study deck into broad categories. Reply with ONLY a JSON array of {lo} to {hi} category names, one to four words each. Together they must cover EVERYTHING in the material: the excerpts are spread from the start to the end of it, so every excerpt must fit one category, and none may be left out. Make them broad (each covers many questions) and not overlapping, in the order the material covers them, with no catch-all such as \"Other\". For example [\"Cell structure\",\"Metabolism\",\"Genetics\"]."
        )),
        Message::user(format!(
            "Deck: {deck_name}\n\nThe material has {chunks} parts. Excerpts, in order, spread over all of it:\n{}",
            excerpts(sample)
        )),
    ];
    let reply = llm.complete(&msgs)?;
    let mut names = parse_names(&reply);
    names.truncate(hi);
    Ok(names)
}

/// Ask for categories to add, because notes were added that the existing
/// ones may not cover. Returns only names that are new.
pub fn extend_categories(
    llm: &dyn Llm,
    deck_name: &str,
    sample: &[String],
    chunks: usize,
    existing: &[String],
) -> std::result::Result<Vec<String>, LlmError> {
    let (_, hi) = range_for(chunks);
    let room = hi.saturating_sub(existing.len()).max(2);
    let msgs = [
        Message::system(format!(
            "A study deck has these categories: {}. Some excerpts of its material may fit none of them. Reply with ONLY a JSON array of up to {room} NEW broad category names (one to four words each) for the parts that fit none; use an empty array [] when every excerpt fits an existing category. Never repeat an existing category.",
            existing.join(", ")
        )),
        Message::user(format!(
            "Deck: {deck_name}\n\nThe material has {chunks} parts. Excerpts, in order, spread over all of it:\n{}",
            excerpts(sample)
        )),
    ];
    let reply = llm.complete(&msgs)?;
    Ok(parse_names(&reply)
        .into_iter()
        .filter(|n| !existing.iter().any(|e| e.eq_ignore_ascii_case(n)))
        .take(room)
        .collect())
}

/// Ask the model to group many narrow topics into a few broad categories.
/// Returns `(old name, new name)` for every old name it placed.
pub fn consolidate(
    llm: &dyn Llm,
    deck_name: &str,
    names: &[String],
) -> std::result::Result<Vec<(String, String)>, LlmError> {
    let msgs = [
        Message::system(format!(
            "You merge narrow study topics into broad categories. Reply with ONLY a JSON object whose keys are {} to {} broad category names (one to three words each) and whose values are arrays of the topic names that belong to it. Every topic goes under exactly one category; copy topic names exactly.",
            MIN_CATEGORIES, MAX_CATEGORIES
        )),
        Message::user(format!("Deck: {deck_name}\n\nTopics:\n- {}", names.join("\n- "))),
    ];
    let reply = llm.complete(&msgs)?;
    let plan = parse_plan(&reply, names);
    // A grouping that squashes the deck into a handful of categories (or one) is
    // worse than none: only a plan inside the asked-for range is offered.
    let mut groups: Vec<&String> = plan.iter().map(|(_, n)| n).collect();
    groups.sort();
    groups.dedup();
    let needs = MIN_CATEGORIES.min(names.len().saturating_sub(1));
    Ok(if groups.len() < needs || groups.len() > MAX_CATEGORIES {
        Vec::new()
    } else {
        plan
    })
}

/// Ask the model which category each question belongs under. Questions go to
/// the model in small batches; the answer is one category number each, and a
/// question it cannot place (or a number out of range) comes back as `None`.
pub fn refile(
    llm: &dyn Llm,
    categories: &[String],
    prompts: &[String],
) -> std::result::Result<Vec<Option<usize>>, LlmError> {
    let list: String = categories
        .iter()
        .enumerate()
        .map(|(i, c)| format!("{}. {c}", i + 1))
        .collect::<Vec<_>>()
        .join("\n");
    let mut out = Vec::with_capacity(prompts.len());
    for batch in prompts.chunks(8) {
        let qs: String = batch
            .iter()
            .enumerate()
            .map(|(i, q)| {
                format!(
                    "{}. {}",
                    i + 1,
                    q.chars().take(220).collect::<String>().replace('\n', " ")
                )
            })
            .collect::<Vec<_>>()
            .join("\n");
        let msgs = [
            Message::system(
                "You file study questions under categories. Reply with ONLY a JSON array of category numbers, one per question, in order. Pick the single category each question is most about.",
            ),
            Message::user(format!("Categories:\n{list}\n\nQuestions:\n{qs}")),
        ];
        let reply = llm.complete(&msgs)?;
        let nums: Vec<Option<usize>> = json_slice(&reply, '[', ']')
            .and_then(|j| serde_json::from_str::<Vec<serde_json::Value>>(j).ok())
            .unwrap_or_default()
            .iter()
            .map(|v| {
                v.as_u64()
                    .map(|n| n as usize)
                    .filter(|n| (1..=categories.len()).contains(n))
                    .map(|n| n - 1)
            })
            .collect();
        for i in 0..batch.len() {
            out.push(nums.get(i).copied().flatten());
        }
    }
    Ok(out)
}

fn json_slice(reply: &str, open: char, close: char) -> Option<&str> {
    let a = reply.find(open)?;
    let b = reply.rfind(close)?;
    (b > a).then(|| &reply[a..=b])
}

/// Category names from a model's reply: a JSON array of strings.
pub fn parse_names(reply: &str) -> Vec<String> {
    let Some(json) = json_slice(reply, '[', ']') else {
        return Vec::new();
    };
    let Ok(all) = serde_json::from_str::<Vec<String>>(json) else {
        return Vec::new();
    };
    let mut out: Vec<String> = Vec::new();
    for n in all {
        let n = clean_name(&n);
        if !n.is_empty() && !out.iter().any(|o| o.eq_ignore_ascii_case(&n)) {
            out.push(n);
        }
        if out.len() == MAX_CATEGORIES {
            break;
        }
    }
    out
}

/// A merge plan from a model's reply, keeping only topics that were asked about.
pub fn parse_plan(reply: &str, names: &[String]) -> Vec<(String, String)> {
    let Some(json) = json_slice(reply, '{', '}') else {
        return Vec::new();
    };
    let Ok(map) = serde_json::from_str::<std::collections::BTreeMap<String, Vec<String>>>(json)
    else {
        return Vec::new();
    };
    let mut plan: Vec<(String, String)> = Vec::new();
    for (category, members) in map {
        let category = clean_name(&category);
        if category.is_empty() {
            continue;
        }
        for m in members {
            if let Some(old) = names.iter().find(|n| n.eq_ignore_ascii_case(m.trim())) {
                if !plan.iter().any(|(o, _)| o == old) {
                    plan.push((old.clone(), category.clone()));
                }
            }
        }
    }
    plan
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::format::parse_deck;
    use crate::llm::FakeLlm;

    fn deck_with(s: &mut Store, tags: &[(&str, &str)]) -> DeckId {
        let d = s.import_deck(&Default::default()).unwrap();
        for (q, c) in tags {
            let draft = parse_deck(&format!("Q: {q}?\nA: a\nTags: {TAG}{c}\n"))
                .unwrap()
                .items
                .remove(0);
            s.add_item(d, &draft, crate::store::Source::Ai).unwrap();
        }
        d
    }

    #[test]
    fn an_old_deck_shows_its_concepts_and_edits_keep_them() {
        let mut s = Store::open_in_memory().unwrap();
        let d = deck_with(&mut s, &[("a", "Volts"), ("b", "Volts"), ("c", "Amps")]);
        assert_eq!(s.categories(d).unwrap(), ["Volts", "Amps"]);
        assert!(!s.has_saved_categories(d).unwrap());
        s.add_categories(d, &["Power".into(), "volts".into()])
            .unwrap();
        assert_eq!(s.categories(d).unwrap(), ["Volts", "Amps", "Power"]);
        assert!(s.has_saved_categories(d).unwrap());
    }

    #[test]
    fn renaming_to_an_existing_name_merges_questions_and_mastery() {
        let mut s = Store::open_in_memory().unwrap();
        let d = deck_with(&mut s, &[("a", "Volts"), ("c", "Amps")]);
        let now = chrono::Utc::now();
        let sig = crate::policy::Signals::default();
        let items = s.items(d).unwrap();
        s.apply_to_mastery(d, &items[0].draft, true, false, &sig, now)
            .unwrap();
        s.apply_to_mastery(d, &items[1].draft, true, false, &sig, now)
            .unwrap();
        s.rename_category(d, "Volts", "amps").unwrap();
        assert_eq!(s.categories(d).unwrap(), ["Amps"]);
        let tags: Vec<_> = s
            .items(d)
            .unwrap()
            .iter()
            .flat_map(|i| concepts_of(&i.draft))
            .collect();
        assert_eq!(tags, ["Amps", "Amps"]);
        let m = s.mastery(d, now).unwrap();
        assert_eq!(m.len(), 1);
        assert_eq!(m[0].evidence, 2);
    }

    #[test]
    fn a_plain_rename_moves_questions_and_mastery_with_it() {
        let mut s = Store::open_in_memory().unwrap();
        let d = deck_with(&mut s, &[("a", "Volts")]);
        let item = s.items(d).unwrap().remove(0);
        let now = chrono::Utc::now();
        s.apply_to_mastery(d, &item.draft, true, false, &Default::default(), now)
            .unwrap();
        s.rename_category(d, "Volts", "Voltage").unwrap();
        assert_eq!(s.categories(d).unwrap(), ["Voltage"]);
        let m = s.mastery(d, now).unwrap();
        assert_eq!(m[0].name, "Voltage");
        assert!(m[0].mastery > 0.0);
    }

    #[test]
    fn deleting_moves_questions_elsewhere_or_leaves_them_uncategorised() {
        let mut s = Store::open_in_memory().unwrap();
        let d = deck_with(&mut s, &[("a", "Volts"), ("b", "Amps"), ("c", "Power")]);
        s.delete_category(d, "Volts", Some("Amps")).unwrap();
        s.delete_category(d, "Power", None).unwrap();
        assert_eq!(s.categories(d).unwrap(), ["Amps"]);
        let counts = s.category_counts(d).unwrap();
        assert_eq!(counts, [("Amps".to_string(), 2)]);
        assert_eq!(s.items(d).unwrap().len(), 3, "no question is deleted");
    }

    #[test]
    fn questions_are_filed_under_the_closed_list_only() {
        let list = vec!["Cell structure".to_string(), "Genetics".to_string()];
        let mut q =
            parse_deck("Q: Which gene codes for insulin?\nA: INS\nTags: concept:Hormones\n")
                .unwrap()
                .items
                .remove(0);
        file_under(&mut q, &list, &[0, 0]);
        let got = concepts_of(&q);
        assert_eq!(got.len(), 1);
        assert!(list.contains(&got[0]), "{got:?}");
        let mut named = parse_deck("Q: x?\nA: y\nTags: concept:genetics\n")
            .unwrap()
            .items
            .remove(0);
        file_under(&mut named, &list, &[0, 0]);
        assert_eq!(concepts_of(&named), ["Genetics"], "matched without case");
        let mut vague = parse_deck("Q: zzz?\nA: y\n").unwrap().items.remove(0);
        file_under(&mut vague, &list, &[5, 1]);
        assert_eq!(concepts_of(&vague), ["Genetics"], "the emptiest one");
    }

    #[test]
    fn replies_are_read_into_names_and_a_merge_plan() {
        assert_eq!(
            parse_names("Sure: [\"Cells\", \"cells\", \" Genetics \"]"),
            ["Cells", "Genetics"]
        );
        let names = vec![
            "Volts".to_string(),
            "Amps".to_string(),
            "Ohm's law".to_string(),
        ];
        let plan = parse_plan(
            r#"{"Electricity basics": ["Volts", "amps"], "Laws": ["Ohm's law", "Made up"]}"#,
            &names,
        );
        assert_eq!(
            plan,
            [
                ("Volts".into(), "Electricity basics".into()),
                ("Amps".into(), "Electricity basics".into()),
                ("Ohm's law".into(), "Laws".into())
            ]
        );
        let llm = FakeLlm::ok([r#"["A","B"]"#]);
        assert_eq!(
            propose_categories(&llm, "D", &["x".into()], 3).unwrap(),
            ["A", "B"]
        );
    }
}

#[cfg(test)]
mod coverage_tests {
    use super::*;
    use crate::llm::FakeLlm;

    #[test]
    fn every_deck_is_asked_for_ten_to_fifteen_categories() {
        assert_eq!(range_for(5), (10, 15));
        assert_eq!(range_for(500), (10, 15));
    }

    #[test]
    fn the_model_is_asked_to_cover_everything_and_shown_the_whole_span() {
        let llm = FakeLlm::ok([r#"["A","B"]"#]);
        let sample = vec!["start".to_string(), "middle".to_string(), "end".to_string()];
        propose_categories(&llm, "Big", &sample, 300).unwrap();
        let seen = llm.seen.lock().unwrap();
        assert!(
            seen[0][0].content.contains("10 to 15"),
            "{}",
            seen[0][0].content
        );
        assert!(seen[0][0].content.contains("EVERYTHING"));
        let user = &seen[0][1].content;
        assert!(user.contains("300 parts") && user.contains("start") && user.contains("end"));
    }

    #[test]
    fn extending_returns_only_new_names_and_adding_notes_marks_the_deck_stale() {
        let llm = FakeLlm::ok([r#"["Cells","Genetics"]"#]);
        let existing = vec!["Cells".to_string()];
        let new = extend_categories(&llm, "D", &["x".into()], 10, &existing).unwrap();
        assert_eq!(new, ["Genetics"]);

        let mut s = Store::open_in_memory().unwrap();
        let d = s.import_deck(&Default::default()).unwrap();
        s.add_note(d, "a.md", "x", &["one".into()]).unwrap();
        assert!(
            !s.categories_stale(d).unwrap(),
            "no categories yet, nothing to check"
        );
        s.add_categories(d, &["Cells".into(), "Genes".into()])
            .unwrap();
        s.add_note(d, "b.md", "y", &["two".into()]).unwrap();
        assert!(s.categories_stale(d).unwrap());
        s.set_categories_stale(d, false).unwrap();
        assert!(!s.categories_stale(d).unwrap());
    }
}
