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
    assert_eq!(items[0].explanation, None, "a stored why is no longer kept");
    assert!(items[0].tags.is_empty(), "a model's own tags are ignored");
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

// ------------------------------------------------ replies that are not valid JSON

const GOOD_A: &str = r#"{"type":"short","question":"Capital of France?","answers":["Paris"]}"#;
const GOOD_B: &str = r#"{"type":"cloze","text":"The {{sun}} is a star."}"#;

#[test]
fn one_missing_comma_costs_one_question_not_the_batch() {
    // The middle object has no comma between "answers" and "tags".
    let reply = format!(
        r#"[{GOOD_A}, {{"type":"short","question":"Q?","answers":["a"] "tags":["t"]}}, {GOOD_B}]"#
    );
    let (items, skipped) = parse_candidates(&reply);
    assert_eq!(items.len(), 2, "{items:?}");
    assert_eq!(skipped, 1, "the broken one is counted");
}

#[test]
fn a_stray_closing_brace_after_the_array_is_ignored() {
    let reply = format!("[{GOOD_A},{GOOD_B}]}}");
    let (items, skipped) = parse_candidates(&reply);
    assert_eq!((items.len(), skipped), (2, 0));
}

#[test]
fn a_reply_cut_off_by_the_token_limit_keeps_the_questions_that_finished() {
    let reply = format!(r#"[{GOOD_A},{GOOD_B},{{"type":"short","question":"Half a quest"#);
    let (items, skipped) = parse_candidates(&reply);
    assert_eq!(items.len(), 2);
    assert_eq!(skipped, 0, "an unfinished object is not an object at all");
}

#[test]
fn braces_and_quotes_inside_text_do_not_confuse_the_scan() {
    let tricky =
        r#"{"type":"cloze","text":"A set is written {{braces}} and a \"quote\" here: } {"}"#;
    let reply = format!("[{tricky},{GOOD_A}, oops]");
    let (items, _) = parse_candidates(&reply);
    assert_eq!(items.len(), 2, "{items:?}");
}

#[test]
fn a_wrapper_object_around_the_array_still_works() {
    let reply = format!(r#"{{"questions":[{GOOD_A},{GOOD_B}]}}"#);
    assert_eq!(parse_candidates(&reply).0.len(), 2);
    let broken = format!(r#"{{"questions":[{GOOD_A},{GOOD_B},]}}"#);
    assert_eq!(parse_candidates(&broken).0.len(), 2, "a trailing comma too");
}

#[test]
fn text_with_no_array_yields_nothing() {
    assert_eq!(parse_candidates("I cannot do that."), (vec![], 0));
    assert_eq!(parse_candidates("["), (vec![], 0));
}
