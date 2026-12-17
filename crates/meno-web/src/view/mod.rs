//! HTML for every screen. Pages are built as strings; everything that came
//! from a deck, the model or the user goes through [`esc`].

use std::fmt::Write;

use meno_core::config::{Config, Difficulty, QuestionType, Style};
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

mod run_page;
mod settings_form;
pub use run_page::{run_fragment, run_page};
pub use settings_form::{conn_fragment, settings};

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

/// Text from a deck, made safe for HTML. Light markdown (bold, italic, code,
/// bullets) becomes tags. Math is found the way the core finds it and left as
/// TeX in a `.tex` span for KaTeX to typeset in the browser; without scripts
/// the source shows instead.
fn tx(s: &str) -> String {
    use meno_core::markup::{parse, Piece};
    use meno_core::tex::{has_bare_script, split_bare, Span};
    let math = |out: &mut String, src: &str, display: bool| {
        let _ = write!(
            out,
            r#"<span class="tex" data-display="{}">{}</span>"#,
            u8::from(display),
            esc(src)
        );
    };
    let mut out = String::with_capacity(s.len());
    for seg in parse(s) {
        let (open, close) = match (seg.code, seg.bold, seg.italic) {
            (true, _, _) => ("<code>", "</code>"),
            (_, true, true) => ("<strong><em>", "</em></strong>"),
            (_, true, false) => ("<strong>", "</strong>"),
            (_, false, true) => ("<em>", "</em>"),
            _ => ("", ""),
        };
        out.push_str(open);
        match seg.piece {
            Piece::Text(t) if !seg.code && has_bare_script(&t) => {
                for sp in split_bare(&t) {
                    match sp {
                        Span::Text(t) => out.push_str(&esc(&t)),
                        Span::Math { src, display } => math(&mut out, &src, display),
                    }
                }
            }
            Piece::Text(t) => out.push_str(&esc(&t)),
            Piece::Math { src, display } => math(&mut out, &src, display),
        }
        out.push_str(close);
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

/// The button that starts an Endless session on a deck.
fn study_button(deck: i64, disabled: bool) -> String {
    format!(
        r#"<form class="inline" method="post" action="/decks/{deck}/study"><button name="mode" value="endless" class="primary"{}>▶ Study</button></form>"#,
        if disabled { " disabled" } else { "" }
    )
}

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
        b.push_str(r#"<p class="dim">No decks yet. Make one from your notes below (that needs an AI model: connect one in <a href="/settings">Settings</a>), or import a ready-made deck file, which needs none.</p>"#);
    } else {
        b.push_str("<table>");
        for (d, p) in decks {
            let _ = write!(
                b,
                r#"<tr><td><a href="/decks/{id}">{name}</a><div class="dim">{status}</div></td><td style="text-align:right">{study}</td></tr>"#,
                id = d.id,
                name = esc(&d.name),
                status = if p.total == 0 {
                    "Add notes to begin".to_string()
                } else if p.due > 0 {
                    format!("{} to review", p.due)
                } else {
                    "Ready to study".to_string()
                },
                study = study_button(d.id, p.total == 0),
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
/// How this deck's new questions are written: ticked before studying, since
/// Endless asks for new questions as it goes.
fn style_form(id: i64, style: &Style) -> String {
    let allowed = style.allowed_types();
    let mut s = format!(
        r#"<form method="post" action="/decks/{id}/style" class="card"><b>New questions</b> <span class="dim">are written {}. Applies from now on; the questions you have stay as they are.</span><div class="row"><span class="dim">How hard (none: match the deck)</span>"#,
        esc(&style.summary())
    );
    for (d, label) in [
        (Difficulty::Easy, "Easy: recall a fact"),
        (Difficulty::Medium, "Medium: explain why"),
        (Difficulty::Hard, "Hard: apply and compare"),
    ] {
        let _ = write!(
            s,
            r#"<label><input type="checkbox" name="difficulty" value="{}"{}> {label}</label>"#,
            d.word(),
            if style.difficulty.contains(&d) {
                " checked"
            } else {
                ""
            }
        );
    }
    s.push_str(r#"</div><div class="row"><span class="dim">What kinds (none: all)</span>"#);
    for t in QuestionType::ALL {
        let _ = write!(
            s,
            r#"<label><input type="checkbox" name="types" value="{}"{}> {}</label>"#,
            t.word(),
            if allowed.contains(&t) { " checked" } else { "" },
            t.label()
        );
    }
    s.push_str(r#"<button>Save</button></div></form>"#);
    s
}

/// Everything the deck page shows.
pub struct DeckPage<'a> {
    pub deck: &'a DeckSummary,
    pub progress: DeckProgress,
    pub items: &'a [Item],
    pub notes: &'a [NoteInfo],
    pub plan: &'a Regeneration,
    pub style: &'a Style,
    /// Show the Notes tab instead of the Questions tab.
    pub notes_tab: bool,
    /// How well each concept is known, weakest first.
    pub mastery: &'a [meno_core::mastery::ConceptMastery],
    /// Whether new questions are written while studying this deck.
    pub generates: bool,
}

pub fn deck(page: DeckPage, notice: Option<Notice>) -> String {
    let DeckPage {
        deck,
        progress,
        items,
        notes,
        plan,
        style,
        notes_tab,
        mastery,
        generates,
    } = page;
    let id = deck.id;
    let write = write_form(id, plan);
    let export = export_form(id);
    let study = study_button(id, false);
    let style_form = style_form(id, style);
    let mastery_block = deck_mastery(mastery);
    let generating = generating_form(id, generates);
    let mut b = format!(
        r#"<h1>{}</h1><p class="dim">{} questions · {} new · {} due</p>
<div class="row">{study}{write}</div>
{mastery_block}{generating}
{style_form}
<details><summary class="dim">More options</summary><form method="post" action="/decks/{id}/study" class="row"><button name="mode" value="cards">Flashcards</button></form>
<div class="row">{export}
<form class="inline" method="post" action="/decks/{id}/delete" data-confirm="Delete this deck and its history?"><button class="danger">Delete deck</button></form></div></details>"#,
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

/// The one "write questions" control: add more beside the ones the deck has, or
/// replace them all from its notes. Replacing loses their history, so when there
/// are some to replace it asks first; with no notes it offers only adding.
fn write_form(id: i64, plan: &Regeneration) -> String {
    let mut s = format!(r#"<form class="inline" method="post" action="/decks/{id}/write""#);
    if plan.notes > 0 && plan.replacing > 0 {
        let text = format!(
            "Replace {} question{} with {} new ones written from your {} note{}? Their study history is lost.",
            plan.replacing,
            if plan.replacing == 1 { "" } else { "s" },
            plan.count,
            plan.notes,
            if plan.notes == 1 { "" } else { "s" },
        );
        let _ = write!(
            s,
            r#" data-confirm="{}" data-confirm-if="how=replace""#,
            esc(&text)
        );
    }
    s.push_str(r#"><select name="how" style="width:auto"><option value="more">Add more questions</option>"#);
    if plan.notes > 0 {
        s.push_str(r#"<option value="replace">Replace them all from my notes</option>"#);
    }
    s.push_str(r#"</select> <button>Generate questions</button></form>"#);
    s
}

/// The one export control: a backup, a copy to share, or a file for Anki.
fn export_form(id: i64) -> String {
    format!(
        r#"<form class="inline" method="get" action="/decks/{id}/export"><select name="kind" style="width:auto"><option value="backup">Export: backup, with my progress (.meno)</option><option value="share">Export: to share, without my progress (.meno)</option><option value="anki">Export: for Anki (text)</option></select> <button>Export</button></form>"#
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
                r#"<tr><td>{}<div class="dim">{} → {}</div></td><td style="white-space:nowrap;text-align:right"><a href="/items/{}/edit">edit</a> · <form class="inline" method="post" action="/items/{}/delete" data-confirm="Delete this question?"><button class="link bad">delete</button></form></td></tr>"#,
                first,
                kind_label(&i.draft),
                expected_html(&i.draft),
                i.id,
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
    b.push_str(&mastery_html(st));
    if !st.by_type.is_empty() {
        b.push_str(r#"<h2>Question types</h2><table><tr><th>Type</th><th class="num">Reviews</th><th class="num">Accuracy</th></tr>"#);
        for t in &st.by_type {
            let _ = write!(
                b,
                r#"<tr><td>{}</td><td class="num">{}</td><td class="num">{:.0}%</td></tr>"#,
                t.kind.label(),
                t.reviews,
                t.accuracy() * 100.0
            );
        }
        b.push_str("</table>");
    }
    if !st.weak.is_empty() {
        b.push_str(r#"<h2>Questions to work on</h2><table><tr><th>Question</th><th>Deck</th><th class="num">Missed</th></tr>"#);
        for w in &st.weak {
            let _ = write!(
                b,
                r#"<tr><td><a href="/items/{}/edit">{}</a></td><td>{}</td><td class="num">{} of {}</td></tr>"#,
                w.item,
                tx(&w.prompt),
                esc(&w.deck),
                w.misses,
                w.reviews
            );
        }
        b.push_str("</table>");
    }
    layout("Stats", notice, true, &b)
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
                r#"<tr><td>{}<div class="dim">{} words</div></td><td style="text-align:right"><form class="inline" method="post" action="/notes/{}/delete" data-confirm="Delete this note? Its questions are kept."><button class="link bad">delete</button></form></td></tr>"#,
                esc(&n.filename),
                n.words,
                n.id
            );
        }
        b.push_str("</table>");
    }
    if !notes.is_empty() {
        let _ = write!(
            b,
            r#"<p class="dim">The {} note{} above are what questions are written from. After changing them, use <strong>Generate questions</strong> (at the top) to add more questions or replace them all from the notes.</p>"#,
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
pub fn edit_item(item: &Item, text: &str, run: Option<&str>, notice: Option<Notice>) -> String {
    let (hidden, back) = match run {
        Some(r) => (
            format!(r#"<input type="hidden" name="run" value="{}">"#, esc(r)),
            format!("/run/{}", esc(r)),
        ),
        None => (String::new(), format!("/decks/{}", item.deck_id)),
    };
    let b = format!(
        r#"<h1>Edit question</h1><form method="post" action="/items/{id}/edit" class="card">{hidden}<textarea name="text" rows="10" required>{text}</textarea><div class="row"><button class="primary">Save</button><a class="btn" href="{back}">Cancel</a></div><p class="dim">Q: question, A: answer (one per line for several accepted answers), Why: explanation, Tags: a, b (add repeat:exactly to ask it word for word again, or repeat:reworded to word it differently each time; concept:Name puts it under a topic). Use {{{{blank}}}} in a C: line for fill-in, and * before the right option for multiple choice.</p></form>"#,
        id = item.id,
        text = esc(text),
    );
    layout("Edit question", notice, true, &b)
}

/// A bar for a mastery between 0 and 1.
pub(crate) fn mastery_bar(m: f64) -> String {
    let pct = (m * 100.0).round().clamp(0.0, 100.0);
    format!(
        r#"<span class="meter" role="img" aria-label="{pct:.0}%"><span style="display:block;width:{pct:.0}%;height:100%;background:currentColor"></span></span> {pct:.0}%"#
    )
}

/// Mastery of each deck's concepts: the main measure of progress.
fn mastery_html(st: &Stats) -> String {
    let mut s = String::new();
    for d in st.decks.iter().filter(|d| !d.concepts.is_empty()) {
        if s.is_empty() {
            s.push_str(r#"<h2>Mastery</h2><p class="dim">How well you know each topic, from the questions you got right on wording you had not seen before. Weakest first.</p>"#);
        }
        let _ = write!(
            s,
            r#"<h3><a href="/decks/{}">{}</a> · {}</h3><table>"#,
            d.deck,
            esc(&d.name),
            mastery_bar(d.mastery().unwrap_or(0.0))
        );
        for c in &d.concepts {
            let _ = write!(
                s,
                r#"<tr><td>{}</td><td class="num">{}</td></tr>"#,
                esc(&c.name),
                mastery_bar(c.mastery)
            );
        }
        s.push_str("</table>");
    }
    s
}

/// The deck's concepts with how well each is known, weakest first.
fn deck_mastery(concepts: &[meno_core::mastery::ConceptMastery]) -> String {
    if concepts.is_empty() {
        return String::new();
    }
    let mut s = format!(
        r#"<div class="card"><b>Mastery</b> {}<table>"#,
        mastery_bar(meno_core::mastery::overall(concepts))
    );
    for c in concepts {
        let _ = write!(
            s,
            r#"<tr><td>{}</td><td class="num">{}</td></tr>"#,
            esc(&c.name),
            mastery_bar(c.mastery)
        );
    }
    s.push_str("</table></div>");
    s
}

/// The switch for writing new questions while studying this deck.
fn generating_form(id: i64, on: bool) -> String {
    let (text, to, button) = if on {
        (
            "New questions are written as you study, so you are asked in new ways.",
            "off",
            "Study only the questions already here",
        )
    } else {
        (
            "Studying only the questions already here (no new ones are written).",
            "on",
            "Write new questions as I study",
        )
    };
    format!(
        r#"<form class="row" method="post" action="/decks/{id}/generating"><span class="dim">{text}</span><input type="hidden" name="to" value="{to}"><button class="link">{button}</button></form>"#
    )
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

#[cfg(test)]
mod markup_tests {
    use super::tx;

    #[test]
    fn light_markdown_becomes_tags_and_the_rest_is_escaped() {
        assert_eq!(
            tx("**bold** <i> *it* `c<d`"),
            "<strong>bold</strong> &lt;i&gt; <em>it</em> <code>c&lt;d</code>"
        );
        assert_eq!(
            tx("**$x^2$**"),
            r#"<strong><span class="tex" data-display="0">x^2</span></strong>"#
        );
    }

    #[test]
    fn scripts_without_dollars_are_typeset() {
        assert_eq!(
            tx("H_2O"),
            r#"H<span class="tex" data-display="0">_2</span>O"#
        );
    }
}
