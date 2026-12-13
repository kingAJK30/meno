//! The routes: one per screen and action, mirroring the terminal app.

use std::collections::HashMap;
use std::fmt::Display;

use axum::extract::Multipart;
use axum::extract::{DefaultBodyLimit, FromRef, Path, Query, State};
use axum::http::{header, HeaderMap, HeaderName, HeaderValue, StatusCode};
use axum::middleware;
use axum::response::{Html, IntoResponse, Redirect, Response};
use axum::routing::{get, post};
use axum::{Form, Router};
use chrono::{Local, Utc};
use meno_core::archive::{self, ExportOptions, OnClash};
use meno_core::deckfile::{self, Incoming};
use meno_core::format::parse_deck;
use meno_core::ingest::NoteSource;
use meno_core::settings;
use meno_core::store::{DeckId, Source};

use crate::auth::{self, Guard};
use crate::state::{Outcome, Session, Shared};
use crate::view;

#[derive(Clone)]
pub struct AppState {
    pub shared: Shared,
    pub guard: Guard,
}

impl FromRef<AppState> for Shared {
    fn from_ref(s: &AppState) -> Shared {
        s.shared.clone()
    }
}

impl FromRef<AppState> for Guard {
    fn from_ref(s: &AppState) -> Guard {
        s.guard.clone()
    }
}

/// Largest ordinary request body: a deck file pasted into the import form.
const BODY_LIMIT: usize = 4 * 1024 * 1024;

/// Largest upload: note files and deck archives.
const UPLOAD_LIMIT: usize = 64 * 1024 * 1024;

pub fn router(shared: Shared, guard: Guard) -> Router {
    let state = AppState {
        shared,
        guard: guard.clone(),
    };
    Router::new()
        .route("/", get(library))
        .route("/login", get(login_form).post(login))
        .route("/static/htmx.min.js", get(htmx_js))
        .route("/static/style.css", get(style_css))
        .route("/static/meno.js", get(meno_js))
        .route("/static/katex/katex.min.js", get(katex_js))
        .route("/static/katex/katex.min.css", get(katex_css))
        .route("/static/katex/fonts/{file}", get(katex_font))
        .route("/decks/import", post(import))
        .route(
            "/decks/import/file",
            post(import_file).layer(DefaultBodyLimit::max(UPLOAD_LIMIT)),
        )
        .route("/decks/import/clash", get(clash_page).post(clash_resolve))
        .route(
            "/decks/new",
            post(new_deck).layer(DefaultBodyLimit::max(UPLOAD_LIMIT)),
        )
        .route(
            "/decks/{id}/notes",
            post(add_notes).layer(DefaultBodyLimit::max(UPLOAD_LIMIT)),
        )
        .route("/notes/review", get(review_page).post(review_resolve))
        .route("/notes/{id}/delete", post(delete_note))
        .route("/decks/{id}", get(deck))
        .route("/decks/{id}/export", get(export))
        .route("/decks/{id}/delete", post(delete_deck))
        .route("/decks/{id}/add", post(add_items))
        .route("/decks/{id}/generate", post(generate))
        .route("/decks/{id}/regenerate", post(regenerate))
        .route("/decks/{id}/study", post(study))
        .route("/study/cards", post(study_all))
        .route("/items/{id}/edit", get(edit_form).post(edit_save))
        .route("/items/{id}/flag", post(flag_item))
        .route("/items/{id}/delete", post(delete_item))
        .route("/run/{id}", get(run_page))
        .route("/run/{id}/view", get(run_view))
        .route("/run/{id}/act", post(run_act))
        .route("/stats", get(stats))
        .route("/settings", get(settings_page).post(settings_save))
        .route("/settings/test", post(settings_test))
        .route("/settings/conn", get(settings_conn))
        .fallback(not_found)
        .layer(DefaultBodyLimit::max(BODY_LIMIT))
        .layer(middleware::from_fn_with_state(guard, auth::guard))
        .layer(middleware::map_response(security_headers))
        .with_state(state)
}

async fn security_headers(mut res: Response) -> Response {
    let h = res.headers_mut();
    for (k, v) in [
        ("x-content-type-options", "nosniff"),
        ("x-frame-options", "DENY"),
        // Not "no-referrer": browsers then send `Origin: null` on form posts, which the
        // origin check rightly refuses.
        ("referrer-policy", "same-origin"),
    ] {
        h.insert(HeaderName::from_static(k), HeaderValue::from_static(v));
    }
    res
}

