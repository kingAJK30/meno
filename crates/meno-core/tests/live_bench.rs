//! The large model benchmark: is a smaller model good enough to be the default?
//! Ignored by default; it needs a local Ollama. Run each part once per model:
//!
//! ```text
//! MENO_MODEL=qwen3.5:4b cargo test -p meno-core --test live_bench -- --ignored --nocapture --test-threads=1
//! ```
//!
//! Parts (run one with its name, e.g. `judge`):
//!   judge        420 hand-labelled answers: does the model accept right ones and reject wrong ones,
//!                as the answer judge and as the "second look" explainer? (ground truth, no rater)
//!   explain      quality of the explanations of wrong and right answers (rated by another model)
//!   generation   questions written from 13 passages at three difficulties (rated by `rate`)
//!   variants     new questions about a fact the learner missed (rated by `rate`)
//!   tutor        rewording an unclear question; answering a follow-up (rated by another model)
//!   rate         a rater (MENO_RATER) scores what `generation` and `variants` wrote
//!   report       side-by-side tables for MENO_MODELS with confidence intervals
//!
//! Environment: MENO_MODEL (under test), MENO_RATER (default qwen3.5:9b, never the model under
//! test), MENO_MODELS (for `report`), MENO_OUT (default target/bench), MENO_BASE_URL.
//! Results are written to <out>/<model>/ so a long run can be resumed and compared afterwards.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::PathBuf;
use std::time::Instant;

use meno_core::config::{Difficulty, GenerationConfig, LlmConfig, Style};
use meno_core::generate::{
    answer_followup, explain_right, explain_wrong, explainer_says_correct, generate, judge_answer,
    reword_question, similarity, GenRequest,
};
use meno_core::grade::Verdict;
use meno_core::llm::{Llm, Message, OpenAiClient};
use meno_core::model::{ItemDraft, Kind};

// ------------------------------------------------------------------ plumbing

fn client(model: &str, temperature: f32) -> OpenAiClient {
    let mut cfg = LlmConfig {
        timeout_secs: 900,
        model: model.into(),
        temperature,
        ..Default::default()
    };
    if let Ok(u) = std::env::var("MENO_BASE_URL") {
        cfg.base_url = u;
    }
    OpenAiClient::new(cfg)
}

fn model_name() -> String {
    std::env::var("MENO_MODEL").unwrap_or_else(|_| "qwen3:8b".into())
}

/// The model under test, at the temperature the app uses.
fn under_test() -> OpenAiClient {
    client(&model_name(), 0.7)
}

fn rater_name() -> String {
    std::env::var("MENO_RATER").unwrap_or_else(|_| "qwen3.5:9b".into())
}

/// The rater answers the same way every time.
fn rater() -> OpenAiClient {
    client(&rater_name(), 0.0)
}

fn tag(model: &str) -> String {
    model.replace([':', '/'], "_")
}

fn out_dir(model: &str) -> PathBuf {
    let base = std::env::var("MENO_OUT").map_or_else(
        |_| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/bench"),
        PathBuf::from,
    );
    let dir = base.join(tag(model));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn flat(s: &str) -> String {
    s.replace(['\t', '\n', '\r'], " ")
}

fn write_tsv(model: &str, name: &str, rows: &[Vec<String>]) {
    let mut text = String::new();
    for r in rows {
        text.push_str(&r.iter().map(|c| flat(c)).collect::<Vec<_>>().join("\t"));
        text.push('\n');
    }
    std::fs::write(out_dir(model).join(name), text).unwrap();
}

fn read_tsv(model: &str, name: &str) -> Vec<Vec<String>> {
    std::fs::read_to_string(out_dir(model).join(name))
        .unwrap_or_default()
        .lines()
        .map(|l| l.split('\t').map(str::to_string).collect())
        .collect()
}

/// A number worth comparing between models: `k/n` for a proportion, or plain text.
fn put(model: &str, key: &str, value: String) {
    use std::io::Write;
    let mut f = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(out_dir(model).join("summary.tsv"))
        .unwrap();
    writeln!(f, "{key}\t{value}").unwrap();
}

fn ratio(k: usize, n: usize) -> String {
    format!("{k}/{n}")
}

fn pct(k: usize, n: usize) -> String {
    if n == 0 {
        "n/a".into()
    } else {
        let (lo, hi) = wilson(k, n);
        format!(
            "{:5.1}% ({k}/{n}; 95% CI {:.1}-{:.1})",
            100.0 * k as f64 / n as f64,
            100.0 * lo,
            100.0 * hi
        )
    }
}

/// Wilson 95% interval for a proportion.
fn wilson(k: usize, n: usize) -> (f64, f64) {
    if n == 0 {
        return (0.0, 1.0);
    }
    let (k, n) = (k as f64, n as f64);
    let z = 1.96_f64;
    let p = k / n;
    let d = 1.0 + z * z / n;
    let c = p + z * z / (2.0 * n);
    let h = z * (p * (1.0 - p) / n + z * z / (4.0 * n * n)).sqrt();
    ((c - h) / d, (c + h) / d)
}

/// Exact two-sided McNemar p-value from the discordant pairs.
fn mcnemar(b: usize, c: usize) -> f64 {
    let n = b + c;
    if n == 0 {
        return 1.0;
    }
    let k = b.min(c);
    let mut term = (0.5_f64).powi(n as i32); // C(n,0) / 2^n
    let mut sum = term;
    for i in 1..=k {
        term *= (n - i + 1) as f64 / i as f64;
        sum += term;
    }
    (2.0 * sum).min(1.0)
}

fn percentile(v: &mut [f64], p: f64) -> f64 {
    if v.is_empty() {
        return 0.0;
    }
    v.sort_by(|a, b| a.partial_cmp(b).unwrap());
    v[((v.len() - 1) as f64 * p).round() as usize]
}

fn yes(llm: &dyn Llm, system: &str, user: String) -> Option<bool> {
    let r = llm
        .complete(&[Message::system(system), Message::user(user)])
        .ok()?
        .to_uppercase();
    let r = r.trim_start();
    if r.starts_with("YES") {
        Some(true)
    } else if r.starts_with("NO") {
        Some(false)
    } else {
        None
    }
}

fn describe(question: &str, answer: &str) -> String {
    format!("Question: {question}\nAnswer: {answer}")
}

fn short(prompt: &str, answer: &str) -> ItemDraft {
    ItemDraft {
        prompt: prompt.into(),
        kind: Kind::Short {
            answers: vec![answer.into()],
        },
        explanation: None,
        tags: vec![],
    }
}

fn sentences(s: &str) -> usize {
    let cs: Vec<char> = s.chars().collect();
    (0..cs.len())
        .filter(|&i| {
            matches!(cs[i], '.' | '!' | '?') && cs.get(i + 1).is_none_or(|c| c.is_whitespace())
        })
        .count()
        .max(usize::from(!s.trim().is_empty()))
}

// ------------------------------------------------------------------ data

struct Case {
    passage: String,
    question: String,
    reference: String,
    cat: String, // "+p" "+t" "-c" "-p" "-v"
    given: String,
    right: bool,
}

fn passages() -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    for line in include_str!("data/bench_passages.txt").lines() {
        if let Some(name) = line.strip_prefix("## ") {
            out.push((name.trim().to_string(), String::new()));
        } else if !line.trim().is_empty() {
            out.last_mut().unwrap().1 = line.trim().to_string();
        }
    }
    out
}

