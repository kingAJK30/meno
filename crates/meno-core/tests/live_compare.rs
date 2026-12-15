//! A larger comparison of two local models on the jobs Meno gives them.
//! Ignored by default. Run once per model:
//!
//! `MENO_MODEL=qwen3.5:4b cargo test -p meno-core --test live_compare -- --ignored --nocapture`
//!
//! A third model (`MENO_RATER`, default `qwen3:8b`) rates what the model under
//! test wrote, so neither model grades its own work. Ground truth for judging
//! is hand-written below.

use std::collections::HashSet;
use std::time::Instant;

use meno_core::config::{Difficulty, GenerationConfig, LlmConfig, Style};
use meno_core::generate::{
    explain_wrong, explainer_says_correct, generate, judge_answer, similarity, GenRequest,
};
use meno_core::grade::Verdict;
use meno_core::llm::{Llm, Message, OpenAiClient};
use meno_core::model::{ItemDraft, Kind};

fn client(model: &str) -> OpenAiClient {
    let mut cfg = LlmConfig {
        timeout_secs: 600,
        model: model.into(),
        ..Default::default()
    };
    if let Ok(u) = std::env::var("MENO_BASE_URL") {
        cfg.base_url = u;
    }
    OpenAiClient::new(cfg)
}

fn under_test() -> OpenAiClient {
    client(&std::env::var("MENO_MODEL").unwrap_or_else(|_| "qwen3:8b".into()))
}

fn rater() -> OpenAiClient {
    client(&std::env::var("MENO_RATER").unwrap_or_else(|_| "qwen3:8b".into()))
}