// ------------------------------------------------------------------ helpers

fn htmx(h: &HeaderMap) -> bool {
    h.contains_key("hx-request")
}

fn page(html: String) -> Response {
    Html(html).into_response()
}

fn to(url: impl AsRef<str>) -> Response {
    Redirect::to(url.as_ref()).into_response()
}

/// Send the browser somewhere: htmx navigates the whole page, a plain form follows a redirect.
fn go(h: &HeaderMap, url: String) -> Response {
    if htmx(h) {
        ([("hx-redirect", url)], StatusCode::OK).into_response()
    } else {
        to(url)
    }
}

fn deck_url(deck: Option<DeckId>) -> String {
    deck.map_or("/".into(), |d| format!("/decks/{d}"))
}

/// A deck's Notes tab.
fn notes_url(deck: Option<DeckId>) -> String {
    deck.map_or("/".into(), |d| format!("/decks/{d}?tab=notes"))
}

fn fail(e: impl Display) -> Response {
    eprintln!("meno-web: {e}");
    (
        StatusCode::INTERNAL_SERVER_ERROR,
        Html(view::layout(
            "Error",
            None,
            true,
            &format!(
                "<h1>Something went wrong</h1><p>{}</p>",
                view::esc(&meno_core::friendly::from_text(&e.to_string()))
            ),
        )),
    )
        .into_response()
}

async fn not_found() -> Response {
    (StatusCode::NOT_FOUND, Html(view::not_found())).into_response()
}

// ------------------------------------------------------------------- static

async fn htmx_js() -> impl IntoResponse {
    (
        [
            (header::CONTENT_TYPE, "text/javascript"),
            (header::CACHE_CONTROL, "public, max-age=86400"),
        ],
        include_bytes!("../static/htmx.min.js").as_slice(),
    )
}

async fn style_css() -> impl IntoResponse {
    (
        [
            (header::CONTENT_TYPE, "text/css"),
            (header::CACHE_CONTROL, "no-cache"),
        ],
        include_str!("../static/style.css"),
    )
}

async fn meno_js() -> impl IntoResponse {
    (
        [
            (header::CONTENT_TYPE, "text/javascript"),
            (header::CACHE_CONTROL, "no-cache"),
        ],
        include_str!("../static/meno.js"),
    )
}

// KaTeX is vendored so the page typesets math without any outside request.
async fn katex_js() -> impl IntoResponse {
    (
        [
            (header::CONTENT_TYPE, "text/javascript"),
            (header::CACHE_CONTROL, "public, max-age=86400"),
        ],
        include_bytes!("../static/katex/katex.min.js").as_slice(),
    )
}

async fn katex_css() -> impl IntoResponse {
    (
        [
            (header::CONTENT_TYPE, "text/css"),
            (header::CACHE_CONTROL, "public, max-age=86400"),
        ],
        include_str!("../static/katex/katex.min.css"),
    )
}