fn passage_text(name: &str) -> String {
    passages()
        .into_iter()
        .find(|(n, _)| n == name)
        .unwrap_or_else(|| panic!("no passage {name}"))
        .1
}

fn cases() -> Vec<Case> {
    let (mut passage, mut q, mut a) = (String::new(), String::new(), String::new());
    let mut out = Vec::new();
    for line in include_str!("data/bench_judge.txt").lines() {
        if line.starts_with('#') || line.trim().is_empty() {
            continue;
        }
        if let Some(p) = line.strip_prefix("== ") {
            passage = p.trim().into();
        } else if let Some(x) = line.strip_prefix("Q: ") {
            q = x.trim().into();
        } else if let Some(x) = line.strip_prefix("A: ") {
            a = x.trim().into();
        } else if line.len() > 4 && matches!(&line[..1], "+" | "-") && &line[2..4] == ": " {
            out.push(Case {
                passage: passage.clone(),
                question: q.clone(),
                reference: a.clone(),
                cat: line[..2].into(),
                given: line[4..].trim().into(),
                right: line.starts_with('+'),
            });
        } else {
            panic!("bad line in bench_judge.txt: {line}");
        }
    }
    out
}

/// Every distinct fact, in file order.
fn facts() -> Vec<(String, String, String)> {
    let mut out: Vec<(String, String, String)> = Vec::new();
    for c in cases() {
        let f = (c.passage, c.question, c.reference);
        if !out.contains(&f) {
            out.push(f);
        }
    }
    out
}

fn cat_name(c: &str) -> &'static str {
    match c {
        "+p" => "right, other words",
        "+t" => "right, terse or typo",
        "-c" => "wrong, near-miss",
        "-p" => "wrong, partial",
        "-v" => "wrong, vague",
        _ => "?",
    }
}

const CATS: [&str; 5] = ["+p", "+t", "-c", "-p", "-v"];

// ------------------------------------------------------------------ judge

/// Ground truth: 420 labelled answers. Used as the app uses them: the judge decides an
/// ambiguous answer; the explainer takes a second look at one marked wrong.
#[test]
#[ignore]
fn judge() {
    let m = model_name();
    let llm = under_test();
    let all = cases();
    let mut rows = Vec::new();
    let stride: usize = std::env::var("MENO_STRIDE")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(1);
    for (i, c) in all.iter().enumerate().filter(|(i, _)| i % stride == 0) {
        let item = short(&c.question, &c.reference);
        let mut j = Vec::new();
        for _ in 0..2 {
            let t = Instant::now();
            let v = judge_answer(&llm, &item, &c.given);
            let ms = t.elapsed().as_secs_f64() * 1000.0;
            j.push((
                match v {
                    Ok(Verdict::Correct) => "1",
                    Ok(_) => "0",
                    Err(_) => "E",
                },
                ms,
            ));
        }
        let t = Instant::now();
        let why = explain_wrong(&llm, &item, &c.given, Some(&passage_text(&c.passage)));
        let e_ms = t.elapsed().as_secs_f64() * 1000.0;
        let (e, reply) = match &why {
            Ok(r) => (if explainer_says_correct(r) { "1" } else { "0" }, r.clone()),
            Err(e) => ("E", e.to_string()),
        };
        rows.push(vec![
            i.to_string(),
            c.passage.clone(),
            c.cat.clone(),
            usize::from(c.right).to_string(),
            j[0].0.into(),
            format!("{:.0}", j[0].1),
            j[1].0.into(),
            format!("{:.0}", j[1].1),
            e.into(),
            format!("{e_ms:.0}"),
            reply,
        ]);
        if i % 50 == 49 {
            println!("  judged {} of {}", i + 1, all.len());
        }
    }
    write_tsv(&m, "judge.tsv", &rows);
    summarise_judge(&m);
}

fn summarise_judge(m: &str) {
    let rows = read_tsv(m, "judge.tsv");
    println!("\n== JUDGE and SECOND LOOK ({m}) ==");
    // verdict columns: judge trial 0 = 4, trial 1 = 6, explainer = 8
    for (name, col) in [("judge", 4), ("explainer", 8)] {
        let ok = |r: &Vec<String>, col: usize| r[col] == r[3]; // verdict equals label
        let (mut k, mut n, mut rk, mut rn, mut wk, mut wn, mut errs) = (0, 0, 0, 0, 0, 0, 0);
        for r in &rows {
            n += 1;
            k += usize::from(ok(r, col));
            errs += usize::from(r[col] == "E");
            if r[3] == "1" {
                rn += 1;
                rk += usize::from(ok(r, col));
            } else {
                wn += 1;
                wk += usize::from(ok(r, col));
            }
        }
        println!("{name}: accuracy {}", pct(k, n));
        println!(
            "{name}:   accepts right answers {}\n{name}:   rejects wrong answers {}",
            pct(rk, rn),
            pct(wk, wn)
        );
        println!("{name}: failed calls {errs}");
        put(m, &format!("{name}.accuracy"), ratio(k, n));
        put(m, &format!("{name}.accepts_right"), ratio(rk, rn));
        put(m, &format!("{name}.rejects_wrong"), ratio(wk, wn));
        put(m, &format!("{name}.failed_calls"), errs.to_string());
        for c in CATS {
            let sub: Vec<_> = rows.iter().filter(|r| r[2] == c).collect();
            let k = sub.iter().filter(|r| ok(r, col)).count();
            println!("{name}:     {:<22} {}", cat_name(c), pct(k, sub.len()));
            put(m, &format!("{name}.cat{c}"), ratio(k, sub.len()));
        }
    }
    // Run-to-run consistency of the judge at temperature 0.7, and its accuracy on the second run.
    let same = rows.iter().filter(|r| r[4] == r[6]).count();
    let k1 = rows.iter().filter(|r| r[6] == r[3]).count();
    println!(
        "judge: same verdict on a repeat {}; accuracy on the repeat {}",
        pct(same, rows.len()),
        pct(k1, rows.len())
    );
    put(m, "judge.repeat_agreement", ratio(same, rows.len()));
    put(m, "judge.accuracy_repeat", ratio(k1, rows.len()));
    let mut lat: Vec<f64> = rows
        .iter()
        .flat_map(|r| {
            [
                r[5].parse::<f64>().unwrap_or(0.0),
                r[7].parse().unwrap_or(0.0),
            ]
        })
        .collect();
    let mut elat: Vec<f64> = rows.iter().map(|r| r[9].parse().unwrap_or(0.0)).collect();
    println!(
        "judge latency ms: median {:.0}, p95 {:.0}; explainer ms: median {:.0}, p95 {:.0}",
        percentile(&mut lat, 0.5),
        percentile(&mut lat, 0.95),
        percentile(&mut elat, 0.5),
        percentile(&mut elat, 0.95)
    );
    put(
        m,
        "judge.ms_median",
        format!("{:.0}", percentile(&mut lat, 0.5)),
    );
    put(
        m,
        "judge.ms_p95",
        format!("{:.0}", percentile(&mut lat, 0.95)),
    );
    put(
        m,
        "explainer.ms_median",
        format!("{:.0}", percentile(&mut elat, 0.5)),
    );
    put(
        m,
        "explainer.ms_p95",
        format!("{:.0}", percentile(&mut elat, 0.95)),
    );
    // The pipeline as the app runs it: a wrong mark is undone if the explainer says CORRECT.
    // Disagreements worth reading:
    let mut shown = 0;
    for r in &rows {
        if r[4] != r[3] && shown < 25 {
            let c = &cases()[r[0].parse::<usize>().unwrap()];
            println!(
                "  judge wrong ({}): {:?} for {:?} (reference {:?})",
                cat_name(&r[2]),
                c.given,
                c.question,
                c.reference
            );
            shown += 1;
        }
    }
}

