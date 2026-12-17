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
    // Math compares as a person would type it: `$x^2$`, `x^2`, `x2` and `x²` agree.
    let mut folded = String::new();
    for c in crate::tex::render_plain(s).chars() {
        match c {
            '^' | '_' | '{' | '}' => {}
            c => match crate::tex::fold_for_grading(c) {
                Some(f) => folded.push_str(&f),
                None => folded.push(c),
            },
        }
    }
    let spaced: String = folded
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

/// What the learner gave as an answer, whatever the item kind.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Given {
    Text(String),
    /// One entry per cloze blank, in order.
    Blanks(Vec<String>),
    /// Index of the chosen multiple-choice option.
    Choice(usize),
}

impl Given {
    /// Nothing was entered (the learner gave up).
    pub fn is_blank(&self) -> bool {
        match self {
            Given::Text(t) => t.trim().is_empty(),
            Given::Blanks(b) => b.iter().all(|s| s.trim().is_empty()),
            Given::Choice(_) => false,
        }
    }

    /// The answer in words, for the model and for review history. A
    /// multiple-choice pick is described by its option's text.
    pub fn describe(&self, item: &crate::model::ItemDraft) -> String {
        use crate::model::Kind;
        match self {
            Given::Text(t) => t.clone(),
            Given::Blanks(b) => b.join("; "),
            Given::Choice(i) => match &item.kind {
                Kind::Choice { options } => options
                    .get(*i)
                    .map(|o| o.text.clone())
                    .unwrap_or_else(|| format!("option {}", i + 1)),
                _ => format!("option {}", i + 1),
            },
        }
    }
}

/// Grade a given answer against an item, whatever its kind.
///
/// The answer must have the shape of the item's kind (`Text` for a short answer,
/// `Blanks` for a cloze, `Choice` for multiple choice); the answer field always
/// produces that. A mismatch is a bug in the caller: it is graded `Incorrect`
/// rather than panicking a study session, but fails loudly in development.
pub fn grade_given(item: &crate::model::ItemDraft, given: &Given) -> Verdict {
    use crate::model::Kind;
    if given.is_blank() {
        // Giving up is a miss for every kind, including multiple choice.
        return Verdict::Incorrect;
    }
    match (&item.kind, given) {
        (Kind::Short { answers }, Given::Text(t)) => grade_short(t, answers),
        (Kind::Cloze, Given::Blanks(b)) => grade_cloze(b, &item.cloze_blanks()),
        (Kind::Choice { options }, Given::Choice(i)) => grade_choice(*i, options),
        _ => {
            debug_assert!(
                false,
                "answer shape {given:?} does not match the item's kind"
            );
            Verdict::Incorrect
        }
    }
}

#[cfg(test)]
mod given_tests {
    use super::*;
    use crate::format::parse_deck;

    #[test]
    fn dispatches_on_the_items_kind() {
        let d = parse_deck("Q: a?\nA: yes\n\nC: {{x}} marks\n\nQ: pick\n- [ ] no\n- [x] yes\n")
            .unwrap();
        assert_eq!(
            grade_given(&d.items[0], &Given::Text("Yes".into())),
            Verdict::Correct
        );
        assert_eq!(
            grade_given(&d.items[1], &Given::Blanks(vec!["x".into()])),
            Verdict::Correct
        );
        assert_eq!(
            grade_given(&d.items[2], &Given::Choice(1)),
            Verdict::Correct
        );
    }

    #[test]
    #[cfg(debug_assertions)]
    #[should_panic(expected = "does not match the item")]
    fn a_mismatched_answer_shape_fails_loudly_in_development() {
        let d = parse_deck("Q: pick\n- [ ] no\n- [x] yes\n").unwrap();
        grade_given(&d.items[0], &Given::Text("yes".into()));
    }
}

#[cfg(test)]
mod math_grading_tests {
    use super::*;