async fn katex_font(Path(file): Path<String>) -> Response {
    let bytes: &'static [u8] = match file.as_str() {
        "KaTeX_AMS-Regular.woff2" => {
            include_bytes!("../static/katex/fonts/KaTeX_AMS-Regular.woff2").as_slice()
        }
        "KaTeX_Caligraphic-Bold.woff2" => {
            include_bytes!("../static/katex/fonts/KaTeX_Caligraphic-Bold.woff2").as_slice()
        }
        "KaTeX_Caligraphic-Regular.woff2" => {
            include_bytes!("../static/katex/fonts/KaTeX_Caligraphic-Regular.woff2").as_slice()
        }
        "KaTeX_Fraktur-Bold.woff2" => {
            include_bytes!("../static/katex/fonts/KaTeX_Fraktur-Bold.woff2").as_slice()
        }
        "KaTeX_Fraktur-Regular.woff2" => {
            include_bytes!("../static/katex/fonts/KaTeX_Fraktur-Regular.woff2").as_slice()
        }
        "KaTeX_Main-Bold.woff2" => {
            include_bytes!("../static/katex/fonts/KaTeX_Main-Bold.woff2").as_slice()
        }
        "KaTeX_Main-BoldItalic.woff2" => {
            include_bytes!("../static/katex/fonts/KaTeX_Main-BoldItalic.woff2").as_slice()
        }
        "KaTeX_Main-Italic.woff2" => {
            include_bytes!("../static/katex/fonts/KaTeX_Main-Italic.woff2").as_slice()
        }
        "KaTeX_Main-Regular.woff2" => {
            include_bytes!("../static/katex/fonts/KaTeX_Main-Regular.woff2").as_slice()
        }
        "KaTeX_Math-BoldItalic.woff2" => {
            include_bytes!("../static/katex/fonts/KaTeX_Math-BoldItalic.woff2").as_slice()
        }
        "KaTeX_Math-Italic.woff2" => {
            include_bytes!("../static/katex/fonts/KaTeX_Math-Italic.woff2").as_slice()
        }
        "KaTeX_SansSerif-Bold.woff2" => {
            include_bytes!("../static/katex/fonts/KaTeX_SansSerif-Bold.woff2").as_slice()
        }
        "KaTeX_SansSerif-Italic.woff2" => {
            include_bytes!("../static/katex/fonts/KaTeX_SansSerif-Italic.woff2").as_slice()
        }
        "KaTeX_SansSerif-Regular.woff2" => {
            include_bytes!("../static/katex/fonts/KaTeX_SansSerif-Regular.woff2").as_slice()
        }
        "KaTeX_Script-Regular.woff2" => {
            include_bytes!("../static/katex/fonts/KaTeX_Script-Regular.woff2").as_slice()
        }
        "KaTeX_Size1-Regular.woff2" => {
            include_bytes!("../static/katex/fonts/KaTeX_Size1-Regular.woff2").as_slice()
        }
        "KaTeX_Size2-Regular.woff2" => {
            include_bytes!("../static/katex/fonts/KaTeX_Size2-Regular.woff2").as_slice()
        }
        "KaTeX_Size3-Regular.woff2" => {
            include_bytes!("../static/katex/fonts/KaTeX_Size3-Regular.woff2").as_slice()
        }
        "KaTeX_Size4-Regular.woff2" => {
            include_bytes!("../static/katex/fonts/KaTeX_Size4-Regular.woff2").as_slice()
        }
        "KaTeX_Typewriter-Regular.woff2" => {
            include_bytes!("../static/katex/fonts/KaTeX_Typewriter-Regular.woff2").as_slice()
        }
        _ => return StatusCode::NOT_FOUND.into_response(),
    };
    (
        [
            (header::CONTENT_TYPE, "font/woff2"),
            (header::CACHE_CONTROL, "public, max-age=31536000, immutable"),
        ],
        bytes,
    )
        .into_response()
}

// --------------------------------------------------------------------- auth

async fn login_form() -> Response {
    page(view::login(false))
}

#[derive(serde::Deserialize)]
struct LoginForm {
    token: String,
}

async fn login(State(g): State<Guard>, Form(f): Form<LoginForm>) -> Response {
    match &g.token {
        Some(t) if auth::same(f.token.trim(), t) => (
            [(
                header::SET_COOKIE,
                format!("{}={t}; Path=/; HttpOnly; SameSite=Strict", auth::COOKIE),
            )],
            Redirect::to("/"),
        )
            .into_response(),
        Some(_) => (StatusCode::UNAUTHORIZED, Html(view::login(true))).into_response(),
        None => to("/"),
    }
}

// ------------------------------------------------------------------ library

async fn library(State(s): State<Shared>) -> Response {
    s.with(|i| {
        let now = Utc::now();
        match i.store.decks() {
            Ok(decks) => {
                let rows: Vec<_> = decks
                    .into_iter()
                    .map(|d| {
                        let p = i.store.deck_progress(d.id, now).unwrap_or_default();
                        (d, p)
                    })
                    .collect();
                page(view::library(
                    &rows,
                    i.notice.take(),
                    i.conn_status.as_deref().filter(|s| *s != "Connected ✓"),
                ))
            }
            Err(e) => fail(e),
        }
    })
    .await
}

#[derive(serde::Deserialize)]
struct ImportForm {
    text: String,
    #[serde(default)]
    format: String,
    #[serde(default)]
    name: String,
}

