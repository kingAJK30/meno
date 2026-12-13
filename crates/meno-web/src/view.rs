//! HTML for every screen. Pages are built as strings; everything that came
//! from a deck, the model or the user goes through [`esc`].

use std::fmt::Write;

use meno_core::config::Config;
use meno_core::deckfile::Summary;
use meno_core::endless::Improvement;
use meno_core::grade::Given;
use meno_core::ingest::Extracted;
use meno_core::model::{ItemDraft, Kind};
use meno_core::notes::NoteInfo;
use meno_core::session::jobs::Regeneration;
use meno_core::session::run::{Explanation, Feedback, Mark, Phase, Run, RunKind, Step};
use meno_core::settings;
use meno_core::stats::Stats;
use meno_core::store::{DeckSummary, Item};
use meno_core::study::DeckProgress;

use crate::state::{stamp, Notice, Results};

pub fn esc(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            c => out.push(c),
        }
    }
    out
}

/// Text from a deck, made safe for HTML. Math is found the way the core
/// finds it and left as TeX in a `.tex` span for KaTeX to typeset in the
/// browser; without scripts the source shows instead.
fn tx(s: &str) -> String {
    use meno_core::tex::{spans, Span};
    if !s.contains('$') && !s.contains('\\') {
        return esc(s);
    }
    let mut out = String::with_capacity(s.len());
    for sp in spans(s) {
        match sp {
            Span::Text(t) => out.push_str(&esc(&t)),
            Span::Math { src, display } => {
                let _ = write!(
                    out,
                    r#"<span class="tex" data-display="{}">{}</span>"#,
                    u8::from(display),
                    esc(&src)
                );
            }
        }
    }
    out
}

fn prompt_html(d: &ItemDraft) -> String {
    tx(&d.display_prompt())
}

fn expected_html(d: &ItemDraft) -> String {
    tx(&d.answer_summary())
}

pub fn layout(title: &str, notice: Option<Notice>, nav: bool, body: &str) -> String {
    let notice = notice.map_or(String::new(), |n| notice_html(&n));
    let (nav, foot) = if nav {
        (
            r#"<header class="top"><a class="brand" href="/">meno</a><a href="/">Library</a><a href="/stats">Stats</a><a href="/settings">Settings</a></header>"#,
            r#"<footer class="hints"><span><kbd>g</kbd> library</span><span><kbd>s</kbd> stats</span><span><kbd>,</kbd> settings</span></footer>"#,
        )
    } else {
        ("", "")
    };
    format!(
        r#"<!doctype html><html lang="en"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1"><title>{} · meno</title><link rel="stylesheet" href="/static/katex/katex.min.css"><link rel="stylesheet" href="/static/style.css"><script src="/static/htmx.min.js" defer></script><script src="/static/katex/katex.min.js" defer></script><script src="/static/meno.js" defer></script></head><body>{nav}<main>{notice}{body}</main>{foot}</body></html>"#,
        esc(title)
    )
}

pub fn notice_html(n: &Notice) -> String {
    format!(
        r#"<div class="notice{}" role="status">{}</div>"#,
        if n.error { " error" } else { "" },
        esc(&n.text)
    )
}

pub fn login(error: bool) -> String {
    let err = if error {
        r#"<div class="notice error">That token is not right.</div>"#
    } else {
        ""
    };
    layout(
        "Sign in",
        None,
        false,
        &format!(
            r#"<h1>meno</h1>{err}<form method="post" action="/login" class="card"><label class="set" for="t">Access token</label><input id="t" type="password" name="token" autofocus autocomplete="current-password"><div class="row"><button class="primary">Sign in</button></div></form>"#
        ),
    )
}

pub fn not_found() -> String {
    layout(
        "Not found",
        None,
        true,
        "<h1>Not found</h1><p><a href=\"/\">Back to the library</a></p>",
    )
}

// ------------------------------------------------------------------ library