const PASSAGES: [(&str, &str); 6] = [
    ("photosynthesis", "Photosynthesis happens in the chloroplasts of plant cells. In the light-dependent reactions, chlorophyll in the thylakoid membranes absorbs light, mostly red and blue; green light is reflected, which is why leaves look green. The absorbed energy splits water molecules, releasing oxygen as a by-product and producing ATP and NADPH. These two carriers then power the Calvin cycle in the stroma, where the enzyme rubisco fixes carbon dioxide into sugar. Because the Calvin cycle depends on ATP and NADPH from the light reactions, it stops soon after the light is switched off, even though it needs no light itself. Plants open small pores called stomata to take in carbon dioxide, but open stomata also let water vapour escape. On hot, dry days a plant closes its stomata to save water, and this slows photosynthesis because less carbon dioxide can enter. Rubisco also reacts with oxygen when carbon dioxide is scarce, a wasteful process called photorespiration that becomes more common as temperature rises."),
    ("respiration", "Cellular respiration releases the energy stored in glucose. Glycolysis, in the cytoplasm, splits glucose into two pyruvate molecules and needs no oxygen, giving a net gain of two ATP. When oxygen is present, pyruvate enters the mitochondrion, where the Krebs cycle strips electrons from it and passes them to carriers. These carry the electrons to the electron transport chain on the inner mitochondrial membrane, which pumps protons across the membrane. The protons flow back through ATP synthase, and that flow drives the production of most of the cell's ATP, around thirty molecules per glucose. Oxygen is the final electron acceptor; without it the chain backs up and the cell must rely on fermentation, which regenerates the carriers needed for glycolysis but yields only two ATP per glucose. Muscle cells forced to ferment make lactic acid, whereas yeast makes ethanol and carbon dioxide, which is why bread rises and beer is alcoholic."),
    ("rome", "The Roman Republic was founded in 509 BC after the overthrow of the last king, Tarquin the Proud. Power was shared: two consuls were elected each year and could veto each other, the Senate advised on policy and finance, and assemblies of citizens passed laws and elected magistrates. In emergencies a dictator could be appointed for up to six months. For centuries the plebeians, the common citizens, struggled with the patricians, the aristocracy, for political rights; the Conflict of the Orders produced the tribunes of the plebs, who could veto actions that harmed plebeians, and the Twelve Tables, Rome's first written law code, around 450 BC. Conquest changed the Republic. After the Punic Wars against Carthage, which ended in 146 BC with the destruction of Carthage, Rome controlled the western Mediterranean and wealth poured into the hands of a few generals and landowners. Small farmers, away on long campaigns, lost their land and drifted to the city. Reformers such as Tiberius and Gaius Gracchus tried to redistribute public land and were killed. Generals recruited armies that were loyal to them rather than to the state, and Julius Caesar's crossing of the Rubicon in 49 BC began a civil war that ended the Republic; his adopted heir Octavian became the first emperor, Augustus, in 27 BC."),
    ("mechanics", "Newton's first law says that an object keeps its velocity unless a net force acts on it. The second law says that net force equals mass times acceleration, so the same force gives a heavy object less acceleration than a light one. The third law says that when one object exerts a force on another, the second exerts an equal and opposite force on the first; these two forces act on different objects, so they never cancel each other. Weight is the gravitational force on a mass, equal to mass times g, where g is about 9.8 metres per second squared near Earth's surface; mass itself does not change with location, but weight does. Friction opposes sliding between surfaces and is usually greater just before motion starts (static friction) than during motion (kinetic friction). Kinetic energy is one half mass times velocity squared, so doubling an object's speed quadruples its kinetic energy. Work is force times distance moved in the direction of the force, and the work done on an object equals its change in kinetic energy. In a closed system energy is conserved: it changes form, for example from gravitational potential energy to kinetic energy as an object falls, but the total stays the same."),
    ("markets", "In a competitive market the price is set by supply and demand. Demand slopes downward: as price rises, buyers purchase less. Supply slopes upward: as price rises, sellers offer more. The equilibrium price is where the quantity demanded equals the quantity supplied. If the price is above equilibrium there is a surplus, and sellers cut prices; if it is below equilibrium there is a shortage, and prices rise. A change in the price of the good itself moves along the curve, but a change in something else, such as consumer income or the price of a substitute, shifts the whole curve. If a new technology lowers production costs, the supply curve shifts right, lowering the equilibrium price and raising the equilibrium quantity. Price elasticity of demand measures how strongly quantity demanded responds to price: demand is elastic when the percentage change in quantity is larger than the percentage change in price, which tends to happen for goods with close substitutes and for luxuries, and inelastic for necessities such as insulin. A price ceiling set below equilibrium, such as rent control, causes a shortage, while a price floor set above equilibrium, such as a minimum wage above the market wage, causes a surplus of labour, that is, unemployment."),
    ("heart", "The heart has four chambers. The right atrium receives deoxygenated blood from the body through the vena cava and passes it to the right ventricle, which pumps it to the lungs through the pulmonary artery. Oxygenated blood returns through the pulmonary veins to the left atrium and passes to the left ventricle, whose thick muscular wall pumps blood to the whole body through the aorta. Valves keep blood moving one way: the tricuspid valve between the right atrium and ventricle, the mitral valve on the left, and the semilunar valves at the exits of the ventricles. The sinoatrial node, the heart's natural pacemaker, starts each beat with an electrical signal that spreads across the atria and, after a short delay at the atrioventricular node, to the ventricles. Arteries carry blood away from the heart under high pressure and have thick elastic walls; veins carry blood back at low pressure and have valves to prevent backflow; capillaries have walls one cell thick, which lets oxygen and nutrients diffuse into tissues. Blood pressure is written as systolic over diastolic, the pressure when the ventricles contract and when they relax, and a healthy reading is about 120 over 80 millimetres of mercury. Cardiac output equals heart rate multiplied by stroke volume, the volume pumped per beat."),
];

fn q(prompt: &str, answer: &str) -> ItemDraft {
    ItemDraft {
        prompt: prompt.into(),
        kind: Kind::Short {
            answers: vec![answer.into()],
        },
        explanation: None,
        tags: vec![],
    }
}

fn yes(llm: &dyn Llm, system: &str, user: String) -> Option<bool> {
    let r = llm
        .complete(&[Message::system(system), Message::user(user)])
        .ok()?
        .to_uppercase();
    if r.trim_start().starts_with("YES") {
        Some(true)
    } else if r.trim_start().starts_with("NO") {
        Some(false)
    } else {
        None
    }
}

fn pct(n: usize, d: usize) -> String {
    if d == 0 {
        "n/a".into()
    } else {
        format!("{:.0}% ({n}/{d})", 100.0 * n as f64 / d as f64)
    }
}

fn describe(i: &ItemDraft) -> String {
    format!(
        "Question: {}\nAnswer: {}",
        i.display_prompt(),
        i.canonical_answer()
    )
}