// ------------------------------------------------------------------ explanations

/// How good are the explanations: accurate, specific, short? Rated by another model.
#[test]
#[ignore]
fn explain() {
    let m = model_name();
    let llm = under_test();
    let rater = rater();
    let all = cases();
    let mut rows = Vec::new();
    // Wrong answers (every other one): is the explanation right about the mistake?
    let (mut w_n, mut w_acc, mut w_spec, mut w_long, mut w_empty) = (0, (0, 0), (0, 0), 0, 0);
    // Right answers (every other one): does it say why, correctly?
    let (mut r_n, mut r_acc, mut r_why, mut r_long) = (0, (0, 0), (0, 0), 0);
    for (i, c) in all.iter().enumerate().filter(|(i, _)| i % 2 == 0) {
        let item = short(&c.question, &c.reference);
        let notes = passage_text(&c.passage);
        if c.right {
            let Ok(text) = explain_right(&llm, &item, &c.given, Some(&notes)) else {
                r_n += 1;
                continue;
            };
            r_n += 1;
            r_long += usize::from(sentences(&text) > 3);
            let ctx = format!("Notes:\n{notes}\n\n{}\nLearner's (correct) answer: {}\nTutor's explanation of why it is right: {text}", describe(&c.question, &c.reference), c.given);
            if let Some(v) = yes(&rater, "You check a tutor's explanation. Reply YES or NO only.", format!("{ctx}\n\nIs everything the tutor says true according to the notes and the reference answer (no wrong or invented facts)?")) {
                r_acc.1 += 1;
                r_acc.0 += usize::from(v);
            }
            if let Some(v) = yes(&rater, "You check a tutor's explanation. Reply YES or NO only.", format!("{ctx}\n\nDoes the explanation give a reason or idea behind the answer, rather than only repeating the answer?")) {
                r_why.1 += 1;
                r_why.0 += usize::from(v);
            }
            rows.push(vec![i.to_string(), "right".into(), text]);
        } else {
            w_n += 1;
            let Ok(text) = explain_wrong(&llm, &item, &c.given, Some(&notes)) else {
                w_empty += 1;
                continue;
            };
            if explainer_says_correct(&text) {
                // The model took a wrong answer for right: counted under the judge, nothing to rate.
                rows.push(vec![i.to_string(), "wrong-called-correct".into(), text]);
                continue;
            }
            w_long += usize::from(sentences(&text) > 3);
            let ctx = format!("Notes:\n{notes}\n\n{}\nThe learner's answer (which is wrong): {}\nTutor's explanation: {text}", describe(&c.question, &c.reference), c.given);
            if let Some(v) = yes(&rater, "You check a tutor's explanation. Reply YES or NO only.", format!("{ctx}\n\nIs everything the tutor says true according to the notes and the reference answer (no wrong or invented facts, and it does not say the learner was right)?")) {
                w_acc.1 += 1;
                w_acc.0 += usize::from(v);
            }
            if let Some(v) = yes(&rater, "You check a tutor's explanation. Reply YES or NO only.", format!("{ctx}\n\nDoes the explanation address this learner's particular mistake, not just state the right answer?")) {
                w_spec.1 += 1;
                w_spec.0 += usize::from(v);
            }
            rows.push(vec![i.to_string(), "wrong".into(), text]);
        }
        if rows.len() % 40 == 0 {
            println!("  explained {}", rows.len());
        }
    }
    write_tsv(&m, "explain.tsv", &rows);
    println!("\n== EXPLANATIONS ({m}; rated by {}) ==", rater_name());
    println!(
        "wrong answers: explanation true to the notes {}",
        pct(w_acc.0, w_acc.1)
    );
    println!(
        "wrong answers: addresses this mistake {}",
        pct(w_spec.0, w_spec.1)
    );
    println!(
        "wrong answers: over 3 sentences {} of {}; failed {w_empty} (of {w_n} tried)",
        w_long, w_acc.1
    );
    println!(
        "right answers: explanation true to the notes {}",
        pct(r_acc.0, r_acc.1)
    );
    println!(
        "right answers: gives the reason, not a repeat {}",
        pct(r_why.0, r_why.1)
    );
    println!(
        "right answers: over 3 sentences {} of {} (of {r_n} tried)",
        r_long, r_acc.1
    );
    put(&m, "explain_wrong.true", ratio(w_acc.0, w_acc.1));
    put(&m, "explain_wrong.specific", ratio(w_spec.0, w_spec.1));
    put(&m, "explain_wrong.too_long", ratio(w_long, w_acc.1));
    put(&m, "explain_right.true", ratio(r_acc.0, r_acc.1));
    put(&m, "explain_right.gives_reason", ratio(r_why.0, r_why.1));
    put(&m, "explain_right.too_long", ratio(r_long, r_acc.1));
}

// ------------------------------------------------------------------ generation

fn level_name(l: Option<Difficulty>) -> &'static str {
    match l {
        None => "default",
        Some(Difficulty::Easy) => "easy",
        Some(Difficulty::Medium) => "medium",
        Some(Difficulty::Hard) => "hard",
    }
}

fn kind_name(k: &Kind) -> &'static str {
    match k {
        Kind::Short { .. } => "short",
        Kind::Cloze => "cloze",
        Kind::Choice { .. } => "choice",
    }
}

fn spanish(s: &str) -> bool {
    let l = format!(" {} ", s.to_lowercase());
    let es = l.contains('¿')
        || l.contains('ñ')
        || [
            " el ", " la ", " de ", " en ", " qué ", " quién ", " los ", " fue ",
        ]
        .iter()
        .any(|w| l.contains(w));
    let en = [
        " the ", " of ", " is ", " what ", " which ", " who ", " was ",
    ]
    .iter()
    .any(|w| l.contains(w));
    es && !en
}