/// Import pasted deck text.
async fn import(State(s): State<Shared>, Form(f): Form<ImportForm>) -> Response {
    s.with(move |i| {
        let filename = match f.format.as_str() {
            "csv" => "pasted.csv",
            "tsv" => "pasted.tsv",
            _ => "pasted.txt",
        };
        let name = Some(f.name.as_str()).filter(|n| !n.trim().is_empty());
        let name = name.or(Some("Imported"));
        match deckfile::read(filename, f.text.as_bytes(), name) {
            Ok(incoming) => finish_import(i, incoming),
            Err(e) => {
                i.notify(format!("Could not read that deck: {e}"), true);
                to("/")
            }
        }
    })
    .await
}

/// The fields and files of a multipart form.
#[derive(Default)]
struct Upload {
    fields: HashMap<String, String>,
    /// (form field, file name, bytes), for every non-empty file.
    files: Vec<(String, String, Vec<u8>)>,
}

impl Upload {
    async fn read(mut m: Multipart) -> Result<Upload, String> {
        let mut up = Upload::default();
        while let Some(field) = m.next_field().await.map_err(|e| e.to_string())? {
            let name = field.name().unwrap_or("").to_string();
            match field.file_name().map(str::to_string) {
                Some(file) => {
                    let bytes = field.bytes().await.map_err(|e| e.to_string())?;
                    if !file.is_empty() && !bytes.is_empty() {
                        up.files.push((name, file, bytes.to_vec()));
                    }
                }
                None => {
                    let text = field.text().await.map_err(|e| e.to_string())?;
                    up.fields.insert(name, text);
                }
            }
        }
        Ok(up)
    }

    fn field(&self, name: &str) -> &str {
        self.fields.get(name).map_or("", |s| s.trim())
    }

    fn notes(self) -> Vec<NoteSource> {
        self.files
            .into_iter()
            .map(|(_, filename, bytes)| NoteSource::Bytes { filename, bytes })
            .collect()
    }
}

/// Import an uploaded deck file: a `.meno` archive, or the older text formats.
async fn import_file(State(s): State<Shared>, m: Multipart) -> Response {
    let up = match Upload::read(m).await {
        Ok(u) => u,
        Err(e) => return fail(e),
    };
    s.with(move |i| {
        let Some((_, filename, bytes)) = up.files.first() else {
            i.notify("Choose a deck file first", true);
            return to("/");
        };
        match deckfile::read(
            filename,
            bytes,
            Some(up.field("name")).filter(|n| !n.is_empty()),
        ) {
            Ok(incoming) => finish_import(i, incoming),
            Err(e) => {
                i.notify(format!("Could not read that deck: {e}"), true);
                to("/")
            }
        }
    })
    .await
}

/// Import now, or, if the name is taken, ask whether to replace the old deck.
fn finish_import(i: &mut crate::state::Inner, incoming: Incoming) -> Response {
    match incoming.clashes(&i.store) {
        Ok(true) => {
            i.pending_import = Some(incoming);
            to("/decks/import/clash")
        }
        Ok(false) => import_now(i, incoming, OnClash::New),
        Err(e) => {
            i.notify(e.to_string(), true);
            to("/")
        }
    }
}

fn import_now(i: &mut crate::state::Inner, incoming: Incoming, clash: OnClash) -> Response {
    let summary = incoming.summary();
    match incoming.import(&mut i.store, clash) {
        Ok(id) => {
            i.notify(
                format!(
                    "Imported \"{}\": {} questions",
                    summary.name, summary.questions
                ),
                false,
            );
            to(format!("/decks/{id}"))
        }
        Err(e) => {
            i.notify(e.to_string(), true);
            to("/")
        }
    }
}

async fn clash_page(State(s): State<Shared>) -> Response {
    s.with(|i| match &i.pending_import {
        Some(incoming) => page(view::clash(&incoming.summary(), i.notice.take())),
        None => to("/"),
    })
    .await
}

#[derive(serde::Deserialize)]
struct ClashForm {
    choice: String,
}

async fn clash_resolve(State(s): State<Shared>, Form(f): Form<ClashForm>) -> Response {
    s.with(move |i| {
        let Some(incoming) = i.pending_import.take() else {
            return to("/");
        };
        match f.choice.as_str() {
            "replace" => import_now(i, incoming, OnClash::Replace),
            "new" => import_now(i, incoming, OnClash::New),
            _ => to("/"),
        }
    })
    .await
}