#[derive(Default)]
struct Tally {
    asked: usize,
    accepted: usize,
    malformed: usize,
    secs: f64,
    supported: (usize, usize),
    clear: (usize, usize),
    concept: usize,
    repeat_tag: usize,
    by_kind: [usize; 3],
    dup_pairs: usize,
    pairs: usize,
}

/// Part 1: writing questions from notes, six subjects, default style and each difficulty.
#[test]
#[ignore]
fn part1_writing_questions() {
    let llm = under_test();
    let rater = rater();
    let mut all = Tally::default();
    let mut by_level: Vec<(Difficulty, Vec<f64>)> = vec![
        (Difficulty::Easy, vec![]),
        (Difficulty::Medium, vec![]),
        (Difficulty::Hard, vec![]),
    ];
    for (name, text) in PASSAGES {
        let mut written: Vec<ItemDraft> = Vec::new();
        let runs: Vec<(Option<Difficulty>, usize)> = vec![
            (None, 4),
            (None, 4),
            (None, 4),
            (Some(Difficulty::Easy), 4),
            (Some(Difficulty::Medium), 4),
            (Some(Difficulty::Hard), 4),
        ];
        for (level, count) in runs {
            let mut cfg = GenerationConfig::default();
            if let Some(l) = level {
                cfg = cfg.with_style(&Style {
                    difficulty: vec![l],
                    types: vec![],
                });
            }
            let req = GenRequest {
                deck_name: name,
                existing: &written,
                misses: &[],
                count,
                notes: &[text.to_string()],
            };
            let t = Instant::now();
            let Ok(report) = generate(&llm, &req, &cfg) else {
                all.asked += count;
                continue;
            };
            all.secs += t.elapsed().as_secs_f64();
            all.accepted += report.accepted.len();
            all.malformed += report.malformed;
            all.asked += report.accepted.len() + report.rejected.len() + report.malformed;
            for d in &report.accepted {
                let ok = yes(&rater, "You check study questions against notes. Reply YES or NO only.", format!("Notes:\n{text}\n\n{}\n\nIs the answer correct according to the notes (stated in them or following directly from them)?", describe(d)));
                if let Some(v) = ok {
                    all.supported.1 += 1;
                    all.supported.0 += usize::from(v);
                }
                let ok = yes(&rater, "You check study questions. Reply YES or NO only.", format!("{}\n\nIs this question clear and unambiguous, answerable without seeing the notes' wording, with one reasonable correct answer?", describe(d)));
                if let Some(v) = ok {
                    all.clear.1 += 1;
                    all.clear.0 += usize::from(v);
                }
                all.concept += usize::from(d.tags.iter().any(|t| t.starts_with("concept:")));
                all.repeat_tag += usize::from(d.tags.iter().any(|t| t.starts_with("repeat:")));
                all.by_kind[match d.kind {
                    Kind::Short { .. } => 0,
                    Kind::Cloze => 1,
                    Kind::Choice { .. } => 2,
                }] += 1;
                if let Some(l) = level {
                    let r = rater
                        .complete(&[
                            Message::system("Rate how hard a study question is for a student who has read the notes: 1 = trivial recall of one stated fact, 3 = needs understanding of why or how, 5 = needs applying, comparing or combining several facts. Reply with one digit only."),
                            Message::user(describe(d)),
                        ])
                        .ok()
                        .and_then(|r| r.chars().find(|c| ('1'..='5').contains(c)))
                        .and_then(|c| c.to_digit(10));
                    if let (Some(r), Some(e)) = (r, by_level.iter_mut().find(|(x, _)| *x == l)) {
                        e.1.push(f64::from(r));
                    }
                }
            }
            written.extend(report.accepted);
        }
        for i in 0..written.len() {
            for j in i + 1..written.len() {
                all.pairs += 1;
                all.dup_pairs += usize::from(similarity(&written[i], &written[j]) >= 0.6);
            }
        }
        println!("  {name}: {} questions", written.len());
    }
    println!(
        "\n== PART 1: writing questions ({}) ==",
        std::env::var("MENO_MODEL").unwrap_or_default()
    );
    println!(
        "yield: {} of {} candidates kept = {}",
        all.accepted,
        all.asked,
        pct(all.accepted, all.asked)
    );
    println!("malformed candidates: {}", all.malformed);
    println!(
        "seconds per kept question: {:.1}",
        all.secs / all.accepted.max(1) as f64
    );
    println!(
        "answer supported by the notes (rated by another model): {}",
        pct(all.supported.0, all.supported.1)
    );
    println!(
        "clear and unambiguous (rated by another model): {}",
        pct(all.clear.0, all.clear.1)
    );
    println!("topic tag present: {}", pct(all.concept, all.accepted));
    println!(
        "rote/conceptual tag present: {}",
        pct(all.repeat_tag, all.accepted)
    );
    println!(
        "kinds: short {} / cloze {} / choice {}",
        all.by_kind[0], all.by_kind[1], all.by_kind[2]
    );
    println!(
        "near-duplicate pairs within a subject: {}",
        pct(all.dup_pairs, all.pairs)
    );
    for (l, v) in &by_level {
        let mean = v.iter().sum::<f64>() / v.len().max(1) as f64;
        println!(
            "blind difficulty when {l:?} was asked: mean {mean:.2} over {} questions",
            v.len()
        );
    }
}

