//! Grading typed answers: normalised exact match, then typo-tolerant fuzzy
//! match. Anything unclear is `Ambiguous` so the caller can ask the LLM judge
//! (or the user) instead of guessing.

use crate::model::Choice;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    Correct,
    Incorrect,
    /// Could be right (extra words, partial overlap); needs a second opinion.
    Ambiguous,
}

/// Lowercase, strip punctuation and leading articles, collapse whitespace.
pub fn normalise(s: &str) -> String {
    let spaced: String = s
        .chars()
        .map(|c| {
            if c.is_alphanumeric() {
                c.to_lowercase().next().unwrap_or(c)
            } else {
                ' '
            }
        })
        .collect();
    let mut words: Vec<&str> = spaced.split_whitespace().collect();
    if words.len() > 1 && matches!(words[0], "the" | "a" | "an") {
        words.remove(0);
    }
    words.join(" ")
}

fn levenshtein(a: &[char], b: &[char]) -> usize {
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.iter().enumerate() {
        let mut cur = vec![i + 1];
        for (j, cb) in b.iter().enumerate() {
            let cost = usize::from(ca != cb);
            cur.push((prev[j] + cost).min(prev[j + 1] + 1).min(cur[j] + 1));
        }
        prev = cur;
    }
    prev[b.len()]
}

fn grade_one(given: &str, accepted: &str) -> Verdict {
    let (g, a) = (normalise(given), normalise(accepted));
    if g.is_empty() || a.is_empty() {
        return Verdict::Incorrect;
    }
    if g == a {
        return Verdict::Correct;
    }
    // Numbers must match exactly: "1950" vs "1951" is a different answer, not a typo.
    if g.chars().any(|c| c.is_ascii_digit()) || a.chars().any(|c| c.is_ascii_digit()) {
        return Verdict::Incorrect;
    }
    let (gc, ac): (Vec<char>, Vec<char>) = (g.chars().collect(), a.chars().collect());
    let dist = levenshtein(&gc, &ac);
    let longest = gc.len().max(ac.len());
    let allowed = match longest {
        0..=3 => 0,
        4..=8 => 1,
        _ => 2,
    };
    if dist <= allowed {
        return Verdict::Correct;
    }
    let (gt, at): (Vec<&str>, Vec<&str>) = (g.split(' ').collect(), a.split(' ').collect());
    let contained = |small: &[&str], big: &[&str]| small.iter().all(|w| big.contains(w));
    if contained(&at, &gt) || contained(&gt, &at) {
        return Verdict::Ambiguous;
    }
    if 1.0 - dist as f64 / longest as f64 >= 0.7 {
        return Verdict::Ambiguous;
    }
    Verdict::Incorrect
}

fn better(a: Verdict, b: Verdict) -> Verdict {
    use Verdict::*;
    match (a, b) {
        (Correct, _) | (_, Correct) => Correct,
        (Ambiguous, _) | (_, Ambiguous) => Ambiguous,
        _ => Incorrect,
    }
}

/// Grade a short answer against all accepted answers; the best verdict wins.
pub fn grade_short(given: &str, accepted: &[String]) -> Verdict {
    accepted
        .iter()
        .map(|a| grade_one(given, a))
        .fold(Verdict::Incorrect, better)
}

/// Grade a cloze: one given answer per blank, in order. All must be right.
pub fn grade_cloze(given: &[String], blanks: &[String]) -> Verdict {
    if given.len() != blanks.len() {
        return Verdict::Incorrect;
    }
    let mut result = Verdict::Correct;
    for (g, b) in given.iter().zip(blanks) {
        match grade_one(g, b) {
            Verdict::Incorrect => return Verdict::Incorrect,
            Verdict::Ambiguous => result = Verdict::Ambiguous,
            Verdict::Correct => {}
        }
    }
    result
}

/// Grade a multiple-choice selection by option index.
pub fn grade_choice(selected: usize, options: &[Choice]) -> Verdict {
    match options.get(selected) {
        Some(c) if c.correct => Verdict::Correct,
        _ => Verdict::Incorrect,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Verdict::*;

    fn acc(xs: &[&str]) -> Vec<String> {
        xs.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn normalisation_ignores_case_punctuation_and_articles() {
        assert_eq!(
            grade_short("  The Mitochondria!! ", &acc(&["mitochondria"])),
            Correct
        );
    }

    #[test]
    fn tolerates_small_typos_in_longer_words_only() {
        assert_eq!(
            grade_short("mitochondira", &acc(&["mitochondria"])),
            Correct
        );
        assert_eq!(grade_short("cat", &acc(&["cut"])), Incorrect);
        assert_eq!(grade_short("nucleas", &acc(&["nucleus"])), Correct);
    }

    #[test]
    fn numbers_must_match_exactly() {
        assert_eq!(grade_short("1951", &acc(&["1950"])), Incorrect);
        assert_eq!(grade_short("1950", &acc(&["1950"])), Correct);
    }

    #[test]
    fn extra_words_are_ambiguous_not_wrong() {
        assert_eq!(
            grade_short("the mitochondria of the cell", &acc(&["mitochondria"])),
            Ambiguous
        );
    }

    #[test]
    fn unrelated_is_incorrect_and_empty_is_incorrect() {
        assert_eq!(grade_short("ribosome", &acc(&["mitochondria"])), Incorrect);
        assert_eq!(grade_short("", &acc(&["x"])), Incorrect);
    }

    #[test]
    fn any_accepted_answer_counts() {
        assert_eq!(
            grade_short("mitochondrion", &acc(&["mitochondria", "mitochondrion"])),
            Correct
        );
    }

    #[test]
    fn cloze_needs_every_blank() {
        let blanks = acc(&["polar", "bent"]);
        assert_eq!(grade_cloze(&acc(&["polar", "bent"]), &blanks), Correct);
        assert_eq!(grade_cloze(&acc(&["polar", "linear"]), &blanks), Incorrect);
        assert_eq!(grade_cloze(&acc(&["polar"]), &blanks), Incorrect);
    }

    #[test]
    fn choice_by_index() {
        let opts = vec![
            Choice {
                text: "a".into(),
                correct: false,
            },
            Choice {
                text: "b".into(),
                correct: true,
            },
        ];
        assert_eq!(grade_choice(1, &opts), Correct);
        assert_eq!(grade_choice(0, &opts), Incorrect);
        assert_eq!(grade_choice(9, &opts), Incorrect);
    }
}
