//! Does steering the generator work with a real local model? Ignored by
//! default; run with
//! `cargo test -p meno-core --test live_style -- --ignored --nocapture`.
//! Honours MENO_BASE_URL and MENO_MODEL.
//!
//! Type compliance is exact. Difficulty has no ground truth, so a blind pass
//! of the same model rates each question 1 (trivial recall) to 5 (multi-step
//! reasoning), without being told which level was asked for. That is a proxy:
//! read the printed questions as well as the numbers.

use std::time::Instant;

use meno_core::config::{Difficulty, GenerationConfig, LlmConfig, QuestionType};
use meno_core::generate::{generate, GenRequest};
use meno_core::llm::{Llm, Message, OpenAiClient};
use meno_core::model::ItemDraft;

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

/// Two chunks of notes, about the size of a real group (the app cuts notes at
/// roughly 1,500 characters). `examples/notes/cells.md` is too short to ask
/// anything but recall from.
fn notes() -> Vec<String> {
    vec![
        "Photosynthesis happens in the chloroplasts of plant cells. In the light-dependent reactions, chlorophyll in the thylakoid membranes absorbs light, mostly red and blue; green light is reflected, which is why leaves look green. The absorbed energy splits water molecules, releasing oxygen as a by-product and producing ATP and NADPH. These two carriers then power the Calvin cycle in the stroma, where the enzyme rubisco fixes carbon dioxide into sugar. Because the Calvin cycle depends on ATP and NADPH from the light reactions, it stops soon after the light is switched off, even though it needs no light itself. Plants open small pores called stomata to take in carbon dioxide, but open stomata also let water vapour escape. On hot, dry days a plant closes its stomata to save water, and this slows photosynthesis because less carbon dioxide can enter. Rubisco also reacts with oxygen when carbon dioxide is scarce, a wasteful process called photorespiration that becomes more common as temperature rises.".to_string(),
        "Cellular respiration releases the energy stored in glucose. Glycolysis, in the cytoplasm, splits glucose into two pyruvate molecules and needs no oxygen, giving a net gain of two ATP. When oxygen is present, pyruvate enters the mitochondrion, where the Krebs cycle strips electrons from it and passes them to carriers. These carry the electrons to the electron transport chain on the inner mitochondrial membrane, which pumps protons across the membrane. The protons flow back through ATP synthase, and that flow drives the production of most of the cell's ATP, around thirty molecules per glucose. Oxygen is the final electron acceptor; without it the chain backs up and the cell must rely on fermentation, which regenerates the carriers needed for glycolysis but yields only two ATP per glucose. Muscle cells forced to ferment make lactic acid, whereas yeast makes ethanol and carbon dioxide, which is why bread rises and beer is alcoholic. Photosynthesis and respiration are close to opposites: the oxygen and sugar made by one are the starting materials of the other.".to_string(),
    ]
}

fn rate(llm: &dyn Llm, item: &ItemDraft) -> Option<f64> {
    let msgs = [
        Message::system("Rate how hard a study question is for a student who has read the notes: 1 = trivial recall of one stated fact, 3 = needs understanding of why or how, 5 = needs applying, comparing or combining several facts. Reply with one digit only."),
        Message::user(format!(
            "Question: {}\nAnswer: {}",
            item.display_prompt(),
            item.canonical_answer()
        )),
    ];
    let reply = llm.complete(&msgs).ok()?;
    reply
        .chars()
        .find(|c| ('1'..='5').contains(c))
        .and_then(|c| c.to_digit(10))
        .map(f64::from)
}

struct Outcome {
    accepted: Vec<ItemDraft>,
    asked: usize,
    secs: f64,
}

fn run(llm: &OpenAiClient, cfg: &GenerationConfig, count: usize) -> Outcome {
    let notes = notes();
    let req = GenRequest {
        deck_name: "Plant and cell energy",
        existing: &[],
        misses: &[],
        count,
        notes: &notes,
    };
    let start = Instant::now();
    let report = generate(llm, &req, cfg).expect("model reachable");
    Outcome {
        asked: report.accepted.len() + report.rejected.len() + report.malformed,
        accepted: report.accepted,
        secs: start.elapsed().as_secs_f64(),
    }
}