/// A report of what became of uploaded notes, as one notice.
fn notes_notice(i: &mut crate::state::Inner, r: &crate::state::NotesReport) {
    let mut parts = Vec::new();
    if r.added > 0 {
        parts.push(format!(
            "Added {} note{}",
            r.added,
            if r.added == 1 { "" } else { "s" }
        ));
    }
    parts.extend(r.failed.iter().cloned());
    parts.extend(r.warnings.iter().cloned());
    if !parts.is_empty() {
        i.notify(
            parts.join(". "),
            !r.failed.is_empty() || !r.warnings.is_empty(),
        );
    }
}

/// Make a deck from uploaded notes; the model writes its first questions.
async fn new_deck(State(s): State<Shared>, m: Multipart) -> Response {
    let up = match Upload::read(m).await {
        Ok(u) => u,
        Err(e) => return fail(e),
    };
    s.with(move |i| {
        let name = up.field("name").to_string();
        match i.create_deck_from_notes(&name, up.notes()) {
            Ok((id, report)) => {
                notes_notice(i, &report);
                if report.review {
                    return to("/notes/review");
                }
                if report.added > 0 {
                    let first = i.cfg.generation.first_batch;
                    let was = i.notice.take();
                    let text = was.map_or(String::new(), |n| format!("{}. ", n.text));
                    i.notify(
                        format!(
                            "{text}Writing {first} questions from your notes in the background…"
                        ),
                        false,
                    );
                }
                to(format!("/decks/{id}"))
            }
            Err(e) => {
                i.notify(e, true);
                to("/")
            }
        }
    })
    .await
}

async fn add_notes(State(s): State<Shared>, Path(id): Path<DeckId>, m: Multipart) -> Response {
    let up = match Upload::read(m).await {
        Ok(u) => u,
        Err(e) => return fail(e),
    };
    s.with(move |i| {
        let files = up.notes();
        if files.is_empty() {
            i.notify("Choose at least one notes file", true);
            return to(notes_url(Some(id)));
        }
        let empty = i
            .store
            .deck(id)
            .ok()
            .flatten()
            .is_some_and(|d| d.item_count == 0);
        let n = if empty {
            i.cfg.generation.first_batch
        } else {
            i.cfg.generation.count
        };
        let report = i.take_notes(id, files, (n > 0).then_some(n));
        notes_notice(i, &report);
        if report.review {
            return to("/notes/review");
        }
        to(notes_url(Some(id)))
    })
    .await
}

async fn review_page(State(s): State<Shared>) -> Response {
    s.with(|i| match &i.pending_notes {
        Some(p) => page(view::note_review(&p.notes, i.notice.take())),
        None => to("/"),
    })
    .await
}

/// The form lists `keep=<n>` for every image note to keep.
async fn review_resolve(State(s): State<Shared>, body: String) -> Response {
    let keep: Vec<usize> = body
        .split('&')
        .filter_map(|kv| kv.strip_prefix("keep="))
        .filter_map(|v| v.parse().ok())
        .collect();
    s.with(move |i| match i.finish_note_review(&keep) {
        Some(deck) => to(format!("/decks/{deck}")),
        None => to("/"),
    })
    .await
}

async fn delete_note(State(s): State<Shared>, Path(id): Path<i64>) -> Response {
    s.with(move |i| {
        let deck = i.store.notes_deck(id).ok().flatten();
        match i.store.delete_note(id) {
            Ok(()) => i.notify("Note deleted; its questions are kept", false),
            Err(e) => i.notify(e.to_string(), true),
        }
        to(notes_url(deck))
    })
    .await
}

// --------------------------------------------------------------------- deck

