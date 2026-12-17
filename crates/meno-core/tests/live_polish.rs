//! Measurements for the v1 polish work, against a real local model. Ignored by
//! default; run with
//! `cargo test -p meno-core --test live_polish -- --ignored --nocapture --test-threads=1`.
//! Honours MENO_BASE_URL and MENO_MODEL (default: the config default, qwen3.5:4b).

use std::time::Instant;

use meno_core::categories::propose_categories;
use meno_core::config::{GenerationConfig, LlmConfig};
use meno_core::format::parse_deck;
use meno_core::generate::{
    explain_right, explain_wrong, generate_from_notes_with, judge_answer, NoteGroup,
};
use meno_core::grade::Verdict;
use meno_core::llm::OpenAiClient;
use meno_core::mastery::concepts_of;

fn client(timeout: u64) -> OpenAiClient {
    let mut cfg = LlmConfig {
        timeout_secs: timeout,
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

const NOTES: [&str; 8] = [
    "Voltage is the electric potential difference between two points, measured in volts. It is the push that drives charge around a circuit, like pressure in a water pipe. A 9 V battery gives each coulomb of charge 9 joules of energy.",
    "Current is the rate of flow of electric charge, measured in amperes (amps). One ampere is one coulomb of charge passing a point each second. In metals the moving charges are electrons, but conventional current is drawn from positive to negative.",
    "Resistance opposes the flow of current and is measured in ohms. A long, thin wire has more resistance than a short, thick one. Temperature also matters: the resistance of a metal rises as it heats up.",
    "Ohm's law states that the current through a conductor is proportional to the voltage across it: V = IR. A 12 V supply across a 4 ohm resistor drives 3 A. Components that obey the law are called ohmic.",
    "Electrical power is the rate at which energy is transferred, measured in watts: P = VI. Combining it with Ohm's law gives P = I squared times R. A 60 W bulb on a 240 V supply draws 0.25 A.",
    "In a series circuit the components share one path, so the same current flows through each and the voltages add up. If one bulb in a series string fails, the whole circuit breaks. Total resistance is the sum of the resistances.",
    "In a parallel circuit each branch has the same voltage, and the currents add up at the junctions. Adding more branches lowers the total resistance. This is why household sockets are wired in parallel.",
    "A fuse contains a thin wire that melts when the current exceeds its rating, breaking the circuit. A circuit breaker does the same job and can be reset. Earthing connects metal cases to the ground so a fault current flows away safely.",
];

fn groups() -> Vec<NoteGroup> {
    NOTES
        .chunks(2)
        .map(|c| NoteGroup {
            chunks: c.iter().map(|s| s.to_string()).collect(),
            note: Some(1),
        })
        .collect()
}

fn trigrams(s: &str) -> std::collections::HashSet<String> {
    let c: Vec<char> = s.to_lowercase().chars().collect();
    c.windows(3).map(|w| w.iter().collect()).collect()
}

fn jaccard(a: &str, b: &str) -> f64 {
    let (x, y) = (trigrams(a), trigrams(b));
    if x.is_empty() || y.is_empty() {
        return 0.0;
    }
    x.intersection(&y).count() as f64 / x.union(&y).count() as f64
}

/// A first batch the way a new deck asks for it: categories first, then small
/// groups. Reports time per group, what was kept, how it spreads over the
/// categories, and how alike the questions are.
#[test]
#[ignore]
fn first_batch_speed_categories_and_variety() {
    let llm = client(300);
    let groups = groups();
    let total = Instant::now();
    let t = Instant::now();
    let cats = propose_categories(
        &llm,
        "Electricity",
        &groups
            .iter()
            .filter_map(|g| g.chunks.first().cloned())
            .collect::<Vec<_>>(),
        NOTES.len(),
    )
    .unwrap();
    println!("categories ({} s): {cats:?}", t.elapsed().as_secs_f32());
    assert!((2..=8).contains(&cats.len()), "{cats:?}");

    let cfg = GenerationConfig {
        concept_load: vec![0; cats.len()],
        concepts: cats.clone(),
        ..Default::default()
    };
    let mut times: Vec<(f32, usize)> = Vec::new();
    let mut last = Instant::now();
    let got = generate_from_notes_with(
        &llm,
        "Electricity",
        &[],
        &[],
        20,
        &groups,
        &cfg,
        &mut |r, _| {
            times.push((last.elapsed().as_secs_f32(), r.accepted.len()));
            last = Instant::now();
        },
    )
    .unwrap();
    println!(
        "groups (seconds, kept): {times:?}\nfirst question after {:.1} s, all {} kept in {:.1} s ({} groups slow)",
        times.first().map_or(0.0, |t| t.0),
        got.report.accepted.len(),
        total.elapsed().as_secs_f32(),
        got.failed_groups
    );
    let mut per: std::collections::BTreeMap<String, usize> = Default::default();
    let mut unfiled = 0;
    for q in &got.report.accepted {
        match concepts_of(q).first() {
            Some(c) => {
                assert!(cats.contains(c), "{c} is not one of {cats:?}");
                *per.entry(c.clone()).or_default() += 1;
            }
            None => unfiled += 1,
        }
    }
    println!("per category: {per:?}, unfiled {unfiled}");
    let prompts: Vec<&str> = got
        .report
        .accepted
        .iter()
        .map(|q| q.prompt.as_str())
        .collect();
    let mut worst: f64 = 0.0;
    let mut sum = 0.0;
    let mut n = 0;
    for i in 0..prompts.len() {
        for j in i + 1..prompts.len() {
            let s = jaccard(prompts[i], prompts[j]);
            worst = worst.max(s);
            sum += s;
            n += 1;
        }
    }
    println!(
        "pairwise trigram similarity: mean {:.3}, max {:.3}",
        if n > 0 { sum / n as f64 } else { 0.0 },
        worst
    );
    let tf = got
        .report
        .accepted
        .iter()
        .filter(|q| {
            let a = q.canonical_answer().to_lowercase();
            matches!(a.trim(), "true" | "false" | "yes" | "no")
        })
        .count();
    println!("true/false-style kept: {tf}");
    for q in &got.report.accepted {
        println!(
            "  [{}] {}",
            concepts_of(q).join("/"),
            q.prompt.replace('\n', " ")
        );
    }
    assert_eq!(tf, 0);
    assert!(per.len() >= 2, "questions spread over categories");
}

const PRAISE: [&str; 9] = [
    "absolutely",
    "exactly right",
    "great",
    "well done",
    "excellent",
    "fantastic",
    "perfect",
    "you have it",
    "good job",
];

/// Tutor replies: no praise, no markdown beyond the subset, and a wrong mark on
/// an answer that is in fact right does not invent a mistake.
#[test]
#[ignore]
fn explainers_are_analytical() {
    let llm = client(120);
    let it = parse_deck(
        "Q: What is the formula for electrical power in terms of voltage and current?\nA: P = VI\n",
    )
    .unwrap()
    .items
    .remove(0);
    let mut warm = 0;
    let mut total = 0;
    for given in [
        "P = VI",
        "voltage times current",
        "power equals volts multiplied by amps",
    ] {
        for _ in 0..2 {
            let r = explain_right(&llm, &it, given, None).unwrap();
            println!("right  [{given}] {r}");
            total += 1;
            if PRAISE.iter().any(|p| r.to_lowercase().contains(p)) || r.contains('!') {
                warm += 1;
            }
        }
    }
    // Marked wrong although it states the same fact.
    for given in ["voltage times current", "P = V * I"] {
        let r = explain_wrong(&llm, &it, given, None).unwrap();
        println!("wrong? [{given}] {r}");
        total += 1;
        if PRAISE.iter().any(|p| r.to_lowercase().contains(p)) || r.contains('!') {
            warm += 1;
        }
    }
    let r = explain_wrong(&llm, &it, "P = V / I", None).unwrap();
    println!("wrong  [P = V / I] {r}");
    total += 1;
    if PRAISE.iter().any(|p| r.to_lowercase().contains(p)) || r.contains('!') {
        warm += 1;
    }
    println!("warm replies: {warm} of {total}");
    assert!(warm * 4 <= total, "{warm} of {total} replies were warm");
}

/// The judge against hand-labelled answers: the same fact in other words is
/// correct; vague, partial and wrong answers are not.
#[test]
#[ignore]
fn judge_against_labelled_answers() {
    let llm = client(120);
    let cases: [(&str, &str, &str, bool); 16] = [
        ("What unit is current measured in?", "ampere", "amps", true),
        (
            "What unit is current measured in?",
            "ampere",
            "the amp",
            true,
        ),
        (
            "What unit is current measured in?",
            "ampere",
            "volts",
            false,
        ),
        (
            "What unit is current measured in?",
            "ampere",
            "a unit",
            false,
        ),
        (
            "State Ohm's law.",
            "V = IR",
            "voltage equals current times resistance",
            true,
        ),
        (
            "State Ohm's law.",
            "V = IR",
            "current is proportional to voltage",
            true,
        ),
        ("State Ohm's law.", "V = IR", "V = I / R", false),
        (
            "State Ohm's law.",
            "V = IR",
            "it is about electricity",
            false,
        ),
        (
            "How does total resistance change as parallel branches are added?",
            "it decreases",
            "it goes down",
            true,
        ),
        (
            "How does total resistance change as parallel branches are added?",
            "it decreases",
            "it gets smaller",
            true,
        ),
        (
            "How does total resistance change as parallel branches are added?",
            "it decreases",
            "it increases",
            false,
        ),
        (
            "How does total resistance change as parallel branches are added?",
            "it decreases",
            "it depends",
            false,
        ),
        (
            "What does a fuse do when the current is too high?",
            "melts and breaks the circuit",
            "the wire inside melts so the circuit is broken",
            true,
        ),
        (
            "What does a fuse do when the current is too high?",
            "melts and breaks the circuit",
            "it opens the circuit by melting",
            true,
        ),
        (
            "What does a fuse do when the current is too high?",
            "melts and breaks the circuit",
            "it makes the current higher",
            false,
        ),
        (
            "What does a fuse do when the current is too high?",
            "melts and breaks the circuit",
            "it protects things",
            false,
        ),
    ];
    let mut right = 0;
    for (q, a, given, expect) in cases {
        let it = parse_deck(&format!("Q: {q}\nA: {a}\n"))
            .unwrap()
            .items
            .remove(0);
        let v = judge_answer(&llm, &it, given).unwrap();
        let said = v == Verdict::Correct;
        println!(
            "{} {:<60} {given:<50} -> {v:?}",
            if said == expect { "ok " } else { "BAD" },
            q
        );
        right += usize::from(said == expect);
    }
    println!("judge: {right} of {}", cases.len());
    assert!(right >= 14, "{right} of {}", cases.len());
}

/// A long course description: nine periods, many parts each. The categories
/// must reach every period, not only the first few.
#[test]
#[ignore]
fn categories_cover_a_long_document_from_end_to_end() {
    use meno_core::store::Store;
    let periods = [
        ("Period 1 (to 1491)", "Native American societies, the Pueblo, the Iroquois, trade networks and the Columbian Exchange"),
        ("Period 2 (1491-1607)", "Spanish conquest, the encomienda system, French and Dutch colonies, Jamestown"),
        ("Period 3 (1607-1754)", "colonial regions, indentured servitude, slavery's growth, the Great Awakening, mercantilism"),
        ("Period 4 (1754-1800)", "the Seven Years' War, the Revolution, the Articles of Confederation, the Constitution, Federalists"),
        ("Period 5 (1800-1848)", "the market revolution, Jacksonian democracy, the Second Great Awakening, reform movements, Indian removal"),
        ("Period 6 (1844-1877)", "Manifest Destiny, sectionalism, the Civil War, Reconstruction and the Fourteenth Amendment"),
        ("Period 7 (1865-1898)", "the Gilded Age, industrialization, immigration, the Populists, labour unions, segregation"),
        ("Period 8 (1890-1945)", "Progressivism, World War I, the 1920s, the Great Depression, the New Deal, World War II"),
        ("Period 9 (1945-present)", "the Cold War, civil rights, the Vietnam War, the Reagan era, globalization and technology"),
    ];
    let mut chunks = Vec::new();
    for (name, topics) in periods {
        for part in 0..14 {
            chunks.push(format!(
                "{name}, part {}. Key concepts: {topics}. Students should be able to explain causes and effects, compare developments, and use evidence from the period.",
                part + 1
            ));
        }
    }
    let mut store = Store::open_in_memory().unwrap();
    let deck = store.import_deck(&Default::default()).unwrap();
    store.add_note(deck, "ced.pdf", "x", &chunks).unwrap();
    let plan = meno_core::session::jobs::category_plan(&store, deck);
    println!("{} excerpts of {} parts", plan.sample.len(), plan.chunks);
    let llm = client(300);
    let t = Instant::now();
    let cats = propose_categories(&llm, "APUSH", &plan.sample, plan.chunks).unwrap();
    println!("categories ({:.1} s): {cats:#?}", t.elapsed().as_secs_f32());
    assert!(cats.len() >= 6, "{cats:?}");
    // Each period's topics should be reachable from some category name.
    let words = [
        "colon",
        "revolution",
        "constitution",
        "civil",
        "reconstruction",
        "gilded",
        "industr",
        "progress",
        "war",
        "depression",
        "cold",
        "rights",
    ];
    let joined = cats.join(" ").to_lowercase();
    let hit: Vec<&&str> = words.iter().filter(|w| joined.contains(**w)).collect();
    println!("period words reached: {hit:?}");
    // The first batch is spread over the document too.
    let first = store.sample_chunks(deck, 10).unwrap();
    let periods_hit: std::collections::BTreeSet<&str> = first
        .iter()
        .filter_map(|c| c.text.split(',').next())
        .collect();
    println!("first batch reaches {} of 9 periods", periods_hit.len());
    assert!(periods_hit.len() >= 6);
}

/// Filing questions under categories again: how many land where a person would put them.
#[test]
#[ignore]
fn refiling_puts_questions_under_the_right_category() {
    use meno_core::categories::refile;
    let cats: Vec<String> = [
        "Voltage and current",
        "Resistance and Ohm's law",
        "Power and energy",
        "Series and parallel circuits",
        "Safety",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    let qs: [(&str, usize); 10] = [
        ("What unit is voltage measured in?", 0),
        ("What is the rate of flow of charge called?", 0),
        ("Which law states V = IR?", 1),
        ("What happens to a metal's resistance as it heats up?", 1),
        ("What is the formula for electrical power?", 2),
        ("How much current does a 60 W bulb draw on 240 V?", 2),
        (
            "What is the total resistance of two resistors in series?",
            3,
        ),
        ("Why are household sockets wired in parallel?", 3),
        ("What does a fuse do when the current is too high?", 4),
        ("What does earthing do?", 4),
    ];
    let prompts: Vec<String> = qs.iter().map(|(q, _)| q.to_string()).collect();
    let got = refile(&client(120), &cats, &prompts).unwrap();
    let right = got
        .iter()
        .zip(qs)
        .filter(|(g, (_, want))| **g == Some(*want))
        .count();
    println!("refiled: {got:?}; {right} of {} where expected", qs.len());
    assert!(right >= 8);
}
