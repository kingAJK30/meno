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
    let msgs = generation_prompt(&req, &GenerationConfig::default(), 3);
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
    assert!(!generation_prompt(&req, &GenerationConfig::default(), 3)[1]
        .content
        .contains("own notes"));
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

// ------------------------------------------------ difficulty and question types

fn style_prompt(cfg: &GenerationConfig) -> String {
    let req = GenRequest {
        deck_name: "D",
        existing: &[],
        misses: &[],
        count: 3,
        notes: &[],
    };
    generation_prompt(&req, cfg, 3)[1].content.clone()
}

#[test]
fn the_default_prompt_matches_the_deck_and_allows_every_type() {
    let p = style_prompt(&GenerationConfig::default());
    assert!(p.contains("match their level and style"), "{p}");
    assert!(!p.contains("Difficulty."));
    assert!(!p.contains("Question types."));
}

#[test]
fn one_difficulty_is_demanded_and_the_decks_level_is_ignored() {
    let p = style_prompt(&GenerationConfig {
        difficulty: vec![Difficulty::Hard],
        ..Default::default()
    });
    assert!(p.contains("Write every question at this level"), "{p}");
    assert!(p.contains("- HARD: reasoning across the material"));
    assert!(!p.contains("- EASY: recall of one stated fact"));
    assert!(!p.contains("- MEDIUM: understanding"));
    assert!(
        p.contains("The same fact asked at each level"),
        "a worked example is given"
    );
    assert!(!p.contains("match their level"));
}

#[test]
fn several_difficulties_are_spread_over() {
    let p = style_prompt(&GenerationConfig {
        difficulty: vec![Difficulty::Hard, Difficulty::Easy],
        ..Default::default()
    });
    assert!(p.contains("Spread the questions over these levels"), "{p}");
    assert!(
        p.find("- EASY: recall").unwrap() < p.find("- HARD: reasoning").unwrap(),
        "easiest first"
    );
}

#[test]
fn the_prompt_names_only_the_types_asked_for() {
    let p = style_prompt(&GenerationConfig {
        types: vec![QuestionType::Cloze, QuestionType::Choice],
        ..Default::default()
    });
    assert!(p.contains("Write ONLY these types: cloze, choice"), "{p}");
}

#[test]
fn a_type_that_was_not_asked_for_is_discarded_even_if_the_model_wrote_it() {
    let llm = FakeLlm::new([
        Ok(r#"[{"type":"short","question":"A fact?","answers":["x"]},
            {"type":"cloze","text":"The {{sun}} is a star."}]"#
            .to_string()),
        Ok(PASS.to_string()),
    ]);
    let req = GenRequest {
        deck_name: "D",
        existing: &[],
        misses: &[],
        count: 2,
        notes: &[],
    };
    let cfg = GenerationConfig {
        types: vec![QuestionType::Cloze],
        ..Default::default()
    };
    let report = generate(&llm, &req, &cfg).unwrap();
    assert_eq!(report.accepted.len(), 1);
    assert_eq!(report.accepted[0].kind, Kind::Cloze);
    assert_eq!(report.rejected.len(), 1);
    assert!(report.rejected[0].reason.contains("types asked for"));
}

#[test]
fn the_schema_no_longer_asks_for_a_stored_explanation() {
    let msgs = generation_prompt(
        &GenRequest {
            deck_name: "D",
            existing: &[],
            misses: &[],
            count: 1,
            notes: &[],
        },
        &GenerationConfig::default(),
        1,
    );
    assert!(!msgs[0].content.contains("explanation"));
}

#[test]
fn the_explainer_is_given_the_learners_answer_and_the_notes_passage() {
    let llm = FakeLlm::ok(["You mixed them up."]);
    let item = ItemDraft {
        prompt: "What makes ATP?".into(),
        kind: Kind::Short {
            answers: vec!["mitochondria".into()],
        },
        explanation: None,
        tags: vec![],
    };
    let text = explain_wrong(&llm, &item, "ribosome", Some("Mitochondria make ATP.")).unwrap();
    assert_eq!(text, "You mixed them up.");
    let user = llm.seen.lock().unwrap()[0][1].content.clone();
    assert!(user.contains("Learner's answer: ribosome"), "{user}");
    assert!(user.contains("Mitochondria make ATP."), "{user}");
}

#[test]
fn harder_levels_may_derive_an_answer_from_the_notes_but_easy_must_quote_it() {
    let notes = ["Water boils at 100C at sea level.".to_string()];
    let prompt = |d: Difficulty| {
        let req = GenRequest {
            deck_name: "D",
            existing: &[],
            misses: &[],
            count: 3,
            notes: &notes,
        };
        let cfg = GenerationConfig {
            difficulty: vec![d],
            ..Default::default()
        };
        generation_prompt(&req, &cfg, 3)[1].content.clone()
    };
    assert!(prompt(Difficulty::Hard).contains("follow directly from what they state"));
    assert!(prompt(Difficulty::Medium).contains("follow directly from what they state"));
    let easy = prompt(Difficulty::Easy);
    assert!(
        easy.contains("every answer must be stated in them."),
        "{easy}"
    );
    assert!(!easy.contains("follow directly"));
}

fn slow() -> LlmError {
    LlmError::Unreachable("operation timed out".into())
}

fn two_groups() -> [NoteGroup; 2] {
    [
        NoteGroup {
            chunks: vec!["a".into()],
            note: Some(1),
        },
        NoteGroup {
            chunks: vec!["b".into()],
            note: Some(2),
        },
    ]
}

#[test]
fn a_slow_group_is_asked_again_for_fewer_questions() {
    let llm = FakeLlm::new([Err(slow()), Ok(one("Quick?")), Ok(PASS.into())]);
    let group = &two_groups()[..1];
    let got = generate_from_notes(&llm, "D", &[], &[], 4, group, &cfg()).unwrap();
    assert_eq!(got.report.accepted.len(), 1);
    assert_eq!(got.failed_groups, 0, "the retry worked");
    let seen = llm.seen.lock().unwrap();
    assert!(
        seen[0][1].content.contains("Write 6 "),
        "{}",
        seen[0][1].content
    );
    assert!(
        seen[1][1].content.contains("Write 3 "),
        "{}",
        seen[1][1].content
    );
}

#[test]
fn a_group_that_stays_too_slow_is_skipped_and_counted() {
    let llm = FakeLlm::new([Err(slow()), Ok(one("Second?")), Ok(PASS.into())]);
    let got = generate_from_notes(&llm, "D", &[], &[], 2, &two_groups(), &cfg()).unwrap();
    assert_eq!(got.report.accepted.len(), 1);
    assert_eq!(got.failed_groups, 1);
    let all_slow = FakeLlm::new([Err(slow()), Err(slow()), Err(slow())]);
    let e = generate_from_notes(&all_slow, "D", &[], &[], 2, &two_groups(), &cfg());
    assert!(
        e.unwrap_err().is_timeout(),
        "nothing written: the error is reported"
    );
}

#[test]
fn each_group_is_reported_as_soon_as_it_is_done() {
    let llm = FakeLlm::new([
        Ok(one("One?")),
        Ok(PASS.into()),
        Ok(one("Two?")),
        Ok(PASS.into()),
    ]);
    let mut seen = Vec::new();
    generate_from_notes_with(
        &llm,
        "D",
        &[],
        &[],
        2,
        &two_groups(),
        &cfg(),
        &mut |r, n| seen.push((r.accepted.len(), n.to_vec())),
    )
    .unwrap();
    assert_eq!(seen, vec![(1, vec![Some(1)]), (1, vec![Some(2)])]);
}