async fn deck(
    State(s): State<Shared>,
    Path(id): Path<DeckId>,
    Query(q): Query<HashMap<String, String>>,
) -> Response {
    let notes_tab = q.get("tab").is_some_and(|t| t == "notes");
    s.with(move |i| {
        let found = i.store.deck(id).and_then(|d| match d {
            Some(d) => Ok(Some((
                i.store.deck_progress(id, Utc::now())?,
                i.store.items(id)?,
                i.store.notes(id)?,
                d,
            ))),
            None => Ok(None),
        });
        match found {
            Ok(Some((progress, items, notes, d))) => match i.regeneration_plan(id) {
                Ok(plan) => page(view::deck(
                    &d,
                    progress,
                    &items,
                    &notes,
                    &plan,
                    notes_tab,
                    i.notice.take(),
                )),
                Err(e) => fail(e),
            },
            Ok(None) => (StatusCode::NOT_FOUND, Html(view::not_found())).into_response(),
            Err(e) => fail(e),
        }
    })
    .await
}

async fn export(
    State(s): State<Shared>,
    Path(id): Path<DeckId>,
    Query(q): Query<HashMap<String, String>>,
) -> Response {
    let anki = q.contains_key("anki");
    let share = q.contains_key("share");
    s.with(move |i| {
        let Ok(Some(deck)) = i.store.deck(id) else {
            return (StatusCode::NOT_FOUND, Html(view::not_found())).into_response();
        };
        let (body, kind, ext): (Vec<u8>, &str, &str) = if anki {
            match i.store.export_deck(id) {
                Ok(Some(d)) => (
                    meno_core::anki::to_anki_tsv(&d).into_bytes(),
                    "text/plain; charset=utf-8",
                    "txt",
                ),
                Ok(None) => {
                    return (StatusCode::NOT_FOUND, Html(view::not_found())).into_response()
                }
                Err(e) => return fail(e),
            }
        } else {
            match archive::export(&i.store, id, ExportOptions { progress: !share }) {
                Ok(bytes) => (bytes, "application/zip", "meno"),
                Err(e) => return fail(e),
            }
        };
        let name: String = archive::file_name(&deck.name)
            .trim_end_matches(".meno")
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || c == '-' {
                    c
                } else {
                    '_'
                }
            })
            .collect();
        (
            [
                (header::CONTENT_TYPE, kind.to_string()),
                (
                    header::CONTENT_DISPOSITION,
                    format!("attachment; filename=\"{name}.{ext}\""),
                ),
            ],
            body,
        )
            .into_response()
    })
    .await
}

async fn delete_deck(State(s): State<Shared>, Path(id): Path<DeckId>) -> Response {
    s.with(move |i| {
        match i.store.delete_deck(id) {
            Ok(()) => i.notify("Deck deleted", false),
            Err(e) => i.notify(e.to_string(), true),
        }
        to("/")
    })
    .await
}

#[derive(serde::Deserialize)]
struct TextForm {
    text: String,
}

async fn add_items(
    State(s): State<Shared>,
    Path(id): Path<DeckId>,
    Form(f): Form<TextForm>,
) -> Response {
    s.with(move |i| {
        match parse_deck(&f.text) {
            Err(e) => i.notify(format!("Could not read that: {e}"), true),
            Ok(d) if d.items.is_empty() => i.notify("That text contains no questions", true),
            Ok(d) => {
                let mut added = 0;
                for item in &d.items {
                    match i.store.add_item(id, item, Source::Human) {
                        Ok(_) => added += 1,
                        Err(e) => {
                            i.notify(e.to_string(), true);
                            return to(format!("/decks/{id}"));
                        }
                    }
                }
                i.notify(
                    format!(
                        "Added {added} question{}",
                        if added == 1 { "" } else { "s" }
                    ),
                    false,
                );
            }
        }
        to(format!("/decks/{id}"))
    })
    .await
}

async fn generate(State(s): State<Shared>, Path(id): Path<DeckId>) -> Response {
    s.with(move |i| {
        match i.generate_for_deck(id, Vec::new()) {
            Ok(()) => i.notify("Generating new questions in the background…", false),
            Err(e) => i.notify(e, true),
        }
        to(format!("/decks/{id}"))
    })
    .await
}

/// Replace the deck's questions with a fresh set written from its notes. The
/// page asked first; the old questions go only once the new ones arrive.
async fn regenerate(State(s): State<Shared>, Path(id): Path<DeckId>) -> Response {
    s.with(move |i| {
        match i.regenerate_deck(id) {
            Ok(plan) => i.notify(
                format!(
                    "Regenerating: writing {} questions from your notes. The old ones stay until the new ones arrive…",
                    plan.count
                ),
                false,
            ),
            Err(e) => i.notify(e, true),
        }
        to(format!("/decks/{id}"))
    })
    .await
}