/// Writing questions from notes: yield, speed, malformed output, variety, tags, steering.
#[test]
#[ignore]
fn generation() {
    let m = model_name();
    let llm = under_test();
    let runs: [(Option<Difficulty>, usize); 6] = [
        (None, 4),
        (None, 4),
        (None, 4),
        (Some(Difficulty::Easy), 4),
        (Some(Difficulty::Medium), 4),
        (Some(Difficulty::Hard), 4),
    ];
    let (mut asked, mut kept, mut malformed, mut calls, mut failed_calls) = (0, 0, 0, 0, 0);
    let (mut secs, mut concept, mut repeat_tag) = (0.0, 0, 0);
    let (mut kinds, mut dup_pairs, mut pairs, mut leak) = ([0usize; 3], 0, 0, 0);
    let (mut es_n, mut es_ok) = (0, 0);
    let mut rows = Vec::new();
    let limit: usize = std::env::var("MENO_LIMIT_PASSAGES")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(usize::MAX);
    for (name, text) in passages().into_iter().take(limit) {
        let mut written: Vec<ItemDraft> = Vec::new();
        for (level, count) in runs {
            let mut cfg = GenerationConfig::default();
            if let Some(l) = level {
                cfg = cfg.with_style(&Style {
                    difficulty: vec![l],
                    types: vec![],
                });
            }
            let req = GenRequest {
                deck_name: &name,
                existing: &written,
                misses: &[],
                count,
                notes: std::slice::from_ref(&text),
            };
            let t = Instant::now();
            calls += 1;
            let Ok(rep) = generate(&llm, &req, &cfg) else {
                failed_calls += 1;
                asked += count;
                continue;
            };
            secs += t.elapsed().as_secs_f64();
            kept += rep.accepted.len();
            malformed += rep.malformed;
            asked += rep.accepted.len() + rep.rejected.len() + rep.malformed;
            for d in &rep.accepted {
                let prompt = d.display_prompt();
                let answer = d.canonical_answer();
                concept += usize::from(d.tags.iter().any(|t| t.starts_with("concept:")));
                repeat_tag += usize::from(d.tags.iter().any(|t| t.starts_with("repeat:")));
                kinds[match d.kind {
                    Kind::Short { .. } => 0,
                    Kind::Cloze => 1,
                    Kind::Choice { .. } => 2,
                }] += 1;
                // The answer given away inside the question (a cloze hides it, so skip those).
                if !matches!(d.kind, Kind::Cloze)
                    && answer.chars().count() > 3
                    && prompt.to_lowercase().contains(&answer.to_lowercase())
                {
                    leak += 1;
                }
                if name == "mexico" {
                    es_n += 1;
                    es_ok += usize::from(spanish(&format!("{prompt} {answer}")));
                }
                rows.push(vec![
                    name.clone(),
                    level_name(level).into(),
                    kind_name(&d.kind).into(),
                    prompt,
                    answer,
                    d.tags.join("|"),
                ]);
            }
            written.extend(rep.accepted);
        }
        for i in 0..written.len() {
            for j in i + 1..written.len() {
                pairs += 1;
                dup_pairs += usize::from(similarity(&written[i], &written[j]) >= 0.6);
            }
        }
        println!("  {name}: {} questions", written.len());
    }
    write_tsv(&m, "gen.tsv", &rows);
    println!("\n== GENERATION ({m}) ==");
    println!("kept {}", pct(kept, asked));
    println!("generate() calls that failed outright: {failed_calls} of {calls}");
    println!("malformed candidates: {malformed}");
    println!(
        "seconds per generate() call: {:.1}; per kept question: {:.1}",
        secs / calls.max(1) as f64,
        secs / kept.max(1) as f64
    );
    println!("topic tag present {}", pct(concept, kept));
    println!("rote/conceptual tag present {}", pct(repeat_tag, kept));
    println!(
        "kinds: short {} / cloze {} / choice {}",
        kinds[0], kinds[1], kinds[2]
    );
    println!(
        "near-duplicate pairs within a passage {}",
        pct(dup_pairs, pairs)
    );
    println!("answer visible in the question {}", pct(leak, kept));
    println!("Spanish passage answered in Spanish {}", pct(es_ok, es_n));
    put(&m, "gen.kept_of_candidates", ratio(kept, asked));
    put(&m, "gen.calls_failed", ratio(failed_calls, calls));
    put(&m, "gen.malformed", malformed.to_string());
    put(
        &m,
        "gen.sec_per_call",
        format!("{:.1}", secs / calls.max(1) as f64),
    );
    put(
        &m,
        "gen.sec_per_kept",
        format!("{:.1}", secs / kept.max(1) as f64),
    );
    put(&m, "gen.kept_total", kept.to_string());
    put(&m, "gen.topic_tag", ratio(concept, kept));
    put(&m, "gen.rote_tag", ratio(repeat_tag, kept));
    put(&m, "gen.near_duplicates", ratio(dup_pairs, pairs));
    put(&m, "gen.answer_in_question", ratio(leak, kept));
    put(&m, "gen.spanish_in_spanish", ratio(es_ok, es_n));
    put(
        &m,
        "gen.kind_short_cloze_choice",
        format!("{}/{}/{}", kinds[0], kinds[1], kinds[2]),
    );
}

// ------------------------------------------------------------------ variants

/// New questions about a fact the learner missed: same fact, different wording.
#[test]
#[ignore]
fn variants() {
    let m = model_name();
    let llm = under_test();
    let mut per_passage: BTreeMap<String, usize> = BTreeMap::new();
    let (mut asked, mut kept, mut copies, mut tagged, mut failed) = (0, 0, 0, 0, 0);
    let mut sims = Vec::new();
    let mut rows = Vec::new();
    for (passage, question, answer) in facts() {
        let n = per_passage.entry(passage.clone()).or_default();
        if *n >= 4 {
            continue;
        }
        *n += 1;
        let miss = short(&question, &answer);
        let req = GenRequest {
            deck_name: &passage,
            existing: std::slice::from_ref(&miss),
            misses: std::slice::from_ref(&miss),
            count: std::env::var("MENO_VARIANT_COUNT")
                .ok()
                .and_then(|v| v.parse().ok())
                .unwrap_or(3),
            notes: &[passage_text(&passage)],
        };
        let Ok(rep) = generate(&llm, &req, &GenerationConfig::default()) else {
            failed += 1;
            asked += 3;
            continue;
        };
        asked += rep.accepted.len() + rep.rejected.len() + rep.malformed;
        kept += rep.accepted.len();
        for d in &rep.accepted {
            let s = similarity(d, &miss);
            sims.push(s);
            copies += usize::from(s >= 0.6);
            tagged += usize::from(d.tags.iter().any(|t| t.starts_with("concept:")));
            rows.push(vec![
                passage.clone(),
                question.clone(),
                answer.clone(),
                d.display_prompt(),
                d.canonical_answer(),
                format!("{s:.2}"),
            ]);
        }
    }
    write_tsv(&m, "var.tsv", &rows);
    println!("\n== VARIANTS OF MISSES ({m}) ==");
    println!("kept {}", pct(kept, asked));
    println!("calls failed outright: {failed}");
    println!(
        "near-copies of the miss (similarity >= 0.6) {}",
        pct(copies, kept)
    );
    println!(
        "mean similarity to the miss: {:.2}",
        sims.iter().sum::<f64>() / sims.len().max(1) as f64
    );
    println!("topic tag present {}", pct(tagged, kept));
    put(&m, "var.kept_of_candidates", ratio(kept, asked));
    put(&m, "var.near_copies", ratio(copies, kept));
    put(&m, "var.topic_tag", ratio(tagged, kept));
}