pub fn library(
    decks: &[(DeckSummary, DeckProgress)],
    notice: Option<Notice>,
    problem: Option<&str>,
) -> String {
    let mut b = String::from("<h1>Library</h1>");
    if let Some(p) = problem {
        let _ = write!(
            b,
            r#"<p class="warn">{} <a href="/settings">Open settings</a></p>"#,
            esc(p)
        );
    }
    if decks.is_empty() {
        b.push_str(r#"<p class="dim">No decks yet. Make one from your notes below.</p>"#);
    } else {
        b.push_str("<table>");
        for (d, p) in decks {
            let _ = write!(
                b,
                r#"<tr><td><a href="/decks/{id}">{name}</a><div class="dim">{status}</div></td><td style="text-align:right"><form class="inline" method="post" action="/decks/{id}/study"><input type="hidden" name="mode" value="endless"><button class="primary"{off}>▶ Study</button></form></td></tr>"#,
                id = d.id,
                name = esc(&d.name),
                status = if p.total == 0 {
                    "Add notes to begin".to_string()
                } else if p.due > 0 {
                    format!("{} to review", p.due)
                } else {
                    "Ready to study".to_string()
                },
                off = if p.total == 0 { " disabled" } else { "" },
            );
        }
        b.push_str("</table>");
        if decks.iter().any(|(_, p)| p.due + p.new > 0) {
            b.push_str(r#"<form method="post" action="/study/cards" class="row"><button>Flashcards: everything due</button></form>"#);
        }
    }
    b.push_str(NEW_DECK);
    b.push_str(
        r#"<details><summary class="dim">Import a deck</summary>
<form method="post" action="/decks/import/file" enctype="multipart/form-data" class="card">
<p class="dim">Choose a <code>.meno</code> file, or an older <code>.txt</code>, <code>.csv</code> or <code>.tsv</code> deck.</p>
<div class="row"><input type="file" name="file" accept=".meno,.txt,.csv,.tsv" required><input type="text" name="name" placeholder="Deck name (optional, text files)" style="flex:1"><button class="primary">Import</button></div></form>
<details><summary class="dim">Or paste deck text</summary><form method="post" action="/decks/import" class="card">
<p class="dim">The older text format, or CSV/TSV.</p>
<textarea name="text" id="text" placeholder="Q: What is 2 + 2?&#10;A: 4" required></textarea>
<div class="row"><select name="format" id="format" style="width:auto"><option value="deck">Meno deck</option><option value="csv">CSV</option><option value="tsv">TSV</option></select>
<input type="text" name="name" id="name" placeholder="Deck name (optional)" style="flex:1"><button class="primary">Import</button></div></form></details></details>"#,
    );
    layout("Library", notice, true, &b)
}

// --------------------------------------------------------------------- deck

fn kind_label(d: &ItemDraft) -> &'static str {
    match d.kind {
        Kind::Short { .. } => "typed",
        Kind::Cloze => "fill-in",
        Kind::Choice { .. } => "multiple choice",
    }
}

/// A deck: its summary and actions above, then the Questions and Notes tabs.
pub fn deck(
    deck: &DeckSummary,
    progress: DeckProgress,
    items: &[Item],
    notes: &[NoteInfo],
    plan: &Regeneration,
    notes_tab: bool,
    notice: Option<Notice>,
) -> String {
    let id = deck.id;
    let mut tags: Vec<&str> = items
        .iter()
        .flat_map(|i| i.draft.tags.iter().map(String::as_str))
        .collect();
    tags.sort_unstable();
    tags.dedup();
    let tag_select = if tags.is_empty() {
        String::new()
    } else {
        let mut s = String::from(
            r#"<select name="tag" style="width:auto"><option value="">all questions</option>"#,
        );
        for t in tags {
            let _ = write!(s, r#"<option>{}</option>"#, esc(t));
        }
        s.push_str("</select>");
        s
    };
    let regenerate = regenerate_button(id, plan);
    let mut b = format!(
        r#"<h1>{}</h1><p class="dim">{} questions · {} new · {} due</p>
<form method="post" action="/decks/{id}/study" class="row">
<button name="mode" value="endless" class="primary">▶ Study</button></form>
<details><summary class="dim">More options</summary><form method="post" action="/decks/{id}/study" class="row">{tag_select}<button name="mode" value="cards">Flashcards</button><button name="mode" value="test">Test</button></form>
<div class="row"><form class="inline" method="post" action="/decks/{id}/generate"><button title="Write more questions beside the ones you have">Generate more questions</button></form>{regenerate}
<a class="btn" href="/decks/{id}/export">Export (.meno)</a><a class="btn" href="/decks/{id}/export?share=1">Export to share</a><a class="btn" href="/decks/{id}/export?anki=1">Export for Anki</a>
<form class="inline" method="post" action="/decks/{id}/delete" onsubmit="return confirm('Delete this deck and its history?')"><button class="danger">Delete deck</button></form></div></details>"#,
        esc(&deck.name),
        progress.total,
        progress.new,
        progress.due
    );
    let _ = write!(
        b,
        r#"<nav class="tabs" aria-label="Deck"><a class="tab{}" href="/decks/{id}"{}>Questions <span class="dim">{}</span></a><a class="tab{}" href="/decks/{id}?tab=notes"{}>Notes <span class="dim">{}</span></a></nav>"#,
        if notes_tab { "" } else { " on" },
        if notes_tab {
            ""
        } else {
            r#" aria-current="page""#
        },
        items.len(),
        if notes_tab { " on" } else { "" },
        if notes_tab {
            r#" aria-current="page""#
        } else {
            ""
        },
        notes.len()
    );
    if notes_tab {
        b.push_str(&notes_tab_body(id, notes, plan));
    } else {
        b.push_str(&questions_tab_body(id, items));
    }
    layout(&deck.name, notice, true, &b)
}

/// The Regenerate button. Replacing questions loses their history, so when
/// there are some to replace it asks first; with no notes it says why it cannot.
fn regenerate_button(id: i64, plan: &Regeneration) -> String {
    if plan.notes == 0 {
        return r#"<button disabled title="Add notes first: new questions are written from them">Rebuild questions</button>"#.into();
    }
    let ask = if plan.replacing == 0 {
        String::new()
    } else {
        let kept = match plan.kept {
            0 => String::new(),
            1 => " The flagged question stays.".to_string(),
            k => format!(" The {k} flagged questions stay."),
        };
        let text = format!(
            "Replace {} question{} with {} new ones written from your {} note{}? Their study history is lost.{kept}",
            plan.replacing,
            if plan.replacing == 1 { "" } else { "s" },
            plan.count,
            plan.notes,
            if plan.notes == 1 { "" } else { "s" },
        );
        format!(r#" onsubmit="return confirm('{}')""#, esc(&text))
    };
    format!(
        r#"<form class="inline" method="post" action="/decks/{id}/regenerate"{ask}><button title="Replace the questions with a fresh set written from all your notes">Rebuild questions</button></form>"#
    )
}

fn questions_tab_body(id: i64, items: &[Item]) -> String {
    let mut b = String::new();
    if items.is_empty() {
        b.push_str(r#"<p class="dim">No questions yet.</p>"#);
    } else {
        b.push_str("<table>");
        for i in items {
            let first = tx(i.draft.display_prompt().lines().next().unwrap_or(""));
            let _ = write!(
                b,
                r#"<tr><td{}>{}<div class="dim">{} → {}</div></td><td style="white-space:nowrap;text-align:right"><a href="/items/{}/edit">edit</a> · <form class="inline" method="post" action="/items/{}/flag"><button class="link">{}</button></form> · <form class="inline" method="post" action="/items/{}/delete" onsubmit="return confirm('Delete this question?')"><button class="link bad">delete</button></form></td></tr>"#,
                if i.flagged { r#" class="dim""# } else { "" },
                first,
                kind_label(&i.draft),
                expected_html(&i.draft),
                i.id,
                i.id,
                if i.flagged { "unflag" } else { "flag" },
                i.id
            );
        }
        b.push_str("</table>");
    }
    let _ = write!(
        b,
        r#"<h2>Add questions</h2><form method="post" action="/decks/{id}/add" class="card"><textarea name="text" placeholder="Q: Capital of France?&#10;A: Paris" required></textarea><div class="row"><button class="primary">Add</button><span class="dim">Same format as a deck file.</span></div></form>"#
    );
    b
}

// ---------------------------------------------------------------------- run

fn options_list(d: &ItemDraft) -> String {
    let Kind::Choice { options } = &d.kind else {
        return String::new();
    };
    let mut s = String::from(r#"<ol class="opts">"#);
    for o in options {
        let _ = write!(s, "<li>{}</li>", tx(&o.text));
    }
    s.push_str("</ol>");
    s
}

fn given_html(d: &ItemDraft, g: &Given) -> String {
    match g {
        Given::Text(t) if t.trim().is_empty() => "(no answer)".into(),
        Given::Text(t) => esc(t),
        Given::Blanks(b) => b
            .iter()
            .map(|x| {
                if x.trim().is_empty() {
                    "(blank)".into()
                } else {
                    esc(x)
                }
            })
            .collect::<Vec<_>>()
            .join("  ·  "),
        Given::Choice(i) => match &d.kind {
            Kind::Choice { options } => options.get(*i).map(|o| tx(&o.text)).unwrap_or_default(),
            _ => String::new(),
        },
    }
}

fn answer_form(run: &Run, d: &ItemDraft) -> String {
    let n = stamp(run);
    let endless = run.kind == RunKind::Endless;
    let mut s = String::from(r#"<form method="post" action="" data-run>"#);
    let _ = write!(s, r#"<input type="hidden" name="n" value="{n}">"#);
    match &d.kind {
        Kind::Short { .. } => {
            s.push_str(r#"<input type="text" name="a" autofocus autocomplete="off" autocapitalize="off" spellcheck="false" aria-label="Your answer">"#);
        }
        Kind::Cloze => {
            for i in 0..d.cloze_blanks().len() {
                let _ = write!(
                    s,
                    r#"<div class="row"><span class="dim">Blank {}</span><input type="text" name="b{i}" {} autocomplete="off" autocapitalize="off" spellcheck="false"></div>"#,
                    i + 1,
                    if i == 0 { "autofocus" } else { "" }
                );
            }
        }
        Kind::Choice { options } => {
            s.push_str(r#"<div class="opts">"#);
            for (i, o) in options.iter().enumerate() {
                let _ = write!(
                    s,
                    r#"<button name="c" value="{i}" data-key="{}" {}>{}. {}</button>"#,
                    i + 1,
                    if i == 0 { "autofocus" } else { "" },
                    i + 1,
                    tx(&o.text)
                );
            }
            s.push_str("</div>");
            s.push_str(r#"<input type="hidden" name="act" value="answer">"#);
        }
    }
    if !matches!(d.kind, Kind::Choice { .. }) {
        s.push_str(
            r#"<div class="row"><button class="primary" name="act" value="answer">Submit</button>"#,
        );
        if endless {
            s.push_str(r#"<button name="act" value="giveup">I don't know</button>"#);
        }
        s.push_str("</div>");
    }
    if endless {
        s.push_str(r#"<div class="row"><button class="link" name="act" value="flagq">Flag as a bad question and skip</button></div>"#);
    }
    s.push_str("</form>");
    s
}

fn feedback_html(run: &Run, d: &ItemDraft, fb: &Feedback) -> String {
    let n = stamp(run);
    let head = match fb.mark {
        Mark::Judging => r#"<span class="spin">⠿</span> Checking with the model…"#,
        Mark::Decided(true) => r#"<span class="good">✓ Correct</span>"#,
        Mark::Decided(false) => r#"<span class="bad">✗ Incorrect</span>"#,
        Mark::Undecided => r#"<span class="warn">? Close, but I can't tell. Was it right?</span>"#,
    };
    let mut s = format!(
        r#"<div class="verdict">{head}</div><dl class="kv"><dt>You answered</dt><dd>{}</dd><dt>Expected</dt><dd class="good">{}</dd>"#,
        given_html(d, &fb.given),
        expected_html(d)
    );
    match &fb.explanation {
        Explanation::Ready(why) => {
            let _ = write!(s, "<dt>Why</dt><dd>{}</dd>", tx(why));
        }
        Explanation::Pending => s.push_str(r#"<dt>Why</dt><dd class="dim"><span class="spin">⠿</span> Asking the model to explain…</dd>"#),
        Explanation::Absent => {}
    }
    s.push_str("</dl>");
    let next = fb.verdict().is_some();
    let _ = write!(
        s,
        r#"<form method="post" action="" data-run><input type="hidden" name="n" value="{n}"><div class="row">{}<button name="act" value="right">I was right</button><button name="act" value="wrong">I was wrong</button><button name="act" value="flag">{} question</button></div></form>"#,
        if next {
            r#"<button class="primary" name="act" value="next" autofocus>Next</button>"#
        } else {
            ""
        },
        if run.item().is_some_and(|i| i.flagged) {
            "Unflag"
        } else {
            "Flag"
        }
    );
    s
}

/// The part of the run page that changes as the learner goes.
pub fn run_fragment(
    id: &str,
    run: &Run,
    cfg: &Config,
    poll_ms: Option<u32>,
    notice: Option<Notice>,
) -> String {
    let poll = poll_ms.map_or(String::new(), |ms| {
        format!(r##" hx-get="/run/{id}/view" hx-trigger="every {ms}ms" hx-swap="outerHTML""##)
    });
    let progress = match run.total() {
        Some(total) => format!("{} of {total}", (run.answered() + 1).min(total)),
        None => format!("{} answered", run.answered()),
    };
    let streak = run
        .best_streak()
        .map_or(String::new(), |s| format!(" · best streak {s}"));
    let mut b = format!(
        r#"<div id="run"{poll}>{}<div class="card box"><div class="legend">{} <span class="dim">· {progress}</span> <span class="good">{} correct</span><span class="dim">{streak}</span></div>"#,
        notice.map_or(String::new(), |n| notice_html(&n)),
        esc(&run.title),
        run.correct
    );
    match &run.phase {
        Phase::Waiting => b.push_str(
            r#"<p><span class="spin">⠿</span> Writing more questions…</p><p class="dim">This only happens when the deck has nothing left to ask.</p>"#,
        ),
        Phase::Active(a) => {
            let d = &a.item.draft;
            let _ = write!(b, r#"<div class="prompt">{}</div>"#, prompt_html(d));
            match &a.step {
                Step::Answer(_) => b.push_str(&answer_form(run, d)),
                Step::Confidence(g) => {
                    let n = stamp(run);
                    let _ = write!(
                        b,
                        r#"<dl class="kv"><dt>Your answer</dt><dd>{}</dd></dl><p><b>How sure are you?</b></p><form method="post" action="" data-run><input type="hidden" name="n" value="{n}"><div class="row"><button name="act" value="conf1" data-key="1">1 Just guessing</button><button name="act" value="conf2" data-key="2" autofocus>2 Fairly sure</button><button name="act" value="conf3" data-key="3">3 Certain</button><button class="link" name="act" value="confskip">skip</button></div></form>"#,
                        given_html(d, g)
                    );
                }
                Step::Feedback(fb) => b.push_str(&feedback_html(run, d, fb)),
                Step::Front => {
                    b.push_str(&options_list(d));
                    let _ = write!(
                        b,
                        r#"<form method="post" action="" data-run><input type="hidden" name="n" value="{}"><div class="row"><button class="primary" name="act" value="reveal" autofocus>Show answer</button></div></form>"#,
                        stamp(run)
                    );
                }
                Step::Back => {
                    let answer = match &d.kind {
                        Kind::Cloze => tx(&d.cloze_filled()),
                        _ => expected_html(d),
                    };
                    let _ = write!(b, r#"<dl class="kv"><dt>Answer</dt><dd class="good"><b>{answer}</b></dd>"#);
                    if let Some(why) = &d.explanation {
                        let _ = write!(b, "<dt>Why</dt><dd>{}</dd>", tx(why));
                    }
                    let _ = write!(
                        b,
                        r#"</dl><p><b>How well did you remember?</b></p><form method="post" action="" data-run><input type="hidden" name="n" value="{}"><div class="row"><button name="act" value="g1" data-key="1" class="danger">1 Again</button><button name="act" value="g2" data-key="2">2 Hard</button><button name="act" value="g3" data-key="3" class="primary" autofocus>3 Good</button><button name="act" value="g4" data-key="4">4 Easy</button><button class="link" name="act" value="flag">{} question</button></div></form>"#,
                        stamp(run),
                        if a.item.flagged { "Unflag" } else { "Flag" }
                    );
                }
            }
        }
    }
    let hint = match &run.phase {
        Phase::Active(a) => match &a.step {
            Step::Answer(_) => "<kbd>enter</kbd> submit",
            Step::Confidence(_) => "<kbd>1</kbd>–<kbd>3</kbd> confidence",
            Step::Feedback(_) => "<kbd>enter</kbd> next",
            Step::Front => "<kbd>enter</kbd> show answer",
            Step::Back => "<kbd>1</kbd>–<kbd>4</kbd> how well you remembered",
        },
        Phase::Waiting => "",
    };
    let _ = write!(b, r#"<div class="hints">{hint}</div>"#);
    let confirm = if run.kind == RunKind::Endless || run.answered() == 0 {
        ""
    } else {
        r#" onsubmit="return confirm('End this session now? Answers so far are kept.')""#
    };
    let _ = write!(
        b,
        r#"</div><form method="post" action="" data-run{confirm}><div class="row"><button class="link" name="act" value="end">End session</button></div></form></div>"#
    );
    let _ = cfg;
    // The forms post to the act endpoint; htmx swaps the reply in.
    b.replace(
        r#"<form method="post" action="" data-run"#,
        &format!(r##"<form method="post" action="/run/{id}/act" hx-post="/run/{id}/act" hx-target="#run" hx-swap="outerHTML" hx-disabled-elt="find button""##),
    )
}

pub fn run_page(
    id: &str,
    run: &Run,
    cfg: &Config,
    poll_ms: Option<u32>,
    notice: Option<Notice>,
) -> String {
    layout(
        &run.title,
        None,
        true,
        &run_fragment(id, run, cfg, poll_ms, notice),
    )
}

// ------------------------------------------------------------------ results

fn improvement_html(imp: &Improvement, kept: usize) -> String {
    let mut s = String::new();
    match imp.recovery_percent() {
        Some(p) => {
            let _ = write!(
                s,
                r#"<p>Improvement: <b class="{}">{p}%</b> <span class="dim">you fixed {} of the {} question{} you got wrong</span></p>"#,
                if p >= 70 { "good" } else { "warn" },
                imp.recovered,
                imp.missed_items,
                if imp.missed_items == 1 { "" } else { "s" }
            );
        }
        None => s.push_str(r#"<p>Improvement: <b class="good">no mistakes to fix</b> <span class="dim">everything was right first time</span></p>"#),
    }
    let mut detail = Vec::new();
    if imp.newly_learned > 0 {
        detail.push(format!("{} new learned", imp.newly_learned));
    }
    if imp.strengthened > 0 {
        detail.push(format!("{} weak spots strengthened", imp.strengthened));
    }
    detail.push(format!("{} right first time", imp.first_try_correct));
    detail.push(format!("best streak {}", imp.best_streak));
    let _ = write!(
        s,
        r#"<p class="dim">{} · {} of {} answers correct across {} questions</p>"#,
        detail.join(" · "),
        imp.correct,
        imp.attempts,
        imp.items_seen
    );
    if kept > 0 {
        let _ = write!(
            s,
            r#"<p class="dim">{kept} new questions added to the deck along the way</p>"#
        );
    }
    s
}

pub fn results(id: &str, r: &Results, poll_ms: Option<u32>, notice: Option<Notice>) -> String {
    let poll = poll_ms.map_or(String::new(), |ms| {
        format!(r##" hx-get="/run/{id}" hx-trigger="every {ms}ms" hx-select="#results" hx-target="this" hx-swap="outerHTML""##)
    });
    let mut b = format!(
        r#"<div id="results"{poll}><h1>{} · results</h1><div class="card">"#,
        esc(&r.title)
    );
    if let Some(imp) = &r.improvement {
        b.push_str(&improvement_html(imp, r.generated_kept));
    } else {
        let pct = (r.summary.correct * 100)
            .checked_div(r.summary.total)
            .unwrap_or(0);
        let _ = write!(
            b,
            r#"<p>Score: <b class="{}">{}/{} ({pct}%)</b></p>"#,
            if pct >= 70 { "good" } else { "warn" },
            r.summary.correct,
            r.summary.total
        );
    }
    if r.kind == RunKind::Test && r.generating {
        b.push_str(
            r#"<p><span class="spin">⠿</span> Generating new questions from what you missed…</p>"#,
        );
    }
    if r.missed.is_empty() {
        let _ = write!(
            b,
            r#"<p class="good">{}</p>"#,
            if r.improvement.is_some() {
                "Nothing left unsolved."
            } else {
                "Nothing missed."
            }
        );
    } else {
        let _ = write!(
            b,
            "<h2>{}</h2><table>",
            match r.kind {
                RunKind::Test => "Missed",
                RunKind::Endless => "Still to work on",
                RunKind::Cards => "Marked “Again”",
            }
        );
        for m in &r.missed {
            let _ = write!(
                b,
                r#"<tr><td>{}<div class="good">→ {}</div></td></tr>"#,
                prompt_html(&m.draft),
                expected_html(&m.draft)
            );
        }
        b.push_str("</table>");
    }
    let back = r.deck_id.map_or("/".to_string(), |d| format!("/decks/{d}"));
    let _ = write!(
        b,
        r#"</div><a class="btn primary" href="{back}">Continue</a></div>"#
    );
    layout(&r.title, notice, true, &b)
}

// -------------------------------------------------------------------- stats

fn bars(values: &[usize]) -> String {
    let max = values.iter().copied().max().unwrap_or(0).max(1);
    let mut s = String::from(r#"<div class="bars">"#);
    for v in values {
        let _ = write!(
            s,
            r#"<i style="height:{}%" title="{v}"></i>"#,
            v * 100 / max
        );
    }
    s.push_str("</div>");
    s
}

pub fn stats(st: &Stats, notice: Option<Notice>) -> String {
    let mut b = format!(
        r#"<h1>Stats</h1><p>Streak: <b>{} day{}</b> · reviewed today: <b>{}</b></p><h2>Last 14 days</h2>{}<h2>Coming due (next 7 days)</h2>{}<h2>Decks</h2><table><tr><th>Deck</th><th class="num">Total</th><th class="num">New</th><th class="num">Due</th><th class="num">Mature</th><th class="num">Accuracy</th></tr>"#,
        st.streak_days,
        if st.streak_days == 1 { "" } else { "s" },
        st.reviewed_today,
        bars(&st.last_14_days),
        bars(&st.forecast)
    );
    for d in &st.decks {
        let _ = write!(
            b,
            r#"<tr><td><a href="/decks/{}">{}</a></td><td class="num">{}</td><td class="num">{}</td><td class="num">{}</td><td class="num">{}</td><td class="num">{}</td></tr>"#,
            d.deck,
            esc(&d.name),
            d.total,
            d.new,
            d.due,
            d.mature,
            d.accuracy()
                .map_or("–".into(), |a| format!("{:.0}%", a * 100.0))
        );
    }
    b.push_str("</table>");
    if !st.by_tag.is_empty() {
        b.push_str(r#"<h2>Tags</h2><table><tr><th>Tag</th><th class="num">Reviews</th><th class="num">Accuracy</th></tr>"#);
        for (tag, reviews, correct) in &st.by_tag {
            let _ = write!(
                b,
                r#"<tr><td>{}</td><td class="num">{reviews}</td><td class="num">{}</td></tr>"#,
                esc(tag),
                (correct * 100)
                    .checked_div(*reviews)
                    .map_or("–".into(), |p| format!("{p}%"))
            );
        }
        b.push_str("</table>");
    }
    layout("Stats", notice, true, &b)
}

// ----------------------------------------------------------------- settings

pub fn conn_fragment(status: Option<&str>, running: bool) -> String {
    let poll = if running {
        r##" hx-get="/settings/conn" hx-trigger="every 1s" hx-swap="outerHTML""##
    } else {
        ""
    };
    let text = match (status, running) {
        (Some(s), _) => esc(s),
        (None, true) => r#"<span class="spin">⠿</span> Testing…"#.into(),
        (None, false) => String::new(),
    };
    format!(r#"<span id="conn" class="dim"{poll}>{text}</span>"#)
}

/// A setting chosen by ticking options: a check box each, under the label.
///
/// The hidden empty field is always sent, so the save can tell "nothing
/// ticked" from "this field was not on the form" (when the options could not
/// be listed, there are no boxes and no hidden field, and the value is left
/// alone).
fn picks_field(
    b: &mut String,
    i: usize,
    s: &settings::Setting,
    cfg: &Config,
    options: Result<Vec<settings::Pick>, String>,
) {
    let _ = write!(b, r#"<label class="set">{}</label>"#, esc(s.label));
    match options {
        Ok(options) => {
            let _ = write!(
                b,
                r#"<div class="picks"><input type="hidden" name="s{i}" value="">"#
            );
            for o in options {
                let _ = write!(
                    b,
                    r#"<label class="pick"><input type="checkbox" name="s{i}" value="{}" {}> {}</label>"#,
                    esc(&o.value),
                    if o.on { "checked" } else { "" },
                    esc(&o.label)
                );
            }
            b.push_str("</div>");
        }
        Err(why) => {
            let _ = write!(
                b,
                r#"<p class="warn">Cannot list the choices: {}. Now: {}.</p>"#,
                esc(&why),
                esc(&s.shown(cfg))
            );
        }
    }
    let _ = write!(b, r#"<small class="help">{}</small>"#, esc(s.help));
}

pub fn settings(cfg: &Config, conn: &str, notice: Option<Notice>) -> String {
    let mut b =
        String::from(r#"<h1>Settings</h1><form method="post" action="/settings" class="card">"#);
    let mut section = "";
    let mut in_advanced = false;
    for (i, s) in settings::all().iter().enumerate() {
        if s.advanced && !in_advanced {
            in_advanced = true;
            b.push_str("<details><summary>Advanced</summary>");
        }
        if s.section != section {
            section = s.section;
            let _ = write!(b, "<h2>{}</h2>", esc(section));
        }
        if let Some(options) = s.options(cfg) {
            picks_field(&mut b, i, s, cfg, options);
        } else if s.toggle {
            let _ = write!(
                b,
                r#"<label class="set"><input type="checkbox" name="s{i}" value="1" {}> {}</label><small class="help">{}</small>"#,
                if s.get(cfg) == "yes" { "checked" } else { "" },
                esc(s.label),
                esc(s.help)
            );
        } else if s.secret {
            let _ = write!(
                b,
                r#"<label class="set" for="s{i}">{}</label><input id="s{i}" type="password" name="s{i}" placeholder="{}" autocomplete="off"><small class="help">{} Leave blank to keep the current key.</small>"#,
                esc(s.label),
                if s.get(cfg).is_empty() {
                    "not set"
                } else {
                    "set"
                },
                esc(s.help)
            );
        } else {
            let _ = write!(
                b,
                r#"<label class="set" for="s{i}">{}</label><input id="s{i}" type="text" name="s{i}" value="{}"><small class="help">{}</small>"#,
                esc(s.label),
                esc(&s.get(cfg)),
                esc(s.help)
            );
        }
    }
    if in_advanced {
        b.push_str("</details>");
    }
    b.push_str(r##"<div class="row"><button class="primary">Save</button><button type="submit" formaction="/settings/test" hx-post="/settings/test" hx-target="#conn" hx-swap="outerHTML" formnovalidate>Test connection</button>"##);
    b.push_str(conn);
    b.push_str("</div></form>");
    layout("Settings", notice, true, &b)
}

// ------------------------------------------------------------------- notes

const NEW_DECK: &str = r#"<h2>New deck from your notes</h2><form method="post" action="/decks/new" enctype="multipart/form-data" class="card">
<p class="dim">Choose your notes (md, txt, pdf, docx, html, epub, png or jpg). The local model writes the questions.</p>
<div class="row"><input type="text" name="name" placeholder="Deck name" required style="flex:1"></div>
<div class="row"><input type="file" name="notes" multiple required accept=".md,.markdown,.txt,.pdf,.docx,.html,.htm,.epub,.png,.jpg,.jpeg"><button class="primary">Make deck</button></div></form>"#;

fn notes_tab_body(deck: i64, notes: &[NoteInfo], plan: &Regeneration) -> String {
    let mut b = format!(
        r#"<h2>Add notes</h2><form method="post" action="/decks/{deck}/notes" enctype="multipart/form-data" class="card"><p class="dim">Choose as many notes files as you like at once (md, txt, pdf, docx, html, epub, png or jpg): hold Ctrl or Shift in the file window to pick several. Each is read and kept as one note; a file with the same name replaces the earlier one.</p><div class="row"><input type="file" name="notes" multiple required accept=".md,.markdown,.txt,.pdf,.docx,.html,.htm,.epub,.png,.jpg,.jpeg"><button class="primary">Upload notes</button></div></form><h2>Notes ({})</h2>"#,
        notes.len()
    );
    if notes.is_empty() {
        b.push_str(r#"<p class="dim">No notes yet. Upload some above: new questions are written from them.</p>"#);
    } else {
        b.push_str("<table>");
        for n in notes {
            let _ = write!(
                b,
                r#"<tr><td>{}<div class="dim">~{} words</div></td><td style="text-align:right"><form class="inline" method="post" action="/notes/{}/delete" onsubmit="return confirm('Delete this note? Its questions are kept.')"><button class="link bad">delete</button></form></td></tr>"#,
                esc(&n.filename),
                n.chars / 6,
                n.id
            );
        }
        b.push_str("</table>");
    }
    if !notes.is_empty() {
        let _ = write!(
            b,
            r#"<p class="dim">The {} note{} above are what questions are written from. After changing them, <strong>Regenerate</strong> (at the top) writes a fresh set from all of them, or <strong>Generate more questions</strong> adds to what you have.</p>"#,
            plan.notes,
            if plan.notes == 1 { "" } else { "s" }
        );
    }
    b
}

/// A deck file whose name is already taken.
pub fn clash(s: &Summary, notice: Option<Notice>) -> String {
    let b = format!(
        r#"<h1>A deck named "{}" already exists</h1><p class="dim">The file holds {} question{}{}.</p>
<form method="post" action="/decks/import/clash" class="card"><p>Replace the deck you have (its review history is lost), or import this one beside it under a new name?</p>
<div class="row"><button class="danger" name="choice" value="replace">Replace it</button><button class="primary" name="choice" value="new">Import as a new deck</button><button name="choice" value="cancel">Cancel</button></div></form>"#,
        esc(&s.name),
        s.questions,
        if s.questions == 1 { "" } else { "s" },
        if s.notes > 0 {
            format!(
                " and {} note{}",
                s.notes,
                if s.notes == 1 { "" } else { "s" }
            )
        } else {
            String::new()
        }
    );
    layout("Deck exists", notice, true, &b)
}

/// Text a model read from images, to keep or drop.
pub fn note_review(notes: &[Extracted], notice: Option<Notice>) -> String {
    let mut b = String::from(
        r#"<h1>Check what was read</h1><p class="dim">These images were read by your AI model. Keep the ones that came out right.</p><form method="post" action="/notes/review">"#,
    );
    for (i, n) in notes.iter().enumerate() {
        let _ = write!(
            b,
            r#"<div class="card"><label><input type="checkbox" name="keep" value="{i}" checked> <strong>{}</strong></label><pre style="white-space:pre-wrap;max-height:24em;overflow:auto">{}</pre></div>"#,
            esc(&n.filename),
            esc(&n.text)
        );
    }
    b.push_str(r#"<div class="row"><button class="primary">Continue</button></div></form>"#);
    layout("Check notes", notice, true, &b)
}

/// The edit form for one question: its text in the deck-file format.
pub fn edit_item(item: &Item, text: &str, notice: Option<Notice>) -> String {
    let b = format!(
        r#"<h1>Edit question</h1><form method="post" action="/items/{id}/edit" class="card"><textarea name="text" rows="10" required>{text}</textarea><div class="row"><button class="primary">Save</button><a class="btn" href="/decks/{deck}">Cancel</a></div><p class="dim">Q: question, A: answer (one per line for several accepted answers), Why: explanation, Tags: a, b. Use {{{{blank}}}} in a C: line for fill-in, and * before the right option for multiple choice.</p></form>"#,
        id = item.id,
        deck = item.deck_id,
        text = esc(text),
    );
    layout("Edit question", notice, true, &b)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn esc_covers_the_html_specials() {
        assert_eq!(
            esc(r#"<a href="x">'&'</a>"#),
            "&lt;a href=&quot;x&quot;&gt;&#39;&amp;&#39;&lt;/a&gt;"
        );
    }

    #[test]
    fn math_is_left_as_tex_for_the_browser_and_prose_is_escaped() {
        assert_eq!(
            tx(r"Solve <b> $x^2 < 1$ or $$\frac{1}{2}$$"),
            r#"Solve &lt;b&gt; <span class="tex" data-display="0">x^2 &lt; 1</span> or <span class="tex" data-display="1">\frac{1}{2}</span>"#
        );
        assert_eq!(tx("between $5 and $10"), "between $5 and $10");
    }
}
