use super::*;
use crate::grade::Verdict;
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

#[test]
fn topics_and_repeat_choice_come_from_what_the_model_writes() {
    let reply = r#"[
        {"type":"short","question":"Capital of France?","answers":["Paris"],"rote":true,"concepts":["Geography"]},
        {"type":"short","question":"Why did Rome fall?","answers":["Many causes"],"rote":false,"concepts":["Rome","Economy","Extra"]},
        {"type":"short","question":"Plain?","answers":["yes"]}
    ]"#;
    let (items, skipped) = parse_candidates(reply);
    assert_eq!(skipped, 0);
    assert_eq!(items[0].tags, vec!["concept:Geography", crate::meta::EXACT]);
    assert_eq!(
        items[1].tags,
        vec!["concept:Rome", "concept:Economy", crate::meta::REWORD],
        "at most two topics"
    );
    assert!(
        items[2].tags.is_empty(),
        "a reply without them is still fine"
    );
}

#[test]
fn the_prompt_names_the_deck_topics_and_the_one_to_focus_on() {
    let mut c = cfg();
    c.concepts = vec!["Cells".into(), "Energy".into()];
    c.focus = Some("Energy".into());
    let req = GenRequest {
        deck_name: "D",
        existing: &[],
        misses: &[],
        count: 2,
        notes: &[],
    };
    let p = generation_prompt(&req, &c, 2)[1].content.clone();
    assert!(p.contains("Cells, Energy"), "{p}");
    assert!(p.contains("knows the topic \"Energy\" least"), "{p}");
}

#[test]
fn a_miss_asks_for_the_same_fact_in_a_different_way() {
    let miss = short("Which organelle makes ATP?", "Mitochondria");
    let req = GenRequest {
        deck_name: "D",
        existing: &[],
        misses: &[miss],
        count: 1,
        notes: &[],
    };
    let p = generation_prompt(&req, &cfg(), 1)[1].content.clone();
    assert!(
        p.contains("test the SAME fact or idea as one of them")
            && p.contains("in a very different way"),
        "{p}"
    );
}

#[test]
fn an_unclear_question_is_reworded_keeping_its_tags() {
    let mut old = short("Which one?", "Paris");
    old.tags = vec!["concept:Geography".into()];
    let llm = FakeLlm::ok([
        r#"[{"type":"short","question":"Which city is the capital of France?","answers":["Paris"]}]"#,
    ]);
    let new = reword_question(&llm, &old).unwrap();
    assert_eq!(new.prompt, "Which city is the capital of France?");
    assert_eq!(new.tags, old.tags);
    let none = FakeLlm::ok(["not json"]);
    assert!(reword_question(&none, &old).is_err());
}

// ---- small models: slips in the JSON, vague answers, the explainer's wording

#[test]
fn json_slips_small_models_make_are_mended_not_thrown_away() {
    // A "[" where the "{" belongs; an options array never closed; an object
    // closed before its last keys; and one that is fine.
    let reply = r#"[
  ["type":"short","question":"Where does glycolysis happen?","answers":["cytoplasm"],"rote":true,"concepts":["Glycolysis"]},
  {"type":"choice","question":"Which buffers blood?","options":[{"text":"Carbonic acid and bicarbonate","correct":true},{"text":"HCl","correct":false},"concepts":["Buffers"],"rote":false},
  {"type":"cloze","text":"The mole is about 6.02 times 10 to the {{23}} particles."},"concepts":["Mole"],"rote":true},
  {"type":"short","question":"What is the pH of pure water?","answers":["7"]}
]"#;
    let (items, skipped) = parse_candidates(reply);
    assert_eq!((items.len(), skipped), (4, 0), "{items:?}");
    assert_eq!(items[0].prompt, "Where does glycolysis happen?");
    let Kind::Choice { options } = &items[1].kind else {
        panic!("{:?}", items[1])
    };
    assert_eq!(options.len(), 2);
    assert!(
        items[1].tags.iter().any(|t| t.ends_with("Buffers")),
        "the keys after the options are kept"
    );
    assert!(items[2].tags.iter().any(|t| t.ends_with("Mole")));
}

