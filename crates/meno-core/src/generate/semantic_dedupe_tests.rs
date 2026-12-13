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

#[test]
fn paraphrase_flagged_by_the_verifier_is_rejected_and_sees_neighbours() {
    let existing = vec![
        short("Which organelle synthesises proteins?", "Ribosome"),
        short("Capital of France?", "Paris"),
    ];
    let gen = r#"[
      {"type":"short","question":"Which organelle is involved in protein synthesis?","answers":["Ribosome"]},
      {"type":"short","question":"What carries oxygen in blood?","answers":["Haemoglobin"]}
    ]"#;
    let dup = r#"{"correct":5,"clear":5,"answerable":5,"duplicate":true,"reason":"same as the ribosome question"}"#;
    let fine = r#"{"correct":5,"clear":5,"answerable":5,"duplicate":false,"reason":"ok"}"#;
    let llm = FakeLlm::ok([gen, dup, fine]);
    let req = GenRequest {
        deck_name: "Bio",
        existing: &existing,
        misses: &[],
        count: 5,
        notes: &[],
    };
    let r = generate(&llm, &req, &GenerationConfig::default()).unwrap();
    assert_eq!(r.accepted.len(), 1);
    assert_eq!(r.accepted[0].prompt, "What carries oxygen in blood?");
    assert!(r.rejected[0]
        .reason
        .contains("repeats an existing question"));
    // The verifier was shown the closest existing question, ribosome first.
    let seen = llm.seen.lock().unwrap();
    let first_verify = &seen[1][1].content;
    assert!(
        first_verify.contains("Which organelle synthesises proteins?"),
        "{first_verify}"
    );
    assert!(first_verify.find("synthesises").unwrap() < first_verify.find("Capital").unwrap());
}

#[test]
fn accepted_items_become_neighbours_for_later_candidates() {
    let gen = r#"[
      {"type":"short","question":"Largest planet?","answers":["Jupiter"]},
      {"type":"short","question":"Which planet is biggest?","answers":["Jupiter"]}
    ]"#;
    let ok = r#"{"correct":5,"clear":5,"answerable":5,"duplicate":false}"#;
    let dup = r#"{"correct":5,"clear":5,"answerable":5,"duplicate":true,"reason":"same"}"#;
    let llm = FakeLlm::ok([gen, ok, dup]);
    let req = GenRequest {
        deck_name: "S",
        existing: &[],
        misses: &[],
        count: 5,
        notes: &[],
    };
    let r = generate(&llm, &req, &GenerationConfig::default()).unwrap();
    assert_eq!(r.accepted.len(), 1);
    let seen = llm.seen.lock().unwrap();
    assert!(
        seen[2][1].content.contains("Largest planet?"),
        "second candidate is checked against the first"
    );
}