    fn acc(xs: &[&str]) -> Vec<String> {
        xs.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn typed_math_matches_however_it_is_written() {
        let expected = acc(&["$x^2$"]);
        for typed in ["x^2", "x²", "x2", "$x^2$", "X^2", "x^{2}"] {
            assert_eq!(grade_short(typed, &expected), Verdict::Correct, "{typed}");
        }
        assert_eq!(
            grade_short("x^3", &expected),
            Verdict::Incorrect,
            "digits must still match exactly"
        );
        assert_eq!(grade_short("x", &expected), Verdict::Incorrect);
    }

    #[test]
    fn fractions_roots_and_greek() {
        assert_eq!(
            grade_short("1/2", &acc(&["$\\frac{1}{2}$"])),
            Verdict::Correct
        );
        assert_eq!(
            grade_short("1/3", &acc(&["$\\frac{1}{2}$"])),
            Verdict::Incorrect
        );
        assert_eq!(
            grade_short("sqrt(x)", &acc(&["$\\sqrt{x}$"])),
            Verdict::Correct
        );
        assert_eq!(grade_short("√x", &acc(&["$\\sqrt{x}$"])), Verdict::Correct);
        assert_eq!(grade_short("pi", &acc(&["$\\pi$"])), Verdict::Correct);
        assert_eq!(grade_short("π", &acc(&["$\\pi$"])), Verdict::Correct);
        assert_eq!(
            grade_short("pi r^2", &acc(&["$\\pi r^2$"])),
            Verdict::Correct
        );
        assert_eq!(grade_short("πr²", &acc(&["$\\pi r^2$"])), Verdict::Correct);
    }

    #[test]
    fn math_inside_prose_and_ordinary_answers_are_unaffected() {
        assert_eq!(
            grade_short("the area is pi r^2", &acc(&["the area is $\\pi r^2$"])),
            Verdict::Correct
        );
        assert_eq!(
            grade_short("Mitochondria", &acc(&["mitochondria"])),
            Verdict::Correct
        );
        assert_eq!(
            grade_short("it costs 5", &acc(&["it costs $5"])),
            Verdict::Correct
        );
        assert_eq!(grade_short("1950", &acc(&["1950"])), Verdict::Correct);
        assert_eq!(grade_short("1951", &acc(&["1950"])), Verdict::Incorrect);
    }

    #[test]
    fn cloze_blanks_can_be_math() {
        assert_eq!(
            grade_cloze(&acc(&["pi"]), &acc(&["$\\pi$"])),
            Verdict::Correct
        );
    }
}

#[cfg(test)]
mod describe_tests {
    use super::*;
    use crate::format::parse_deck;

    fn item(src: &str) -> crate::model::ItemDraft {
        parse_deck(src).unwrap().items.remove(0)
    }

    #[test]
    fn a_choice_is_described_by_its_text() {
        let d = item("Q: Pick\n- [ ] Yeast\n- [x] E. coli\n");
        assert_eq!(Given::Choice(0).describe(&d), "Yeast");
        assert_eq!(Given::Choice(1).describe(&d), "E. coli");
        assert_eq!(
            Given::Choice(9).describe(&d),
            "option 10",
            "out of range falls back safely"
        );
    }

    #[test]
    fn typed_answers_are_described_as_typed() {
        assert_eq!(
            Given::Text("hi".into()).describe(&item("Q: a?\nA: b\n")),
            "hi"
        );
        let cloze = item("C: {{a}} and {{b}}\n");
        assert_eq!(
            Given::Blanks(vec!["a".into(), "b".into()]).describe(&cloze),
            "a; b"
        );
    }
}

#[cfg(test)]
mod give_up_tests {
    use super::*;
    use crate::format::parse_deck;

    #[test]
    fn giving_up_on_multiple_choice_is_a_miss_not_a_crash() {
        let d = parse_deck("Q: pick\n- [ ] a\n- [x] b\n")
            .unwrap()
            .items
            .remove(0);
        assert_eq!(
            grade_given(&d, &Given::Text(String::new())),
            Verdict::Incorrect
        );
    }
}