async fn flag_item(State(s): State<Shared>, Path(id): Path<i64>) -> Response {
    s.with(move |i| match i.store.item(id) {
        Ok(Some(item)) => {
            if let Err(e) = i.store.set_flagged(id, !item.flagged) {
                i.notify(e.to_string(), true);
            }
            to(format!("/decks/{}", item.deck_id))
        }
        Ok(None) => to("/"),
        Err(e) => fail(e),
    })
    .await
}

async fn edit_form(State(s): State<Shared>, Path(id): Path<i64>) -> Response {
    s.with(move |i| match i.store.item(id) {
        Ok(Some(item)) => {
            let text = meno_core::format::write_item(&item.draft);
            page(view::edit_item(&item, &text, i.notice.take()))
        }
        Ok(None) => to("/"),
        Err(e) => fail(e),
    })
    .await
}

async fn edit_save(
    State(s): State<Shared>,
    Path(id): Path<i64>,
    Form(f): Form<TextForm>,
) -> Response {
    s.with(move |i| {
        let Ok(Some(item)) = i.store.item(id) else {
            return to("/");
        };
        let back = format!("/decks/{}", item.deck_id);
        let draft = match parse_deck(&f.text) {
            Ok(mut d) if d.items.len() == 1 => d.items.remove(0),
            Ok(_) => {
                i.notify("Edit one question at a time", true);
                return to(format!("/items/{id}/edit"));
            }
            Err(e) => {
                i.notify(format!("Could not read that: {e}"), true);
                return to(format!("/items/{id}/edit"));
            }
        };
        match i.store.update_item(id, &draft) {
            Ok(()) => i.notify("Question saved", false),
            Err(e) => i.notify(meno_core::friendly::user_message(&e), true),
        }
        to(back)
    })
    .await
}

async fn delete_item(State(s): State<Shared>, Path(id): Path<i64>) -> Response {
    s.with(move |i| match i.store.item(id) {
        Ok(Some(item)) => {
            if let Err(e) = i.store.delete_item(id) {
                i.notify(e.to_string(), true);
            }
            to(format!("/decks/{}", item.deck_id))
        }
        Ok(None) => to("/"),
        Err(e) => fail(e),
    })
    .await
}

// -------------------------------------------------------------------- study

#[derive(serde::Deserialize)]
struct StudyForm {
    mode: String,
    #[serde(default)]
    tag: String,
}

async fn study(
    State(s): State<Shared>,
    Path(id): Path<DeckId>,
    Form(f): Form<StudyForm>,
) -> Response {
    s.with(move |i| {
        let started = match f.mode.as_str() {
            "test" => i.start_test(id, Some(f.tag).filter(|t| !t.is_empty())),
            "cards" => i.start_cards(Some(vec![id])),
            "endless" => i.start_endless(id),
            other => Err(format!("Unknown study mode \"{other}\"")),
        };
        match started {
            Ok(run) => to(format!("/run/{run}")),
            Err(e) => {
                i.notify(e, true);
                to(format!("/decks/{id}"))
            }
        }
    })
    .await
}

async fn study_all(State(s): State<Shared>) -> Response {
    s.with(|i| match i.start_cards(None) {
        Ok(run) => to(format!("/run/{run}")),
        Err(e) => {
            i.notify(e, true);
            to("/")
        }
    })
    .await
}

async fn run_page(State(s): State<Shared>, Path(id): Path<String>) -> Response {
    s.with(move |i| {
        let poll = i.poll_ms(&id);
        let notice = i.notice.take();
        match i.session(&id) {
            None => to("/"),
            Some(Session::Run(run)) => page(view::run_page(&id, run, &i.cfg, poll, notice)),
            Some(Session::Done(r)) => page(view::results(&id, r, poll, notice)),
        }
    })
    .await
}