// ------------------------------------------------------------------ rating

fn rater_file(base: &str) -> String {
    format!("{base}.rated_by_{}.tsv", tag(&rater_name()))
}

/// The rater scores what `generation` and `variants` wrote. Run it once per rater.
#[test]
#[ignore]
fn rate() {
    let m = model_name();
    let rater = rater();
    let rn = tag(&rater_name());
    // generation
    let gen = read_tsv(&m, "gen.tsv");
    let (mut sup, mut clr) = ((0, 0), (0, 0));
    let mut by_level: BTreeMap<String, Vec<f64>> = BTreeMap::new();
    let mut rows = Vec::new();
    for (i, r) in gen.iter().enumerate() {
        let (passage, level, prompt, answer) = (&r[0], &r[1], &r[3], &r[4]);
        let text = passage_text(passage);
        let d = describe(prompt, answer);
        let s = yes(&rater, "You check study questions against notes. Reply YES or NO only.", format!("Notes:\n{text}\n\n{d}\n\nIs the answer correct according to the notes (stated in them or following directly from them)?"));
        let c = yes(&rater, "You check study questions. Reply YES or NO only.", format!("{d}\n\nIs this question clear and unambiguous, answerable without seeing the notes' wording, with one reasonable correct answer?"));
        if let Some(v) = s {
            sup.1 += 1;
            sup.0 += usize::from(v);
        }
        if let Some(v) = c {
            clr.1 += 1;
            clr.0 += usize::from(v);
        }
        let diff = rater
            .complete(&[
                Message::system("Rate how hard a study question is for a student who has read the notes: 1 = trivial recall of one stated fact, 3 = needs understanding of why or how, 5 = needs applying, comparing or combining several facts. Reply with one digit only."),
                Message::user(d),
            ])
            .ok()
            .and_then(|r| r.chars().find(|c| ('1'..='5').contains(c)))
            .and_then(|c| c.to_digit(10));
        if let Some(x) = diff {
            by_level
                .entry(level.clone())
                .or_default()
                .push(f64::from(x));
        }
        rows.push(vec![
            i.to_string(),
            s.map_or("-".into(), |v| usize::from(v).to_string()),
            c.map_or("-".into(), |v| usize::from(v).to_string()),
            diff.map_or("-".into(), |v| v.to_string()),
        ]);
        if i % 50 == 49 {
            println!("  rated {} of {}", i + 1, gen.len());
        }
    }
    write_tsv(&m, &rater_file("gen"), &rows);
    // variants
    let var = read_tsv(&m, "var.tsv");
    let (mut same, mut vrows) = ((0, 0), Vec::new());
    for (i, r) in var.iter().enumerate() {
        let v = yes(&rater, "You compare two study questions. Reply YES or NO only.", format!("Question A: {} (answer: {})\nQuestion B: {}\n\nDo A and B test the same fact or idea, so that knowing one helps with the other?", r[1], r[2], describe(&r[3], &r[4])));
        if let Some(v) = v {
            same.1 += 1;
            same.0 += usize::from(v);
        }
        let ok = yes(
            &rater,
            "You check study questions against notes. Reply YES or NO only.",
            format!(
                "Notes:\n{}\n\n{}\n\nIs the answer correct according to the notes?",
                passage_text(&r[0]),
                describe(&r[3], &r[4])
            ),
        );
        vrows.push(vec![
            i.to_string(),
            v.map_or("-".into(), |v| usize::from(v).to_string()),
            ok.map_or("-".into(), |v| usize::from(v).to_string()),
        ]);
    }
    write_tsv(&m, &rater_file("var"), &vrows);
    let vsup = vrows.iter().filter(|r| r[2] == "1").count();
    let vn = vrows.iter().filter(|r| r[2] != "-").count();
    println!("\n== RATINGS of {m} by {} ==", rater_name());
    println!(
        "generation: answer supported by the notes {}",
        pct(sup.0, sup.1)
    );
    println!("generation: clear and unambiguous {}", pct(clr.0, clr.1));
    for (l, v) in &by_level {
        println!(
            "generation: blind difficulty when '{l}' was asked: mean {:.2} over {}",
            v.iter().sum::<f64>() / v.len().max(1) as f64,
            v.len()
        );
        put(
            &m,
            &format!("rate[{rn}].difficulty.{l}"),
            format!("{:.2}", v.iter().sum::<f64>() / v.len().max(1) as f64),
        );
    }
    println!(
        "variants: on the same fact as the miss {}",
        pct(same.0, same.1)
    );
    println!("variants: answer supported by the notes {}", pct(vsup, vn));
    put(
        &m,
        &format!("rate[{rn}].gen.supported"),
        ratio(sup.0, sup.1),
    );
    put(&m, &format!("rate[{rn}].gen.clear"), ratio(clr.0, clr.1));
    put(
        &m,
        &format!("rate[{rn}].var.same_fact"),
        ratio(same.0, same.1),
    );
    put(&m, &format!("rate[{rn}].var.supported"), ratio(vsup, vn));
}

// ------------------------------------------------------------------ tutor extras