fn mean_difficulty(llm: &OpenAiClient, items: &[ItemDraft]) -> f64 {
    let rated: Vec<f64> = items.iter().filter_map(|i| rate(llm, i)).collect();
    rated.iter().sum::<f64>() / rated.len().max(1) as f64
}

#[test]
#[ignore]
fn difficulty_and_types_steer_a_real_model() {
    let llm = client();
    let mut means = Vec::new();
    for level in Difficulty::ALL {
        let cfg = GenerationConfig {
            difficulty: vec![level],
            ..Default::default()
        };
        let out = run(&llm, &cfg, 6);
        let mean = mean_difficulty(&llm, &out.accepted);
        println!(
            "\n== {} ==  accepted {} of {} candidates in {:.0}s, blind difficulty {mean:.2}",
            level.word(),
            out.accepted.len(),
            out.asked,
            out.secs
        );
        for i in &out.accepted {
            println!("  - {}  ->  {}", i.display_prompt(), i.canonical_answer());
        }
        means.push((level, mean, out.accepted.len()));
    }
    println!("\nmean blind difficulty by requested level: {means:?}");
    assert!(
        means.iter().all(|m| m.2 > 0),
        "every level yields questions"
    );
    assert!(
        means[2].1 > means[0].1,
        "hard questions are rated harder than easy ones: {means:?}"
    );

    for only in QuestionType::ALL {
        let cfg = GenerationConfig {
            types: vec![only],
            ..Default::default()
        };
        let out = run(&llm, &cfg, 4);
        println!(
            "\n== only {} ==  accepted {} of {} in {:.0}s",
            only.word(),
            out.accepted.len(),
            out.asked,
            out.secs
        );
        for i in &out.accepted {
            println!("  - {}", i.prompt);
        }
        assert!(!out.accepted.is_empty(), "{only:?} yields questions");
        assert!(
            out.accepted
                .iter()
                .all(|i| QuestionType::of(&i.kind) == only),
            "only {only:?} was accepted"
        );
    }
}

#[test]
#[ignore]
fn a_wrong_answer_is_explained_from_the_notes() {
    let llm = client();
    let item = meno_core::format::parse_deck(
        "Q: What organelle produces most of the cell's ATP?\nA: Mitochondrion\n",
    )
    .unwrap()
    .items
    .remove(0);
    let passage = "The mitochondrion produces most of the cell's ATP through oxidative phosphorylation on its inner membrane. Ribosomes build proteins.";
    let started = Instant::now();
    let with = meno_core::generate::explain_wrong(&llm, &item, "ribosome", Some(passage)).unwrap();
    let without = meno_core::generate::explain_wrong(&llm, &item, "ribosome", None).unwrap();
    println!(
        "\nwith notes ({:.0}s):\n  {with}\nwithout:\n  {without}",
        started.elapsed().as_secs_f64()
    );
    let lower = with.to_lowercase();
    assert!(
        lower.contains("mitochondri"),
        "names the right idea: {with}"
    );
    assert!(
        lower.contains("ribosom"),
        "speaks to the learner's answer: {with}"
    );
}

/// A reply that is broken JSON used to cost the whole batch (about 1 request in 8
/// at the default prompt and 1 in 2 at "hard" with qwen3:8b). Printed, not asserted:
/// a model can always have a bad run.
#[test]
#[ignore]
fn replies_with_no_usable_question_are_rare() {
    let llm = client();
    let notes = notes();
    for (name, cfg) in [
        ("default", GenerationConfig::default()),
        (
            "hard",
            GenerationConfig {
                difficulty: vec![Difficulty::Hard],
                ..Default::default()
            },
        ),
    ] {
        let mut empty = 0;
        for _ in 0..8 {
            let req = GenRequest {
                deck_name: "Plant and cell energy",
                existing: &[],
                misses: &[],
                count: 6,
                notes: &notes,
            };
            let r = generate(&llm, &req, &cfg).unwrap();
            if r.accepted.len() + r.rejected.len() + r.malformed == 0 {
                empty += 1;
            }
        }
        println!("{name}: {empty} of 8 requests produced no candidate at all");
    }
}
