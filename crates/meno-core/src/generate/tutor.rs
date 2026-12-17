//! The model as a tutor: judging a typed answer, explaining it, rewording an
//! unclear question and answering a follow-up. Each is one short call; none
//! touches the database.

use super::{describe, parse_candidates, SCHEMA};
use crate::grade::Verdict;
use crate::llm::{Llm, LlmError, Message};
use crate::model::ItemDraft;

/// How the judge decides. Small models are lenient with a vague answer unless
/// told plainly what counts as one, so the rejections come with examples.
const JUDGE_RULES: &str = "You grade a learner's answer against a reference answer. Be fair: the learner is judged on whether they know the fact, not on wording. Accept it when it means the same as the reference: different wording, a synonym, an abbreviation, a symbol or formula, a number written another way, a description that clearly identifies exactly the same thing (for example 'the powerhouse of the cell' for mitochondria), or the right answer with extra correct detail. Ignore minor typos and spelling. Do not reject an answer that states the same fact in other words, a different unit or form, or a different but equally correct level of detail. Reject it when it is too vague or generic to show the learner knows the answer (for example 'a gas' for oxygen, 'something legal', 'it depends', 'a change'), when it only names a category or says it is important, when it gives only part of what the reference asks for (for example 'red' for 'red and blue'), or when it names or describes something else. First write one line starting KEY: the essential fact of the reference answer, in a few words. Then, on a new line, write VERDICT: CORRECT if the learner's answer states that fact, in any wording, or VERDICT: INCORRECT if it does not.";

/// How every tutor reply is written: analytical, not warm, in the formatting
/// the screen can show. Small models drift into praise unless told not to.
const TUTOR_STYLE: &str = " Be analytical and neutral: state facts and reasons, with no praise, no cheering and no phrases like \"you are absolutely right\". Do not praise, reassure or congratulate; the mark is already decided. Write mathematics as TeX between dollar signs ($x^2$, $\\frac{a}{b}$, $H_2O$) and everything else in plain words. The only formatting allowed is **bold** for one key term, *italic* and `code`.";

fn tutor(rules: &str) -> Message {
    Message::system(format!("{rules}{TUTOR_STYLE}"))
}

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

/// Why the learner's answer was wrong, written for that answer. `source` is
/// the passage of the learner's notes the question came from, when there is
/// one, so the explanation agrees with what they are studying.
///
/// Whether the answer was right is not decided here: the judge decides the
/// mark (`judge_answer`), and this only explains a mark that is already wrong.
/// An empty answer gets the right answer and the idea behind it.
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
    let system = if gave_up {
        "You are a concise tutor. The learner gave no answer. In at most two sentences, give the right answer and the idea behind it. Speak to the learner. No preamble, no restating the question."
    } else {
        "You are a concise tutor. The learner's answer is wrong. In at most two sentences, say what is wrong with the learner's particular answer (the specific mistake or confusion it shows) and what the right idea is. If the answer in fact states the same fact as the reference, do not invent a mistake: say that it matches the reference in substance and name only the real difference in wording or precision. Speak to the learner. No preamble, no restating the question."
    };
    let shown = if gave_up { "(no answer)" } else { given };
    let msgs = [
        tutor(system),
        Message::user(format!(
            "{}\nLearner's answer: {}\n{notes}",
            describe(item),
            shown
        )),
    ];
    llm.complete_quick(&msgs)
}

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
        tutor("You are a concise tutor. The learner got a question wrong and was given an explanation; now they are asking about it. Answer their question directly in at most four sentences, using the question's reference answer as the truth. Speak to the learner."),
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
        tutor("You are a concise tutor. The learner answered correctly. In at most two sentences, say why the answer is right: the idea or reason behind it, so they understand it and do not only recall it. If their wording differed from the reference answer, you may note that it means the same. Speak to the learner. No preamble, no restating the question, and do not just repeat the answer."),
        Message::user(format!(
            "{}\nLearner's answer: {}\n{notes}",
            describe(item),
            given
        )),
    ];
    llm.complete_quick(&msgs)
}