/// Rewording an unclear question, and answering a learner's follow-up.
#[test]
#[ignore]
fn tutor() {
    let m = model_name();
    let llm = under_test();
    let rater = rater();
    let all = cases();
    let fl = facts();
    // Reword: every other fact.
    let (mut r_n, mut r_ok, mut r_same, mut r_short) = (0, 0, (0, 0), 0);
    let mut rows = Vec::new();
    for (passage, q, a) in fl.iter().step_by(2) {
        r_n += 1;
        let item = short(q, a);
        let Ok(new) = reword_question(&llm, &item) else {
            continue;
        };
        r_ok += 1;
        let (np, na) = (new.display_prompt(), new.canonical_answer());
        r_short += usize::from(np.len() <= q.len() * 3 + 80);
        if let Some(v) = yes(&rater, "You compare two study questions. Reply YES or NO only.", format!("Notes:\n{}\n\nOriginal: {}\nRewritten: {}\n\nDoes the rewritten question ask for the same fact, with an answer that means the same as the original answer, without giving the answer away in the question?", passage_text(passage), describe(q, a), describe(&np, &na))) {
            r_same.1 += 1;
            r_same.0 += usize::from(v);
        }
        rows.push(vec!["reword".into(), q.clone(), np, na]);
    }
    // Follow-ups on wrong answers: every fourth wrong case.
    let asks = [
        "Can you explain that more simply?",
        "Why is my answer wrong?",
        "Can you give me an example?",
    ];
    let (mut f_n, mut f_ok, mut f_acc, mut f_resp, mut f_long) = (0, 0, (0, 0), (0, 0), 0);
    for (k, c) in all.iter().filter(|c| !c.right).step_by(4).enumerate() {
        f_n += 1;
        let item = short(&c.question, &c.reference);
        let notes = passage_text(&c.passage);
        let Ok(why) = explain_wrong(&llm, &item, &c.given, Some(&notes)) else {
            continue;
        };
        if explainer_says_correct(&why) {
            continue;
        }
        let ask = asks[k % asks.len()];
        let Ok(reply) = answer_followup(&llm, &item, &c.given, &why, ask) else {
            continue;
        };
        f_ok += 1;
        f_long += usize::from(sentences(&reply) > 5);
        let ctx = format!(
            "{}\nLearner's answer (wrong): {}\nThe learner asks: {ask}\nTutor's reply: {reply}",
            describe(&c.question, &c.reference),
            c.given
        );
        if let Some(v) = yes(&rater, "You check a tutor's reply. Reply YES or NO only.", format!("{ctx}\n\nIs everything the tutor says true, given that the reference answer is the truth (no wrong or invented facts)?")) {
            f_acc.1 += 1;
            f_acc.0 += usize::from(v);
        }
        if let Some(v) = yes(
            &rater,
            "You check a tutor's reply. Reply YES or NO only.",
            format!("{ctx}\n\nDoes the reply answer what the learner asked?"),
        ) {
            f_resp.1 += 1;
            f_resp.0 += usize::from(v);
        }
        rows.push(vec![
            "followup".into(),
            ask.into(),
            c.question.clone(),
            reply,
        ]);
    }
    write_tsv(&m, "tutor.tsv", &rows);
    println!("\n== TUTOR EXTRAS ({m}; rated by {}) ==", rater_name());
    println!("reword: produced a usable question {}", pct(r_ok, r_n));
    println!(
        "reword: same fact and answer, no giveaway {}",
        pct(r_same.0, r_same.1)
    );
    println!("reword: not bloated {}", pct(r_short, r_ok));
    println!("followup: produced a reply {}", pct(f_ok, f_n));
    println!("followup: true to the reference {}", pct(f_acc.0, f_acc.1));
    println!(
        "followup: answers what was asked {}",
        pct(f_resp.0, f_resp.1)
    );
    println!("followup: over 5 sentences {}", pct(f_long, f_ok));
    put(&m, "reword.usable", ratio(r_ok, r_n));
    put(&m, "reword.same_fact", ratio(r_same.0, r_same.1));
    put(&m, "followup.produced", ratio(f_ok, f_n));
    put(&m, "followup.true", ratio(f_acc.0, f_acc.1));
    put(&m, "followup.responsive", ratio(f_resp.0, f_resp.1));
}

// ------------------------------------------------------------------ report

fn parse_ratio(s: &str) -> Option<(usize, usize)> {
    let (a, b) = s.split_once('/')?;
    Some((a.parse().ok()?, b.parse().ok()?))
}

/// Side by side: every summary metric for MENO_MODELS, with the significance of differences.
#[test]
#[ignore]
fn report() {
    let models: Vec<String> = std::env::var("MENO_MODELS")
        .unwrap_or_else(|_| "qwen3:8b,qwen3.5:4b".into())
        .split(',')
        .map(|s| s.trim().to_string())
        .collect();
    let mut table: BTreeMap<String, Vec<Option<String>>> = BTreeMap::new();
    for (mi, m) in models.iter().enumerate() {
        for r in read_tsv(m, "summary.tsv") {
            if r.len() == 2 {
                let row = table
                    .entry(r[0].clone())
                    .or_insert_with(|| vec![None; models.len()]);
                row[mi] = Some(r[1].clone()); // the last run wins
            }
        }
    }
    println!(
        "\n{:<34} {}",
        "metric",
        models
            .iter()
            .map(|m| format!("{m:>26}"))
            .collect::<String>()
    );
    for (k, v) in &table {
        let cells: String = v
            .iter()
            .map(|c| match c {
                None => format!("{:>26}", "-"),
                Some(s) => match parse_ratio(s) {
                    Some((a, b)) if b > 0 && !k.ends_with("kind_short_cloze_choice") => {
                        format!(
                            "{:>26}",
                            format!("{:.1}% ({a}/{b})", 100.0 * a as f64 / b as f64)
                        )
                    }
                    _ => format!("{s:>26}"),
                },
            })
            .collect();
        println!("{k:<34} {cells}");
    }
    // Paired comparison on the judge cases: the same 420 answers went to both models.
    if models.len() == 2 {
        let a = read_tsv(&models[0], "judge.tsv");
        let b = read_tsv(&models[1], "judge.tsv");
        if a.len() == b.len() && !a.is_empty() {
            for (name, col) in [("judge", 4), ("explainer", 8)] {
                let (mut only_a, mut only_b) = (0, 0);
                for (x, y) in a.iter().zip(&b) {
                    let (ca, cb) = (x[col] == x[3], y[col] == y[3]);
                    only_a += usize::from(ca && !cb);
                    only_b += usize::from(cb && !ca);
                }
                println!(
                    "\npaired {name}: only {} right on {only_a} answers, only {} right on {only_b}; McNemar p = {:.3}",
                    models[0], models[1], mcnemar(only_a, only_b)
                );
            }
        }
        // Differences in proportions, with a 95% interval.
        println!(
            "\ndifferences in proportions ({} minus {}), unpaired 95% interval:",
            models[1], models[0]
        );
        let mut out = String::new();
        for (k, v) in &table {
            if let (Some(Some(x)), Some(Some(y))) = (v.first(), v.get(1)) {
                if let (Some((ka, na)), Some((kb, nb))) = (parse_ratio(x), parse_ratio(y)) {
                    if na < 20 || nb < 20 || k.ends_with("kind_short_cloze_choice") {
                        continue;
                    }
                    let (pa, pb) = (ka as f64 / na as f64, kb as f64 / nb as f64);
                    let se = (pa * (1.0 - pa) / na as f64 + pb * (1.0 - pb) / nb as f64).sqrt();
                    let d = pb - pa;
                    let sig = if (d - 1.96 * se) > 0.0 || (d + 1.96 * se) < 0.0 {
                        " *"
                    } else {
                        ""
                    };
                    let _ = writeln!(
                        out,
                        "  {k:<34} {:+6.1} pts  [{:+.1}, {:+.1}]{sig}",
                        100.0 * d,
                        100.0 * (d - 1.96 * se),
                        100.0 * (d + 1.96 * se)
                    );
                }
            }
        }
        println!("{out}(* = interval excludes zero)");
    }
}

// ------------------------------------------------------------------ vision