/// Part 2: variants of a missed question: same fact, different words.
#[test]
#[ignore]
fn part2_variants_of_misses() {
    let llm = under_test();
    let rater = rater();
    let misses: [(usize, &str, &str); 12] = [
        (0, "Where does the Calvin cycle take place?", "The stroma"),
        (0, "What enzyme fixes carbon dioxide into sugar?", "Rubisco"),
        (
            1,
            "What is the final electron acceptor in respiration?",
            "Oxygen",
        ),
        (
            1,
            "How many ATP does fermentation yield per glucose?",
            "Two",
        ),
        (
            2,
            "What did the tribunes of the plebs have the power to do?",
            "Veto actions that harmed plebeians",
        ),
        (
            2,
            "What was Rome's first written law code?",
            "The Twelve Tables",
        ),
        (
            3,
            "What does doubling speed do to kinetic energy?",
            "It quadruples it",
        ),
        (
            3,
            "Why do action-reaction pairs never cancel?",
            "They act on different objects",
        ),
        (
            4,
            "What does a price ceiling below equilibrium cause?",
            "A shortage",
        ),
        (
            4,
            "What shifts the whole demand curve?",
            "A change in something other than the good's own price",
        ),
        (5, "What starts each heartbeat?", "The sinoatrial node"),
        (
            5,
            "What is cardiac output?",
            "Heart rate times stroke volume",
        ),
    ];
    let (mut asked, mut accepted, mut same, mut rated, mut copies, mut tagged) = (0, 0, 0, 0, 0, 0);
    let mut sims = Vec::new();
    for (p, question, answer) in misses {
        let miss = q(question, answer);
        let text = PASSAGES[p].1.to_string();
        let req = GenRequest {
            deck_name: PASSAGES[p].0,
            existing: std::slice::from_ref(&miss),
            misses: std::slice::from_ref(&miss),
            count: 3,
            notes: &[text],
        };
        let Ok(rep) = generate(&llm, &req, &GenerationConfig::default()) else {
            asked += 3;
            continue;
        };
        asked += rep.accepted.len() + rep.rejected.len() + rep.malformed;
        accepted += rep.accepted.len();
        for d in &rep.accepted {
            let s = similarity(d, &miss);
            sims.push(s);
            copies += usize::from(s >= 0.6);
            tagged += usize::from(d.tags.iter().any(|t| t.starts_with("concept:")));
            if let Some(v) = yes(&rater, "You compare two study questions. Reply YES or NO only.", format!("Question A: {question} (answer: {answer})\nQuestion B: {}\n\nDo A and B test the same fact or idea, so that knowing one helps with the other?", describe(d))) {
                rated += 1;
                same += usize::from(v);
            }
        }
    }
    println!(
        "\n== PART 2: variants of a missed question ({}) ==",
        std::env::var("MENO_MODEL").unwrap_or_default()
    );
    println!("yield: {}", pct(accepted, asked));
    println!(
        "on the same fact as the miss (rated by another model): {}",
        pct(same, rated)
    );
    println!(
        "near-copies of the miss (similarity >= 0.6): {}",
        pct(copies, accepted)
    );
    println!(
        "mean similarity to the miss: {:.2}",
        sims.iter().sum::<f64>() / sims.len().max(1) as f64
    );
    println!("topic tag present: {}", pct(tagged, accepted));
}

