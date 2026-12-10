//! Smoke tests against a real local model. Ignored by default; run with
//! `cargo test -p meno-core --test live_llm -- --ignored --nocapture`.
//! Honours MENO_BASE_URL and MENO_MODEL.

use meno_core::config::{GenerationConfig, LlmConfig};
use meno_core::format::parse_deck;
use meno_core::generate::{distractors, generate, judge_answer, GenRequest};
use meno_core::grade::Verdict;
use meno_core::llm::{Llm, Message, OpenAiClient};

fn client() -> OpenAiClient {
    let mut cfg = LlmConfig {
        timeout_secs: 300,
        ..Default::default()
    };
    if let Ok(u) = std::env::var("MENO_BASE_URL") {
        cfg.base_url = u;
    }
    if let Ok(m) = std::env::var("MENO_MODEL") {
        cfg.model = m;
    }
    OpenAiClient::new(cfg)
}

#[test]
#[ignore]
fn connects_and_completes() {
    let c = client();
    println!("models: {:?}", c.list_models().unwrap());
    let out = c
        .complete(&[Message::user("Reply with the single word: pong")])
        .unwrap();
    println!("reply: {out:?}");
    assert!(out.to_lowercase().contains("pong"));
}

#[test]
#[ignore]
fn generates_verified_questions_from_a_deck() {
    let deck = parse_deck(
        "# Deck: Cell biology\n\nQ: What organelle produces most of the cell's ATP?\nA: Mitochondria\n\nQ: Which organelle synthesises proteins?\nA: Ribosome\n\nC: The {{nucleus}} stores the cell's DNA.\n",
    )
    .unwrap();
    let misses = vec![deck.items[0].clone()];
    let req = GenRequest {
        deck_name: &deck.name,
        existing: &deck.items,
        misses: &misses,
        count: 3,
    };
    let report = generate(&client(), &req, &GenerationConfig::default()).unwrap();
    println!("accepted:");
    for i in &report.accepted {
        println!("  {:?}", i);
    }
    println!("rejected:");
    for r in &report.rejected {
        println!("  {} -> {}", r.item.prompt, r.reason);
    }
    println!("malformed: {}", report.malformed);
    // A tiny deck can legitimately yield nothing new; what matters is that the
    // model produced candidates and each was judged.
    assert!(
        report.accepted.len() + report.rejected.len() + report.malformed > 0,
        "model produced nothing"
    );
}

#[test]
#[ignore]
fn judges_and_distractors() {
    let deck = parse_deck("Q: What organelle produces most of the cell's ATP?\nA: Mitochondria\n")
        .unwrap();
    let it = &deck.items[0];
    let c = client();
    assert_eq!(
        judge_answer(&c, it, "the mitochondrion").unwrap(),
        Verdict::Correct
    );
    assert_eq!(
        judge_answer(&c, it, "the ribosome").unwrap(),
        Verdict::Incorrect
    );
    let d = distractors(&c, it, 3).unwrap();
    println!("distractors: {d:?}");
    assert!(d.len() >= 2);
}

/// HTTPS works (TLS provider is wired up). A 401 from a real endpoint proves
/// the handshake succeeded.
#[test]
#[ignore]
fn https_handshake_works() {
    let c = OpenAiClient::new(LlmConfig {
        base_url: "https://api.openai.com/v1".into(),
        api_key: String::new(),
        timeout_secs: 20,
        ..Default::default()
    });
    match c.list_models() {
        Err(meno_core::llm::LlmError::Http { status, .. }) => {
            assert!(status == 401 || status == 403, "status {status}")
        }
        other => panic!("expected an HTTP error from a live TLS server, got {other:?}"),
    }
}