fn words_of(text: &str) -> Vec<String> {
    const PUNCT: &[char] = &[
        '.', ',', ';', ':', '(', ')', '[', ']', '{', '}', '"', '\'', '¿', '?', '¡', '!', '“', '”',
        '‘', '’', '«', '»', '•', '*', '—', '–', '_', '~', '|', '<', '>',
    ];
    text.replace(['’', '‘'], "'")
        .split_whitespace()
        .flat_map(|t| t.split('/'))
        .map(|t| t.trim_matches(PUNCT).to_string())
        .filter(|t| t.chars().any(char::is_alphanumeric))
        .collect()
}

/// The share of `truth`'s words found in `text` (multiset), and the share of `text`'s words
/// found in `reference` (multiset): recall and precision of a transcription.
fn word_match(truth: &str, text: &str, reference: &str) -> (f64, f64) {
    fn count(ws: Vec<String>) -> std::collections::HashMap<String, usize> {
        let mut m = std::collections::HashMap::new();
        for w in ws {
            *m.entry(w).or_default() += 1;
        }
        m
    }
    let mut have = count(words_of(text));
    let t = words_of(truth);
    let hit = t
        .iter()
        .filter(|w| match have.get_mut(*w) {
            Some(n) if *n > 0 => {
                *n -= 1;
                true
            }
            _ => false,
        })
        .count();
    let mut refs = count(words_of(reference));
    let out = words_of(text);
    let ok = out
        .iter()
        .filter(|w| match refs.get_mut(*w) {
            Some(n) if *n > 0 => {
                *n -= 1;
                true
            }
            _ => false,
        })
        .count();
    (
        hit as f64 / t.len().max(1) as f64,
        ok as f64 / out.len().max(1) as f64,
    )
}

/// Reading a scanned page through the vision model alone (no OCR), against the hand-checked
/// transcription of the example textbook: pages 235 to 239. MENO_MODEL is the vision model.
#[test]
#[ignore]
fn vision() {
    use meno_core::ingest::{self, NoteSource, OcrPolicy, Readers};
    let m = model_name();
    let mut cfg = meno_core::config::Config::default();
    cfg.llm.vision_model = m.clone();
    if let Ok(u) = std::env::var("MENO_BASE_URL") {
        cfg.llm.base_url = u;
    }
    let llm = OpenAiClient::new(cfg.llm.vision().unwrap());
    let mut policy = OcrPolicy::from_config(&cfg);
    policy.vision_pages = 5;
    let readers = Readers::new(Some(&llm), None, policy);
    let pdf =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples/notes/spanish_textbook.pdf");
    let truth_all = include_str!("data/spanish_textbook.txt");
    // Pages 235 to 239 are the first 163 lines of the transcription.
    let truth_5: String = truth_all.lines().take(163).collect::<Vec<_>>().join("\n");
    let t = Instant::now();
    let got = ingest::extract_all(&[NoteSource::Path(pdf)], &readers);
    let secs = t.elapsed().as_secs_f64();
    println!("\n== VISION ({m}) ==");
    match &got[0] {
        Ok(e) => {
            let (recall, precision) = word_match(&truth_5, &e.text, truth_all);
            println!(
                "read 5 pages in {secs:.0}s ({:.0}s per page); {} words; from_image {}; warning {:?}",
                secs / 5.0,
                words_of(&e.text).len(),
                e.from_image,
                e.warning
            );
            println!(
                "word recall on pages 235-239: {:.1}%; word precision vs the whole book: {:.1}%",
                100.0 * recall,
                100.0 * precision
            );
            std::fs::write(out_dir(&m).join("vision.txt"), &e.text).unwrap();
            put(&m, "vision.sec_per_page", format!("{:.0}", secs / 5.0));
            put(&m, "vision.recall_pct", format!("{:.1}", 100.0 * recall));
            put(
                &m,
                "vision.precision_pct",
                format!("{:.1}", 100.0 * precision),
            );
        }
        Err(e) => {
            println!("failed after {secs:.0}s: {e}");
            put(&m, "vision.failed", e.clone());
        }
    }
}

// ------------------------------------------------------------------ diagnostics

struct Recorder<'a> {
    inner: &'a OpenAiClient,
    replies: std::sync::Mutex<Vec<String>>,
}

impl Llm for Recorder<'_> {
    fn complete(&self, m: &[Message]) -> Result<String, meno_core::llm::LlmError> {
        let r = self.inner.complete(m);
        if let Ok(s) = &r {
            self.replies.lock().unwrap().push(s.clone());
        }
        r
    }
    fn complete_quick(&self, m: &[Message]) -> Result<String, meno_core::llm::LlmError> {
        self.inner.complete_quick(m)
    }
}

/// Why does a model lose candidates? Tally the reasons `generate` gives for each rejection and
/// print the raw reply of a call that produced malformed items.
#[test]
#[ignore]
fn diagnose() {
    let m = model_name();
    let inner = under_test();
    let rec = Recorder {
        inner: &inner,
        replies: Default::default(),
    };
    let mut reasons: BTreeMap<String, usize> = BTreeMap::new();
    let mut quality_samples: Vec<String> = Vec::new();
    let (mut shown, mut accepted, mut malformed, mut rejected) = (0, 0, 0, 0);
    for (name, text) in passages().into_iter().step_by(3) {
        let mut written: Vec<ItemDraft> = Vec::new();
        for _ in 0..4 {
            let req = GenRequest {
                deck_name: &name,
                existing: &written,
                misses: &[],
                count: 4,
                notes: std::slice::from_ref(&text),
            };
            let before = rec.replies.lock().unwrap().len();
            let Ok(rep) = generate(&rec, &req, &GenerationConfig::default()) else {
                continue;
            };
            accepted += rep.accepted.len();
            malformed += rep.malformed;
            rejected += rep.rejected.len();
            for r in &rep.rejected {
                if r.reason.starts_with("failed quality") && quality_samples.len() < 10 {
                    quality_samples.push(format!(
                        "{} => {}  [{}]",
                        r.item.display_prompt(),
                        r.item.canonical_answer(),
                        r.reason
                    ));
                }
                let key: String = r
                    .reason
                    .split(['(', ':'])
                    .next()
                    .unwrap_or("")
                    .trim()
                    .into();
                *reasons.entry(key).or_default() += 1;
            }
            if rep.malformed > 0 && shown < 2 {
                shown += 1;
                let raw = rec.replies.lock().unwrap()[before].clone();
                println!(
                    "--- {} malformed of this reply ({name}); first 1500 chars:\n{}\n---",
                    rep.malformed,
                    raw.chars().take(1500).collect::<String>()
                );
            }
            written.extend(rep.accepted);
        }
    }
    println!("\n== WHY CANDIDATES ARE LOST ({m}) ==");
    println!("accepted {accepted}, rejected {rejected}, malformed {malformed}");
    for (k, v) in &reasons {
        println!("  rejected: {v:3} x {k}");
    }
    for s in &quality_samples {
        println!("  failed quality: {s}");
    }
}

