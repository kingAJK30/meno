//! A study session's page: the question, the answer form and the feedback.

use super::*;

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
            if endless {
                s.push_str(r#"<div class="row"><button class="link" name="act" value="giveup" formnovalidate>I don't know</button></div>"#);
            }
        }
    }
    if !matches!(d.kind, Kind::Choice { .. }) {
        s.push_str(
            r#"<div class="row"><button class="primary" name="act" value="answer">Submit</button>"#,
        );
        if endless {
            s.push_str(r#"<button name="act" value="giveup">I don't know</button>"#);
        }
        s.push_str(r#"<button class="link" name="act" value="unclear" formnovalidate title="The question itself is confusing">This is unclear</button>"#);
        s.push_str("</div>");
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
    if fb.verdict().is_some() && !fb.mastery.is_empty() {
        let parts: Vec<String> = fb
            .mastery
            .iter()
            .map(|c| {
                let (b, a) = ((c.before * 100.0).round(), (c.after * 100.0).round());
                let class = if a > b {
                    "good"
                } else if a < b {
                    "bad"
                } else {
                    "dim"
                };
                format!(
                    "{} {b}% → <span class=\"{class}\">{a}%</span>",
                    esc(&c.name)
                )
            })
            .collect();
        let _ = write!(s, "<dt>Mastery</dt><dd>{}</dd>", parts.join(" · "));
    }
    match &fb.explanation {
        Explanation::Ready(why) => {
            let _ = write!(s, "<dt>Why</dt><dd>{}</dd>", tx(why));
        }
        Explanation::Pending => s.push_str(
            r#"<dt>Why</dt><dd class="dim"><span class="spin">⠿</span> Working out why…</dd>"#,
        ),
        Explanation::Absent => {}
    }
    if let Some(src) = &fb.source {
        let _ = write!(s, "<dt>Source</dt><dd>{}", esc(&src.filename));
        if !src.excerpt.is_empty() {
            let _ = write!(s, r#"<div class="dim">“{}”</div>"#, tx(&src.excerpt));
        }
        s.push_str("</dd>");
    }
    s.push_str("</dl>");
    let _ = write!(s, "{}", followup_html(&n, fb));
    let next = fb.verdict().is_some();
    let _ = write!(
        s,
        r#"<form method="post" action="" data-run><input type="hidden" name="n" value="{n}"><div class="row">{}<button name="act" value="right">I was right</button><button name="act" value="wrong">I was wrong</button><button name="act" value="edit">Edit</button><button name="act" value="unclear" title="The question itself is confusing">This is unclear</button><button class="danger" name="act" value="delete" title="Click Delete twice to delete">Delete</button></div></form>"#,
        if next {
            r#"<button class="primary" name="act" value="next" autofocus>Next</button>"#
        } else {
            ""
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
                        r#"</dl><p><b>How well did you remember?</b></p><form method="post" action="" data-run><input type="hidden" name="n" value="{}"><div class="row"><button name="act" value="g1" data-key="1" class="danger">1 Again</button><button name="act" value="g2" data-key="2">2 Hard</button><button name="act" value="g3" data-key="3" class="primary" autofocus>3 Good</button><button name="act" value="g4" data-key="4">4 Easy</button><button class="link" name="act" value="edit">Edit</button><button class="link bad" name="act" value="delete" title="Press twice to delete">Delete</button></div></form>"#,
                        stamp(run)
                    );
                }
            }
        }
    }
    let hint = match &run.phase {
        Phase::Active(a) => match &a.step {
            Step::Answer(_) => "<kbd>enter</kbd> submit",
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
        r#" data-confirm="End this session now? Answers so far are kept.""#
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

/// Questions asked about the explanation, with the replies, and the box to ask another.
fn followup_html(n: &impl std::fmt::Display, fb: &Feedback) -> String {
    let mut s = String::new();
    for f in &fb.followups {
        let _ = write!(
            s,
            r#"<p class="dim"><b>You asked:</b> {}</p>"#,
            tx(&f.question)
        );
        match &f.answer {
            Some(a) => {
                let _ = write!(s, "<p>{}</p>", tx(a));
            }
            None => s.push_str(r#"<p class="dim"><span class="spin">⠿</span> Thinking…</p>"#),
        }
    }
    let waiting = fb.followups.last().is_some_and(|f| f.answer.is_none());
    if matches!(fb.explanation, Explanation::Ready(_)) && !waiting {
        let _ = write!(
            s,
            r#"<form method="post" action="" data-run class="row"><input type="hidden" name="n" value="{n}"><input type="text" name="q" placeholder="Ask about this (optional)" autocomplete="off" style="flex:1" aria-label="Ask about the explanation"><button name="act" value="followup">Ask</button></form>"#
        );
    }
    s
}