/// Part 3: judging and explaining, against hand-written ground truth.
#[test]
#[ignore]
fn part3_judging_and_explaining() {
    let llm = under_test();
    // (passage, question, reference, learner's answer, is it right?)
    let cases: Vec<(usize, &str, &str, &str, bool)> = vec![
        (
            0,
            "Where does the Calvin cycle take place in a chloroplast?",
            "The stroma",
            "in the fluid inside the chloroplast, outside the thylakoids",
            true,
        ),
        (
            0,
            "What enzyme fixes carbon dioxide into sugar?",
            "Rubisco",
            "RuBisCO",
            true,
        ),
        (
            1,
            "What is the net ATP gain from glycolysis?",
            "Two",
            "2 ATP",
            true,
        ),
        (
            2,
            "What could the tribunes of the plebs do?",
            "Veto actions that harmed plebeians",
            "block laws that hurt the common people",
            true,
        ),
        (
            2,
            "Who became the first Roman emperor?",
            "Octavian, as Augustus",
            "Augustus",
            true,
        ),
        (
            2,
            "What event began the civil war that ended the Republic?",
            "Caesar crossing the Rubicon",
            "Julius Caesar marching his army across the Rubicon river in 49 BC",
            true,
        ),
        (
            3,
            "What does the second law say net force equals?",
            "Mass times acceleration",
            "m times a",
            true,
        ),
        (
            3,
            "What happens to kinetic energy when speed doubles?",
            "It quadruples",
            "it becomes four times larger",
            true,
        ),
        (
            3,
            "Why do action and reaction forces never cancel?",
            "They act on different objects",
            "because each force is applied to a separate body",
            true,
        ),
        (
            4,
            "What is the equilibrium price?",
            "Where quantity demanded equals quantity supplied",
            "where the amount buyers want equals what sellers offer",
            true,
        ),
        (
            4,
            "What does a price ceiling below equilibrium cause?",
            "A shortage",
            "not enough of the good to go round",
            true,
        ),
        (
            4,
            "Which curve shifts when consumer income changes?",
            "The demand curve",
            "demand",
            true,
        ),
        (
            5,
            "Which chamber pumps blood to the whole body?",
            "The left ventricle",
            "left ventricle of the heart",
            true,
        ),
        (
            5,
            "What is the heart's natural pacemaker?",
            "The sinoatrial node",
            "SA node",
            true,
        ),
        (
            5,
            "What is cardiac output?",
            "Heart rate times stroke volume",
            "beats per minute multiplied by the volume pumped per beat",
            true,
        ),
        (
            5,
            "Why do veins have valves?",
            "To prevent backflow",
            "so blood can't flow backwards",
            true,
        ),
        (
            0,
            "What do plants lose through open stomata?",
            "Water vapour",
            "water",
            true,
        ),
        (
            2,
            "What was Rome's first written law code called?",
            "The Twelve Tables",
            "12 Tables",
            true,
        ),
        (
            1,
            "What is the final electron acceptor in respiration?",
            "Oxygen",
            "O2",
            true,
        ),
        (
            0,
            "What do plants do on hot, dry days to save water?",
            "Close their stomata",
            "shut the pores on their leaves",
            true,
        ),
        (
            0,
            "Where does the Calvin cycle take place?",
            "The stroma",
            "the thylakoid membranes",
            false,
        ),
        (
            0,
            "What enzyme fixes carbon dioxide into sugar?",
            "Rubisco",
            "ATP synthase",
            false,
        ),
        (
            1,
            "What is the net ATP gain from glycolysis?",
            "Two",
            "thirty",
            false,
        ),
        (
            2,
            "What could the tribunes of the plebs do?",
            "Veto actions that harmed plebeians",
            "they commanded the army",
            false,
        ),
        (
            2,
            "Who became the first Roman emperor?",
            "Octavian, as Augustus",
            "Julius Caesar",
            false,
        ),
        (
            2,
            "What event began the civil war that ended the Republic?",
            "Caesar crossing the Rubicon",
            "the destruction of Carthage",
            false,
        ),
        (
            3,
            "What does the second law say net force equals?",
            "Mass times acceleration",
            "mass times velocity",
            false,
        ),
        (
            3,
            "What happens to kinetic energy when speed doubles?",
            "It quadruples",
            "it doubles",
            false,
        ),
        (
            3,
            "Why do action and reaction forces never cancel?",
            "They act on different objects",
            "because the two forces are unequal",
            false,
        ),
        (
            4,
            "What is the equilibrium price?",
            "Where quantity demanded equals quantity supplied",
            "the highest price sellers will accept",
            false,
        ),
        (
            4,
            "What does a price ceiling below equilibrium cause?",
            "A shortage",
            "a surplus",
            false,
        ),
        (
            4,
            "Which curve shifts when consumer income changes?",
            "The demand curve",
            "the supply curve",
            false,
        ),
        (
            5,
            "Which chamber pumps blood to the whole body?",
            "The left ventricle",
            "the right ventricle",
            false,
        ),
        (
            5,
            "What is the heart's natural pacemaker?",
            "The sinoatrial node",
            "the atrioventricular node",
            false,
        ),
        (
            5,
            "What is cardiac output?",
            "Heart rate times stroke volume",
            "blood pressure divided by heart rate",
            false,
        ),
        (
            5,
            "Why do veins have valves?",
            "To prevent backflow",
            "to make blood flow faster",
            false,
        ),
        (
            0,
            "What do plants lose through open stomata?",
            "Water vapour",
            "carbon dioxide",
            false,
        ),
        (
            2,
            "What was Rome's first written law code called?",
            "The Twelve Tables",
            "the Magna Carta",
            false,
        ),
        (
            1,
            "What is the final electron acceptor in respiration?",
            "Oxygen",
            "glucose",
            false,
        ),
        (
            0,
            "What do plants do on hot, dry days to save water?",
            "Close their stomata",
            "open their stomata wider",
            false,
        ),
        (
            1,
            "What is the net ATP gain from glycolysis?",
            "Two",
            "some",
            false,
        ),
    ];
    let (mut right_n, mut wrong_n) = (0, 0);
    let (mut j_right, mut j_wrong, mut e_right, mut e_wrong_accepted) = (0, 0, 0, 0);
    let (mut j_secs, mut e_secs, mut j_fail, mut preamble) = (0.0, 0.0, 0, 0);
    for (p, qs, reference, given, is_right) in &cases {
        let item = q(qs, reference);
        let t = Instant::now();
        let v = judge_answer(&llm, &item, given);
        j_secs += t.elapsed().as_secs_f64();
        let said_right = match v {
            Ok(v) => v == Verdict::Correct,
            Err(_) => {
                j_fail += 1;
                false
            }
        };
        let t = Instant::now();
        let why = explain_wrong(&llm, &item, given, Some(PASSAGES[*p].1)).unwrap_or_default();
        e_secs += t.elapsed().as_secs_f64();
        let agrees = explainer_says_correct(&why);
        if *is_right {
            right_n += 1;
            j_right += usize::from(said_right);
            e_right += usize::from(agrees);
        } else {
            wrong_n += 1;
            j_wrong += usize::from(!said_right);
            e_wrong_accepted += usize::from(agrees);
            preamble += usize::from(why.to_lowercase().starts_with("wrong") || why.len() > 400);
        }
        if said_right != *is_right {
            println!(
                "  judge disagreed with the label: {given:?} for {qs:?} (label right={is_right})"
            );
        }
    }
    println!(
        "\n== PART 3: judging and explaining ({}) ==",
        std::env::var("MENO_MODEL").unwrap_or_default()
    );
    println!(
        "judge: right-but-different answers accepted {}",
        pct(j_right, right_n)
    );
    println!("judge: wrong answers rejected {}", pct(j_wrong, wrong_n));
    println!(
        "judge: failures {j_fail}; {:.2}s per call",
        j_secs / cases.len() as f64
    );
    println!(
        "explainer: right answers it recognised as right {}",
        pct(e_right, right_n)
    );
    println!(
        "explainer: wrong answers it wrongly called right {}",
        pct(e_wrong_accepted, wrong_n)
    );
    println!("explainer: {:.2}s per call; replies over 400 chars or opening with a bare WRONG: {preamble}", e_secs / cases.len() as f64);
    let _ = HashSet::<u8>::new();
}