/// The second-look explainer judged by what it says, not by whether it opens with the word
/// CORRECT: a rater reads each stored reply and says whether it accepts the learner's answer.
#[test]
#[ignore]
fn explainer_semantics() {
    let m = model_name();
    let rater = rater();
    let rows = read_tsv(&m, "judge.tsv");
    let all = cases();
    let (mut ok, mut n, mut rk, mut rn, mut wk, mut wn, mut literal_miss) = (0, 0, 0, 0, 0, 0, 0);
    for r in &rows {
        let c = &all[r[0].parse::<usize>().unwrap()];
        let reply = &r[10];
        let says_right = yes(&rater, "You read a tutor's reply to a learner. Reply YES or NO only.", format!("Learner's answer: {}\nTutor's reply: {reply}\n\nDoes the tutor say or accept that the learner's answer is correct (right, equivalent in meaning to the reference)? Answer NO if the tutor says it is wrong, incomplete or needs correcting.", c.given));
        let Some(says_right) = says_right else {
            continue;
        };
        n += 1;
        let good = says_right == c.right;
        ok += usize::from(good);
        if c.right {
            rn += 1;
            rk += usize::from(good);
            literal_miss += usize::from(says_right && r[8] != "1");
        } else {
            wn += 1;
            wk += usize::from(good);
        }
    }
    println!(
        "\n== EXPLAINER BY MEANING ({m}; read by {}) ==",
        rater_name()
    );
    println!("accuracy {}", pct(ok, n));
    println!("accepts right answers {}", pct(rk, rn));
    println!("rejects wrong answers {}", pct(wk, wn));
    println!(
        "right answers it accepted in words but not with the bare word CORRECT: {literal_miss}"
    );
    let rt = tag(&rater_name());
    put(
        &m,
        &format!("explainer_meaning[{rt}].accuracy"),
        ratio(ok, n),
    );
    put(
        &m,
        &format!("explainer_meaning[{rt}].accepts_right"),
        ratio(rk, rn),
    );
    put(
        &m,
        &format!("explainer_meaning[{rt}].rejects_wrong"),
        ratio(wk, wn),
    );
    put(
        &m,
        "explainer.accepted_in_words_not_literal",
        literal_miss.to_string(),
    );
}

// ------------------------------------------------------------------ prompt experiments

const STRICT_JUDGE: &str = "You grade a learner's answer against a reference answer. First find the key fact or facts in the reference. The learner's answer is CORRECT only if it states all of them, in any wording: a synonym, a symbol, an abbreviation, a description that picks out exactly the same thing, a different but equivalent number format, or a small typo are all fine. It is INCORRECT if it is vague or generic (for example \"a gas\", \"something legal\", \"it depends\"), names only a category, gives only part of the answer, or states a different fact. Examples: reference \"Red and blue\", learner \"red\" is INCORRECT; reference \"Oxygen\", learner \"a gas\" is INCORRECT; reference \"Oxygen\", learner \"O2\" is CORRECT; reference \"Static friction\", learner \"the friction before it starts moving\" is CORRECT. Reply with exactly one word: CORRECT or INCORRECT.";

const EXPLAIN_SYSTEM: &str = "You are a concise tutor. First decide whether the learner's answer is actually right: it may be worded differently from the reference answer yet mean the same, or be another correct answer. If it is right, reply with the single word CORRECT and nothing else. Otherwise, in at most two sentences, say what is wrong with the learner's particular answer (the specific mistake or confusion it shows) and what the right idea is. Speak to the learner. No preamble, no restating the question.";

/// Would different wording of the instructions make the judge and the explainer reliable?
/// The app's own prompts are the baseline (see `judge`); this tries a stricter judge prompt and
/// a format reminder for the explainer, on every labelled answer.
#[test]
#[ignore]
fn prompt_experiments() {
    let m = model_name();
    let llm = under_test();
    let all = cases();
    let (mut j, mut e) = (([0usize; 2], [0usize; 2]), ([0usize; 2], [0usize; 2])); // (right: ok, n), (wrong: ok, n)
    let mut by_cat: BTreeMap<&str, (usize, usize)> = BTreeMap::new();
    for c in &all {
        let item = short(&c.question, &c.reference);
        let desc = describe(&item.display_prompt(), &item.canonical_answer());
        // stricter judge
        let said = llm
            .complete_quick(&[
                Message::system(STRICT_JUDGE),
                Message::user(format!("{desc}\nLearner's answer: {}", c.given)),
            ])
            .map(|r| {
                let r = r.to_uppercase();
                r.contains("CORRECT") && !r.contains("INCORRECT")
            })
            .unwrap_or(false);
        let slot = usize::from(!c.right);
        j.0[slot] += usize::from(said == c.right);
        j.1[slot] += 1;
        let ent = by_cat
            .entry(Box::leak(c.cat.clone().into_boxed_str()))
            .or_default();
        ent.0 += usize::from(said == c.right);
        ent.1 += 1;
        // explainer with the format restated at the end of the request
        let notes = passage_text(&c.passage);
        let said_e = llm
            .complete_quick(&[
                Message::system(EXPLAIN_SYSTEM),
                Message::user(format!(
                    "{desc}\nLearner's answer: {}\n\nThe learner's notes say:\n{notes}\n\nBase the explanation on the notes where they cover it.\n\nRemember: if the learner's answer is right, your whole reply must be the single word CORRECT.",
                    c.given
                )),
            ])
            .map(|r| explainer_says_correct(&r))
            .unwrap_or(false);
        e.0[slot] += usize::from(said_e == c.right);
        e.1[slot] += 1;
    }
    println!("\n== PROMPT EXPERIMENTS ({m}) ==");
    let acc = |a: &([usize; 2], [usize; 2])| (a.0[0] + a.0[1], a.1[0] + a.1[1]);
    let (jk, jn) = acc(&(j.0, j.1));
    let (ek, en) = acc(&(e.0, e.1));
    println!("strict judge prompt: accuracy {}", pct(jk, jn));
    println!(
        "strict judge prompt:   accepts right {}",
        pct(j.0[0], j.1[0])
    );
    println!(
        "strict judge prompt:   rejects wrong {}",
        pct(j.0[1], j.1[1])
    );
    for (c, (k, n)) in &by_cat {
        println!(
            "strict judge prompt:     {:<22} {}",
            cat_name(c),
            pct(*k, *n)
        );
    }
    println!("explainer with format reminder: accuracy {}", pct(ek, en));
    println!(
        "explainer with format reminder:   accepts right {}",
        pct(e.0[0], e.1[0])
    );
    println!(
        "explainer with format reminder:   rejects wrong {}",
        pct(e.0[1], e.1[1])
    );
    put(&m, "strict_judge.accuracy", ratio(jk, jn));
    put(&m, "strict_judge.accepts_right", ratio(j.0[0], j.1[0]));
    put(&m, "strict_judge.rejects_wrong", ratio(j.0[1], j.1[1]));
    put(&m, "explainer_reminder.accuracy", ratio(ek, en));
    put(
        &m,
        "explainer_reminder.accepts_right",
        ratio(e.0[0], e.1[0]),
    );
    put(
        &m,
        "explainer_reminder.rejects_wrong",
        ratio(e.0[1], e.1[1]),
    );
}