#[test]
fn an_entry_cut_off_by_the_token_limit_is_still_dropped_when_others_are_mended() {
    let reply = r#"[
  ["type":"short","question":"One?","answers":["a"]},
  {"type":"short","question":"Two?","answers":["b"]},
  {"type":"short","question":"Three?","ans"#;
    let (items, skipped) = parse_candidates(reply);
    assert_eq!(items.len(), 2);
    assert_eq!(skipped, 0, "a cut-off entry is not counted");
}

#[test]
fn the_judge_is_told_to_reject_vague_and_partial_answers() {
    let llm = FakeLlm::ok(["INCORRECT"]);
    let it = short("What gas is released?", "Oxygen");
    assert_eq!(
        judge_answer(&llm, &it, "a gas").unwrap(),
        Verdict::Incorrect
    );
    let system = llm.seen.lock().unwrap()[0][0].content.clone();
    assert!(
        system.contains("too vague") && system.contains("only part"),
        "{system}"
    );
}

#[test]
fn the_explainer_only_explains_it_is_told_the_answer_is_wrong_and_never_judges() {
    let it = short("What gas is released?", "Oxygen");
    let llm = FakeLlm::ok(["That is carbon dioxide; oxygen is released."]);
    let reply = explain_wrong(&llm, &it, "carbon dioxide", None).unwrap();
    assert_eq!(reply, "That is carbon dioxide; oxygen is released.");
    let seen = llm.seen.lock().unwrap();
    assert_eq!(seen.len(), 1, "one call: the mark was decided by the judge");
    assert!(seen[0][0].content.contains("answer is wrong"));
}

#[test]
fn no_answer_at_all_gets_the_right_answer_explained() {
    let it = short("What gas is released?", "Oxygen");
    let llm = FakeLlm::ok(["Oxygen, released when water is split."]);
    explain_wrong(&llm, &it, "  ", None).unwrap();
    let seen = llm.seen.lock().unwrap();
    assert_eq!(seen.len(), 1);
    assert!(seen[0][0].content.contains("gave no answer"));
}

#[test]
fn a_miss_keeps_the_new_questions_on_the_missed_fact() {
    let missed = vec![short("Why is water polar?", "bent shape")];
    let notes = ["Water is bent, so it is polar. Ice floats.".to_string()];
    let with = |misses: &[ItemDraft]| {
        let req = GenRequest {
            deck_name: "Chem",
            existing: &[],
            misses,
            count: 3,
            notes: &notes,
        };
        generation_prompt(&req, &cfg(), 3)[1].content.clone()
    };
    let after_miss = with(&missed);
    assert!(
        after_miss.contains("Stay with the facts the learner missed"),
        "{after_miss}"
    );
    assert!(
        !after_miss.contains("Cover different parts"),
        "{after_miss}"
    );
    assert!(!after_miss.contains("lean toward"), "{after_miss}");
    let plain = with(&[]);
    assert!(plain.contains("Cover different parts") && plain.contains("lean toward"));
}

#[test]
fn the_judge_reads_the_verdict_after_its_one_sentence_of_reasoning() {
    let it = short("What gas is released?", "Oxygen");
    let said = |reply: &'static str| judge_answer(&FakeLlm::ok([reply]), &it, "O2").unwrap();
    // The sentence may use either word; the verdict line decides.
    assert_eq!(
        said("It names O2, which is not incorrect: it is oxygen.\nVERDICT: CORRECT"),
        Verdict::Correct
    );
    assert_eq!(
        said("It says only 'a gas', which is not the key fact (correct would be oxygen).\nVERDICT: INCORRECT"),
        Verdict::Incorrect
    );
    // A model that still answers with the bare word is understood.
    assert_eq!(said("CORRECT"), Verdict::Correct);
    assert_eq!(said("Verdict: correct."), Verdict::Correct);
}

#[test]
fn a_missed_question_is_not_a_duplicate_a_new_question_about_it_may_be_called() {
    let missed = vec![short("Where does glycolysis happen?", "In the cytoplasm")];
    let gen = r#"[{"type":"short","question":"Which part of the cell hosts the first step of breaking down glucose?","answers":["The cytoplasm"]}]"#;
    let llm = FakeLlm::ok([gen, GOOD]);
    let req = GenRequest {
        deck_name: "Bio",
        existing: &missed,
        misses: &missed,
        count: 1,
        notes: &[],
    };
    let r = generate(&llm, &req, &cfg()).unwrap();
    assert_eq!(r.accepted.len(), 1);
    let seen = llm.seen.lock().unwrap();
    // Not listed as an existing question to avoid, neither to the writer nor the verifier...
    assert!(
        seen[0][1].content.contains("(none yet)"),
        "{}",
        seen[0][1].content
    );
    assert!(
        seen[1][1].content.contains("Existing questions:\n(none)"),
        "{}",
        seen[1][1].content
    );
    // ...but still shown, as the thing to write about.
    assert!(seen[0][1].content.contains("Where does glycolysis happen?"));
}

#[test]
fn other_existing_questions_are_still_kept_out_beside_a_missed_one() {
    let missed = vec![short("Where does glycolysis happen?", "In the cytoplasm")];
    let existing = vec![missed[0].clone(), short("What makes ATP?", "Mitochondria")];
    let llm = FakeLlm::ok(["[]"]);
    let req = GenRequest {
        deck_name: "Bio",
        existing: &existing,
        misses: &missed,
        count: 1,
        notes: &[],
    };
    generate(&llm, &req, &cfg()).unwrap();
    let p = llm.seen.lock().unwrap()[0][1].content.clone();
    let listed = p.split("The learner just got these wrong").next().unwrap();
    assert!(listed.contains("What makes ATP?"), "{p}");
    assert!(!listed.contains("glycolysis"), "{p}");
}

#[test]
fn explainers_are_told_to_be_neutral_and_not_to_invent_mistakes() {
    let it = short("What gas is released?", "Oxygen");
    let llm = FakeLlm::ok(["Fine.", "Fine."]);
    explain_wrong(&llm, &it, "O2", None).unwrap();
    explain_right(&llm, &it, "Oxygen", None).unwrap();
    let seen = llm.seen.lock().unwrap();
    for s in seen.iter() {
        assert!(s[0].content.contains("no praise"));
        assert!(s[0].content.contains("**bold**"));
    }
    assert!(seen[0][0].content.contains("do not invent a mistake"));
}

#[test]
fn true_false_questions_are_turned_away_before_the_verifier() {
    let tf = r#"[{"type":"short","question":"Is water wet?","answers":["True"]},
        {"type":"choice","question":"Light is faster than sound?","options":[{"text":"True","correct":true},{"text":"False","correct":false}]},
        {"type":"cloze","text":"Light is faster than sound: {{yes}}."}]"#;
    let llm = FakeLlm::ok([tf]);
    let req = GenRequest {
        deck_name: "D",
        existing: &[],
        misses: &[],
        count: 3,
        notes: &[],
    };
    let r = generate(&llm, &req, &cfg()).unwrap();
    assert!(r.accepted.is_empty());
    assert_eq!(r.rejected.len(), 3);
    assert!(r.rejected.iter().all(|x| x.reason.contains("guessing")));
}