/// Reply to a session event: the refreshed run, or a move to wherever it led.
fn reply(
    i: &mut crate::state::Inner,
    h: &HeaderMap,
    id: &str,
    outcome: Option<Outcome>,
) -> Response {
    match outcome {
        None => go(h, "/".into()),
        Some(Outcome::Leave(deck)) => go(h, deck_url(deck)),
        Some(Outcome::Results) => go(h, format!("/run/{id}")),
        Some(Outcome::Stay) if !htmx(h) => to(format!("/run/{id}")),
        Some(Outcome::Stay) => {
            let poll = i.poll_ms(id);
            let notice = i.notice.take();
            match i.session(id) {
                Some(Session::Run(run)) => page(view::run_fragment(id, run, &i.cfg, poll, notice)),
                _ => go(h, format!("/run/{id}")),
            }
        }
    }
}

async fn run_view(State(s): State<Shared>, Path(id): Path<String>, h: HeaderMap) -> Response {
    s.with(move |i| {
        let outcome = i.tick(&id);
        reply(i, &h, &id, outcome)
    })
    .await
}

async fn run_act(
    State(s): State<Shared>,
    Path(id): Path<String>,
    h: HeaderMap,
    Form(fields): Form<Vec<(String, String)>>,
) -> Response {
    s.with(move |i| {
        let outcome = i.act(&id, &fields);
        reply(i, &h, &id, outcome)
    })
    .await
}

// -------------------------------------------------------------------- stats

async fn stats(State(s): State<Shared>) -> Response {
    s.with(|i| {
        let offset = Local::now().offset().local_minus_utc();
        match i.store.stats(Utc::now(), offset) {
            Ok(st) => page(view::stats(&st, i.notice.take())),
            Err(e) => fail(e),
        }
    })
    .await
}

// ----------------------------------------------------------------- settings

fn conn(i: &crate::state::Inner) -> String {
    view::conn_fragment(i.conn_status.as_deref(), i.running_jobs() > 0)
}

async fn settings_page(State(s): State<Shared>) -> Response {
    s.with(|i| {
        let c = conn(i);
        page(view::settings(&i.cfg, &c, i.notice.take()))
    })
    .await
}

async fn settings_save(State(s): State<Shared>, Form(f): Form<Vec<(String, String)>>) -> Response {
    s.with(move |i| {
        let mut draft = i.cfg.clone();
        let mut errors = Vec::new();
        for (n, setting) in settings::all().iter().enumerate() {
            let key = format!("s{n}");
            let result = if setting.picks.is_some() {
                // Every box ticked is a value under the same name, and the
                // hidden empty one says the field was on the form.
                let sent: Vec<&str> = f
                    .iter()
                    .filter(|(k, _)| *k == key)
                    .map(|(_, v)| v.as_str())
                    .collect();
                if sent.is_empty() {
                    continue;
                }
                let ticked: Vec<String> = sent
                    .into_iter()
                    .filter(|v| !v.is_empty())
                    .map(String::from)
                    .collect();
                setting.set_picked(&mut draft, &ticked)
            } else if setting.toggle {
                let want = f.iter().any(|(k, _)| *k == key);
                if (setting.get(&draft) == "yes") == want {
                    continue;
                }
                setting.set(&mut draft, "")
            } else {
                // A field the form did not send is left as it is.
                let Some((_, given)) = f.iter().rev().find(|(k, _)| *k == key) else {
                    continue;
                };
                if setting.secret && given.is_empty() {
                    continue;
                }
                setting.set(&mut draft, given)
            };
            if let Err(e) = result {
                errors.push(e);
            }
        }
        if !errors.is_empty() {
            let notice = crate::state::Notice {
                text: errors.join(". "),
                error: true,
            };
            let c = conn(i);
            return (
                StatusCode::UNPROCESSABLE_ENTITY,
                page(view::settings(&draft, &c, Some(notice))),
            )
                .into_response();
        }
        let saved = i.config_path.clone().map(|p| draft.save(&p));
        i.set_config(draft);
        match saved {
            Some(Err(e)) => i.notify(format!("Applied for now, but not saved: {e}"), true),
            _ => i.notify("Settings saved", false),
        }
        to("/settings")
    })
    .await
}

async fn settings_test(State(s): State<Shared>, h: HeaderMap) -> Response {
    s.with(move |i| {
        i.test_connection();
        if htmx(&h) {
            page(conn(i))
        } else {
            to("/settings")
        }
    })
    .await
}

async fn settings_conn(State(s): State<Shared>) -> Response {
    s.with(|i| page(conn(i))).await
}
