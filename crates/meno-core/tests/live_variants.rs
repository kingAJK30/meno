//! Measures the new-question-first features against a real local model.
//! Ignored by default; run with
//! `cargo test -p meno-core --test live_variants -- --ignored --nocapture`.
//! Honours MENO_BASE_URL and MENO_MODEL.

use std::time::Instant;

use meno_core::config::{GenerationConfig, LlmConfig};
use meno_core::generate::{
    explain_wrong, explainer_says_correct, generate, similarity, GenRequest,
};
use meno_core::llm::{Llm, Message, OpenAiClient};
use meno_core::model::{ItemDraft, Kind};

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

fn question(q: &str, a: &str) -> ItemDraft {
    ItemDraft {
        prompt: q.into(),
        kind: Kind::Short {
            answers: vec![a.into()],
        },
        explanation: None,
        tags: vec![],
    }
}

const NOTES: &str = "Cellular respiration releases the energy stored in glucose. Glycolysis, in the cytoplasm, splits glucose into two pyruvate molecules and needs no oxygen, giving a net gain of two ATP. When oxygen is present, pyruvate enters the mitochondrion, where the Krebs cycle strips electrons from it. The electron transport chain on the inner mitochondrial membrane pumps protons across the membrane; they flow back through ATP synthase, which makes most of the cell's ATP. Oxygen is the final electron acceptor; without it the cell must ferment, which yields only two ATP per glucose.";

/// How long a short explanation takes with and without thinking switched off.
#[test]
#[ignore]
fn why_wrong_is_faster_without_thinking() {
    let llm = client();
    let item = question(
        "Which organelle makes most of the cell's ATP?",
        "Mitochondria",
    );
    let msgs = |s: &str| {
        [
            Message::system("You are a concise tutor. In at most two sentences say what is wrong with the learner's answer and what the right idea is."),
            Message::user(format!("Q: {} | A: Mitochondria\nLearner's answer: {s}", item.prompt)),
        ]
    };
    let t = Instant::now();
    let slow = llm.complete(&msgs("the ribosome")).unwrap();
    let slow_s = t.elapsed().as_secs_f64();
    let t = Instant::now();
    let quick = explain_wrong(&llm, &item, "the ribosome", Some(NOTES)).unwrap();
    let quick_s = t.elapsed().as_secs_f64();
    println!("default: {slow_s:.1}s  {slow:?}\nquick:   {quick_s:.1}s  {quick:?}");
    assert!(quick_s <= slow_s + 1.0);
}

/// Does the explainer agree with a right answer worded differently, and never
/// with a wrong one?
#[test]
#[ignore]
fn the_explainer_corrects_right_answers_and_not_wrong_ones() {
    let llm = client();
    let item = question(
        "What is the final electron acceptor in the electron transport chain?",
        "Oxygen",
    );
    let right = ["O2", "molecular oxygen", "oxygen gas", "it is oxygen"];
    let wrong = ["nitrogen", "glucose", "water", "ATP"];
    let agrees =
        |a: &str| explainer_says_correct(&explain_wrong(&llm, &item, a, Some(NOTES)).unwrap());
    let right_ok = right.iter().filter(|a| agrees(a)).count();
    let wrong_ok = wrong.iter().filter(|a| agrees(a)).count();
    println!("right answers recognised: {right_ok}/{}", right.len());
    println!("wrong answers wrongly accepted: {wrong_ok}/{}", wrong.len());
    assert_eq!(wrong_ok, 0, "a wrong answer must never be called right");
    assert!(right_ok >= 2);
}

/// Do variants of a missed question come back with other wording, topics and
/// a rote or conceptual tag?
#[test]
#[ignore]
fn variants_of_a_miss_use_new_wording_topics_and_tags() {
    let llm = client();
    let miss = question(
        "Which part of the cell makes most of the ATP?",
        "The mitochondrion",
    );
    let cfg = GenerationConfig::default();
    let req = GenRequest {
        deck_name: "Biology",
        existing: std::slice::from_ref(&miss),
        misses: std::slice::from_ref(&miss),
        count: 4,
        notes: &[NOTES.to_string()],
    };
    let t = Instant::now();
    let report = generate(&llm, &req, &cfg).unwrap();
    println!(
        "{:.1}s, {} accepted",
        t.elapsed().as_secs_f64(),
        report.accepted.len()
    );
    let mut tagged = 0;
    for d in &report.accepted {
        let sim = similarity(d, &miss);
        println!("  sim {sim:.2}  {}  {:?}", d.prompt, d.tags);
        if d.tags.iter().any(|t| t.starts_with("concept:")) {
            tagged += 1;
        }
        assert!(sim < 0.8, "a copy of the missed question");
    }
    println!("{tagged}/{} carry a topic", report.accepted.len());
    assert!(!report.accepted.is_empty());
}
