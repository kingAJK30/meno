//! Whole-request tests: the router, the store and the run model together, with
//! a fake model and an in-memory database.

use std::sync::Arc;

use axum::body::Body;
use axum::http::{header, Request, StatusCode};
use axum::Router;
use http_body_util::BodyExt;
use meno_core::config::Config;
use meno_core::llm::FakeLlm;
use meno_core::store::Store;
use tower::ServiceExt;

use crate::{router, Guard, Inner, Shared};

const DECK: &str = "Q: What is 2 + 2?\nA: 4\n\nQ: Capital of France?\nA: Paris\n";

fn app_with(guard: Guard, cfg: Config, replies: &'static [&'static str]) -> (Router, Shared) {
    app_with_llm(guard, cfg, Arc::new(FakeLlm::ok(replies.iter().copied())))
}

fn app_with_llm(
    guard: Guard,
    mut cfg: Config,
    llm: Arc<dyn meno_core::llm::Llm>,
) -> (Router, Shared) {
    // One model call at a time keeps scripted replies in order.
    cfg.study.second_look = false;
    cfg.study.explain_correct = false;
    // No real Tesseract in these tests; one a test names itself is kept.
    if cfg.ocr.command == Config::default().ocr.command {
        cfg.ocr.command = String::new();
    }
    cfg.generation.count = 0;
    let inner = Inner::new(
        Store::open_in_memory().unwrap(),
        cfg,
        None,
        Box::new(move |_| llm.clone()),
    );
    let shared = Shared::new(inner);
    (router(shared.clone(), guard), shared)
}

fn app() -> Router {
    app_with(
        Guard {
            token: None,
            check_host: false,
            ..Default::default()
        },
        Config::default(),
        &[],
    )
    .0
}

struct Reply {
    status: StatusCode,
    location: Option<String>,
    hx_redirect: Option<String>,
    body: String,
    cookie: Option<String>,
    csp: Option<String>,
}

async fn send(app: &Router, req: Request<Body>) -> Reply {
    let res = app.clone().oneshot(req).await.unwrap();
    let h = res.headers().clone();
    let get = |k: &str| h.get(k).map(|v| v.to_str().unwrap().to_string());
    let status = res.status();
    let body =
        String::from_utf8_lossy(&res.into_body().collect().await.unwrap().to_bytes()).to_string();
    Reply {
        status,
        location: get("location"),
        hx_redirect: get("hx-redirect"),
        cookie: get("set-cookie"),
        csp: get("content-security-policy"),
        body,
    }
}

async fn get(app: &Router, uri: &str) -> Reply {
    send(app, Request::get(uri).body(Body::empty()).unwrap()).await
}

fn form(method: &str, uri: &str, body: &str, htmx: bool) -> Request<Body> {
    let mut r = Request::builder()
        .method(method)
        .uri(uri)
        .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded");
    if htmx {
        r = r.header("hx-request", "true");
    }
    r.body(Body::from(body.to_string())).unwrap()
}

async fn post(app: &Router, uri: &str, body: &str) -> Reply {
    send(app, form("POST", uri, body, false)).await
}

async fn act(app: &Router, run: &str, body: &str) -> Reply {
    send(app, form("POST", &format!("/run/{run}/act"), body, true)).await
}

fn enc(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'_' | b'.' => (b as char).to_string(),
            b => format!("%{b:02X}"),
        })
        .collect()
}

/// Import the sample deck and return its page path.
async fn import(app: &Router) -> String {
    let r = post(
        app,
        "/decks/import",
        &format!("text={}&name=Sample", enc(DECK)),
    )
    .await;
    assert_eq!(r.status, StatusCode::SEE_OTHER, "{}", r.body);
    r.location.unwrap()
}

/// The `n` stamp the page's form carries, so a test can post as the browser would.
fn stamp_of(html: &str) -> String {
    let at = html.find(r#"name="n" value=""#).expect("a stamped form") + 16;
    html[at..].split('"').next().unwrap().to_string()
}

async fn run_page(app: &Router, run: &str) -> String {
    get(app, &format!("/run/{run}")).await.body
}

async fn start(app: &Router, deck: &str, mode: &str) -> String {
    let r = post(app, &format!("{deck}/study"), &format!("mode={mode}")).await;
    assert_eq!(r.status, StatusCode::SEE_OTHER, "{}", r.body);
    r.location.unwrap().trim_start_matches("/run/").to_string()
}

#[tokio::test]
async fn import_lists_the_deck_and_shows_its_questions() {
    let app = app();
    let deck = import(&app).await;
    let page = get(&app, &deck).await.body;
    assert!(page.contains("Capital of France?"));
    assert!(page.contains("Imported &quot;Sample&quot;: 2 questions"));
    assert!(
        !get(&app, &deck).await.body.contains("Imported"),
        "the notice shows once"
    );
    assert!(get(&app, "/").await.body.contains("Sample"));
}

#[tokio::test]
async fn a_bad_import_is_reported_not_stored() {
    let app = app();
    let r = post(&app, "/decks/import", "text=not+a+deck").await;
    assert_eq!(r.status, StatusCode::SEE_OTHER);
    let lib = get(&app, "/").await.body;
    assert!(lib.contains("notice error"), "{lib}");
}

#[tokio::test]
async fn flashcards_run_from_import_to_results() {
    let app = app();
    let deck = import(&app).await;
    let run = start(&app, &deck, "cards").await;
    for round in 0..2 {
        let page = run_page(&app, &run).await;
        let r = act(
            &app,
            &run,
            &format!("n={}&act=reveal", enc(&stamp_of(&page))),
        )
        .await;
        let r = act(&app, &run, &format!("n={}&act=g3", enc(&stamp_of(&r.body)))).await;
        assert_eq!(r.status, StatusCode::OK);
        if round == 1 {
            assert_eq!(
                r.hx_redirect.as_deref(),
                Some(format!("/run/{run}").as_str()),
                "the last card goes to the results"
            );
        }
    }
    let results = run_page(&app, &run).await;
    assert!(results.contains("2/2"), "{results}");
    assert!(results.contains("Nothing missed"));
    let stats = get(&app, "/stats").await.body;
    assert!(stats.contains("Sample"));
}

#[tokio::test]
async fn a_wrong_answer_is_shown_with_the_expected_one() {
    let app = app();
    let deck = import(&app).await;
    let run = start(&app, &deck, "endless").await;
    let page = run_page(&app, &run).await;
    let n = stamp_of(&page);
    let r = act(&app, &run, &format!("n={}&act=answer&a=zebra", enc(&n))).await;
    assert!(r.body.contains("Incorrect"));
    assert!(r.body.contains("zebra"));
}

#[tokio::test]
async fn a_stale_form_does_not_answer_the_next_question() {
    let app = app();
    let deck = import(&app).await;
    let run = start(&app, &deck, "endless").await;
    let n = stamp_of(&run_page(&app, &run).await);
    let r = act(&app, &run, &format!("n={}&act=answer&a=x", enc(&n))).await;
    assert!(r.body.contains("Incorrect"));
    // The same form again, as a double click would send it: nothing changes.
    let again = act(&app, &run, &format!("n={}&act=answer&a=x", enc(&n))).await;
    assert!(again.body.contains("Incorrect"));
    assert_eq!(stamp_of(&again.body), stamp_of(&r.body));
}

#[tokio::test]
async fn flashcards_reveal_then_rate() {
    let app = app();
    let deck = import(&app).await;
    let run = start(&app, &deck, "cards").await;
    for _ in 0..2 {
        let page = run_page(&app, &run).await;
        assert!(page.contains("Show answer"));
        let r = act(
            &app,
            &run,
            &format!("n={}&act=reveal", enc(&stamp_of(&page))),
        )
        .await;
        assert!(r.body.contains("How well did you remember?"));
        let r = act(&app, &run, &format!("n={}&act=g3", enc(&stamp_of(&r.body)))).await;
        assert_eq!(r.status, StatusCode::OK);
    }
    assert!(run_page(&app, &run).await.contains("Nothing missed"));
    assert!(get(&app, "/").await.body.contains("Sample"));
}

#[tokio::test]
async fn endless_ends_without_asking_and_reports_improvement() {
    let app = app();
    let deck = import(&app).await;
    let run = start(&app, &deck, "endless").await;
    let page = run_page(&app, &run).await;
    assert!(page.contains("I don&#39;t know") || page.contains("I don't know"));
    let r = act(
        &app,
        &run,
        &format!("n={}&act=giveup", enc(&stamp_of(&page))),
    )
    .await;
    assert!(r.body.contains("Incorrect"));
    let r = act(
        &app,
        &run,
        &format!("n={}&act=next", enc(&stamp_of(&r.body))),
    )
    .await;
    assert_eq!(r.status, StatusCode::OK);
    let r = act(&app, &run, "act=end").await;
    assert_eq!(
        r.hx_redirect.as_deref(),
        Some(format!("/run/{run}").as_str())
    );
    assert!(run_page(&app, &run).await.contains("Improvement"));
}

#[tokio::test]
async fn ending_before_answering_goes_back_to_the_deck() {
    let app = app();
    let deck = import(&app).await;
    let run = start(&app, &deck, "endless").await;
    let r = act(&app, &run, "act=end").await;
    assert_eq!(r.hx_redirect.as_deref(), Some(deck.as_str()));
    assert_eq!(
        get(&app, &format!("/run/{run}")).await.location.as_deref(),
        Some("/")
    );
}

#[tokio::test]
async fn plain_forms_work_without_htmx() {
    let app = app();
    let deck = import(&app).await;
    let run = start(&app, &deck, "cards").await;
    let n = stamp_of(&run_page(&app, &run).await);
    let r = post(
        &app,
        &format!("/run/{run}/act"),
        &format!("n={}&act=reveal", enc(&n)),
    )
    .await;
    assert_eq!(r.location.as_deref(), Some(format!("/run/{run}").as_str()));
    assert!(run_page(&app, &run).await.contains("How well"));
}

#[tokio::test]
async fn questions_can_be_added_and_deleted() {
    let app = app();
    let deck = import(&app).await;
    let r = post(
        &app,
        &format!("{deck}/add"),
        &format!("text={}", enc("Q: Largest planet?\nA: Jupiter\n")),
    )
    .await;
    assert_eq!(r.status, StatusCode::SEE_OTHER);
    let page = get(&app, &deck).await.body;
    assert!(page.contains("Largest planet?"));
    let id = page
        .split("/items/")
        .last()
        .unwrap()
        .split('/')
        .next()
        .unwrap()
        .to_string();
    post(&app, &format!("/items/{id}/delete"), "").await;
    let after = get(&app, &deck).await.body;
    assert!(after.contains("Capital of France?") && !after.contains("Largest planet?"));
}

#[tokio::test]
async fn export_downloads_a_meno_archive_and_anki_text() {
    let app = app();
    let deck = import(&app).await;
    let r = get_raw(&app, &format!("{deck}/export")).await;
    assert!(r.0.starts_with(b"PK"), "a .meno file is a zip");
    assert!(r.1.contains(".meno"), "{}", r.1);
    let archive = meno_core::archive::read(&r.0).unwrap();
    assert_eq!(archive.summary().questions, 2);
    assert!(archive.summary().progress);
    let shared = get_raw(&app, &format!("{deck}/export?share=1")).await;
    assert!(
        !meno_core::archive::read(&shared.0)
            .unwrap()
            .summary()
            .progress
    );
    let anki = get(&app, &format!("{deck}/export?anki=1")).await;
    assert!(anki.body.contains('\t'));
}

#[tokio::test]
async fn deck_text_is_escaped() {
    let app = app();
    let r = post(
        &app,
        "/decks/import",
        &format!(
            "text={}&name=x",
            enc("Q: <script>alert(1)</script>\nA: a\n")
        ),
    )
    .await;
    let page = get(&app, &r.location.unwrap()).await.body;
    assert!(!page.contains("<script>alert"));
    assert!(page.contains("&lt;script&gt;"));
}

#[tokio::test]
async fn settings_save_validates_and_never_shows_the_key() {
    let (app, shared) = app_with(
        Guard {
            token: None,
            check_host: false,
            ..Default::default()
        },
        Config::default(),
        &[],
    );
    let page = get(&app, "/settings").await.body;
    assert!(page.contains("Server URL"));
    let at = field;
    let (url, model) = (at("Server URL"), at("Model"));
    let bad = post(&app, "/settings", &format!("{url}=ftp%3A%2F%2Fnope")).await;
    assert_eq!(bad.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(bad.body.contains("must start with http"));
    let body = format!(
        "{url}=http%3A%2F%2Fhost%3A1%2Fv1&{model}=m&{}=sk-secret-value&{}=30&{}=2",
        at("API key"),
        at("Questions to write at first"),
        at("Endless auto-advance (seconds)")
    );
    let ok = post(&app, "/settings", &body).await;
    assert_eq!(ok.status, StatusCode::SEE_OTHER, "{}", ok.body);
    let cfg = shared.with(|i| i.cfg.clone()).await;
    assert_eq!(cfg.llm.base_url, "http://host:1/v1");
    assert_eq!(cfg.llm.api_key, "sk-secret-value");
    assert!(!get(&app, "/settings")
        .await
        .body
        .contains("sk-secret-value"));
    // Saving again with the key field blank keeps it.
    post(
        &app,
        "/settings",
        &format!("{url}=http%3A%2F%2Fhost%3A1%2Fv1"),
    )
    .await;
    assert_eq!(
        shared.with(|i| i.cfg.llm.api_key.clone()).await,
        "sk-secret-value"
    );
}

// ---------------------------------------------------------------------- auth

fn guarded() -> Router {
    app_with(
        Guard {
            token: Some("correct-horse".into()),
            check_host: false,
            ..Default::default()
        },
        Config::default(),
        &[],
    )
    .0
}

#[tokio::test]
async fn without_the_token_pages_redirect_to_login_and_actions_are_refused() {
    let app = guarded();
    let r = get(&app, "/").await;
    assert_eq!(r.location.as_deref(), Some("/login"));
    assert_eq!(
        post(&app, "/decks/import", "text=x").await.status,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(get(&app, "/static/style.css").await.status, StatusCode::OK);
}

#[tokio::test]
async fn login_sets_a_cookie_that_opens_the_pages() {
    let app = guarded();
    let bad = post(&app, "/login", "token=wrong-wrong").await;
    assert_eq!(bad.status, StatusCode::UNAUTHORIZED);
    assert!(bad.cookie.is_none());
    let ok = post(&app, "/login", "token=correct-horse").await;
    let cookie = ok.cookie.expect("a cookie");
    assert!(cookie.contains("HttpOnly") && cookie.contains("SameSite=Strict"));
    let pair = cookie.split(';').next().unwrap();
    let r = send(
        &app,
        Request::get("/")
            .header(header::COOKIE, pair)
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(r.status, StatusCode::OK);
}

#[tokio::test]
async fn a_bearer_token_works_and_a_wrong_one_does_not() {
    let app = guarded();
    let with = |t: &str| {
        Request::get("/")
            .header(header::AUTHORIZATION, format!("Bearer {t}"))
            .body(Body::empty())
            .unwrap()
    };
    assert_eq!(
        send(&app, with("correct-horse")).await.status,
        StatusCode::OK
    );
    assert_ne!(
        send(&app, with("correct-horsf")).await.status,
        StatusCode::OK
    );
}

#[tokio::test]
async fn cross_origin_posts_are_refused() {
    let app = app();
    let req = Request::post("/decks/import")
        .header(header::HOST, "localhost:7878")
        .header(header::ORIGIN, "http://evil.example")
        .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
        .body(Body::from("text=x"))
        .unwrap();
    assert_eq!(send(&app, req).await.status, StatusCode::FORBIDDEN);
    let same = Request::post("/decks/import")
        .header(header::HOST, "localhost:7878")
        .header(header::ORIGIN, "http://localhost:7878")
        .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
        .body(Body::from("text=x"))
        .unwrap();
    assert_ne!(send(&app, same).await.status, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn loopback_without_a_token_refuses_foreign_host_names() {
    let (app, _) = app_with(
        Guard {
            token: None,
            check_host: true,
            ..Default::default()
        },
        Config::default(),
        &[],
    );
    let req = |host: &str| {
        Request::get("/")
            .header(header::HOST, host)
            .body(Body::empty())
            .unwrap()
    };
    assert_eq!(
        send(&app, req("localhost:7878")).await.status,
        StatusCode::OK
    );
    assert_eq!(
        send(&app, req("rebind.example")).await.status,
        StatusCode::BAD_REQUEST
    );
}

#[tokio::test]
async fn the_referrer_policy_keeps_origin_headers_working() {
    // `no-referrer` makes browsers send `Origin: null` on form posts, which
    // the same-origin check would then refuse.
    let res = app()
        .oneshot(Request::get("/").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(res.headers()["referrer-policy"], "same-origin");
}

#[tokio::test]
async fn a_null_origin_is_refused() {
    let req = Request::post("/decks/import")
        .header(header::HOST, "localhost:7878")
        .header(header::ORIGIN, "null")
        .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
        .body(Body::from("text=x"))
        .unwrap();
    assert_eq!(send(&app(), req).await.status, StatusCode::FORBIDDEN);
}

// ------------------------------------------------------------ notes and files

/// The raw body of a response and its content-disposition.
async fn get_raw(app: &Router, uri: &str) -> (Vec<u8>, String) {
    let res = app
        .clone()
        .oneshot(Request::get(uri).body(Body::empty()).unwrap())
        .await
        .unwrap();
    let disp = res
        .headers()
        .get(header::CONTENT_DISPOSITION)
        .map(|v| v.to_str().unwrap().to_string())
        .unwrap_or_default();
    (
        res.into_body().collect().await.unwrap().to_bytes().to_vec(),
        disp,
    )
}

fn multipart(uri: &str, fields: &[(&str, &str)], files: &[(&str, &str, &[u8])]) -> Request<Body> {
    let boundary = "XBOUNDARYX";
    let mut body: Vec<u8> = Vec::new();
    for (k, v) in fields {
        body.extend(
            format!("--{boundary}\r\nContent-Disposition: form-data; name=\"{k}\"\r\n\r\n{v}\r\n")
                .bytes(),
        );
    }
    for (k, name, bytes) in files {
        body.extend(format!("--{boundary}\r\nContent-Disposition: form-data; name=\"{k}\"; filename=\"{name}\"\r\nContent-Type: application/octet-stream\r\n\r\n").bytes());
        body.extend_from_slice(bytes);
        body.extend(b"\r\n");
    }
    body.extend(format!("--{boundary}--\r\n").bytes());
    Request::post(uri)
        .header(
            header::CONTENT_TYPE,
            format!("multipart/form-data; boundary={boundary}"),
        )
        .body(Body::from(body))
        .unwrap()
}

const CATS: &str = r#"["Cells","Energy"]"#;
const GEN: &str = r#"[{"type":"short","question":"What makes ATP?","answers":["Mitochondria"]}]"#;
const PASS: &str = r#"{"correct":5,"clear":5,"answerable":5,"duplicate":false,"reason":"ok"}"#;

/// Wait until the background job has delivered its result.
async fn settle(shared: &Shared, deck: i64, items: usize) {
    for _ in 0..200 {
        let n = shared
            .with(move |i| i.store.items(deck).unwrap().len())
            .await;
        if n >= items {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    panic!("the questions never arrived");
}

#[tokio::test]
async fn a_deck_is_made_from_uploaded_notes_and_questions_are_written() {
    let (app, shared) = app_with(
        Guard {
            token: None,
            check_host: false,
            ..Default::default()
        },
        Config::default(),
        &[CATS, GEN, PASS],
    );
    let r = send(
        &app,
        multipart(
            "/decks/new",
            &[("name", "Cells")],
            &[
                ("notes", "cells.md", b"Mitochondria make ATP."),
                ("notes", "x.exe", b"no"),
            ],
        ),
    )
    .await;
    assert_eq!(r.status, StatusCode::SEE_OTHER, "{}", r.body);
    let deck = shared.with(|i| i.store.decks().unwrap()[0].id).await;
    assert_eq!(
        r.location.as_deref(),
        Some(format!("/decks/{deck}").as_str())
    );
    settle(&shared, deck, 1).await;
    let page = get(&app, &format!("/decks/{deck}")).await.body;
    assert!(page.contains("What makes ATP?"), "{page}");
    assert!(
        page.contains("Notes <span class=\"dim\">1</span>"),
        "{page}"
    );
    let notes = get(&app, &format!("/decks/{deck}?tab=notes")).await.body;
    assert!(
        notes.contains("cells.md"),
        "the notes tab lists its notes: {notes}"
    );
    assert!(!notes.contains("x.exe") && !page.contains("x.exe"));
}

/// Wait until nothing is being read or written in the background, applying what
/// finished, the way a page load does.
async fn settle_jobs(shared: &Shared) {
    for _ in 0..400 {
        let idle = shared.with(|i| !i.busy()).await;
        if idle {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    panic!("the background work never finished");
}

#[tokio::test]
async fn a_new_deck_with_unreadable_notes_is_not_kept() {
    let (app, shared) = app_with(open_guard(), Config::default(), &[]);
    let r = send(
        &app,
        multipart(
            "/decks/new",
            &[("name", "Empty")],
            &[("notes", "e.txt", b"  \n ")],
        ),
    )
    .await;
    assert!(
        r.location
            .as_deref()
            .is_some_and(|l| l.starts_with("/decks/")),
        "the deck exists while its notes are read: {:?}",
        r.location
    );
    settle_jobs(&shared).await;
    let page = get(&app, "/").await.body;
    assert!(page.contains("no text found"), "{page}");
    assert!(!page.contains(">Empty<"), "no deck was kept");
    let none = send(&app, multipart("/decks/new", &[("name", "X")], &[])).await;
    assert_eq!(none.location.as_deref(), Some("/"));
}

#[tokio::test]
async fn notes_are_added_to_an_existing_deck_and_deleted_keeping_questions() {
    let (app, shared) = app_with(
        Guard {
            token: None,
            check_host: false,
            ..Default::default()
        },
        Config::default(),
        &[],
    );
    let deck = import(&app).await;
    let id: i64 = deck.rsplit('/').next().unwrap().parse().unwrap();
    send(
        &app,
        multipart(
            &format!("{deck}/notes"),
            &[],
            &[("notes", "a.txt", b"alpha")],
        ),
    )
    .await;
    settle_jobs(&shared).await;
    let note = shared.with(move |i| i.store.notes(id).unwrap()[0].id).await;
    assert!(
        !get(&app, &deck).await.body.contains("a.txt"),
        "notes are on their own tab"
    );
    assert!(get(&app, &format!("{deck}?tab=notes"))
        .await
        .body
        .contains("a.txt"));
    post(&app, &format!("/notes/{note}/delete"), "").await;
    assert!(
        shared
            .with(move |i| i.store.notes(id).unwrap().is_empty())
            .await
    );
    assert_eq!(
        shared.with(move |i| i.store.items(id).unwrap().len()).await,
        2
    );
}

#[tokio::test]
async fn an_image_is_shown_for_checking_before_it_is_kept() {
    let mut cfg = Config::default();
    cfg.llm.vision_model = "llava".into();
    let (app, shared) = app_with(
        Guard {
            token: None,
            check_host: false,
            ..Default::default()
        },
        cfg,
        &["The nucleus holds DNA.", CATS, GEN, PASS],
    );
    let r = send(
        &app,
        multipart(
            "/decks/new",
            &[("name", "Slides")],
            &[("notes", "s.png", &png(1, 1))],
        ),
    )
    .await;
    let deck = shared.with(|i| i.store.decks().unwrap()[0].id).await;
    assert_eq!(
        r.location.as_deref(),
        Some(format!("/decks/{deck}").as_str()),
        "the upload returns at once, to the deck"
    );
    settle_jobs(&shared).await;
    let status = get(&app, "/status").await.body;
    assert!(status.contains(r#""review":true"#), "{status}");
    let page = get(&app, "/notes/review").await.body;
    assert!(page.contains("The nucleus holds DNA."), "{page}");
    assert!(
        shared
            .with(move |i| i.store.notes(deck).unwrap().is_empty())
            .await
    );
    let done = post(&app, "/notes/review", "keep=0").await;
    assert_eq!(
        done.location.as_deref(),
        Some(format!("/decks/{deck}").as_str())
    );
    assert_eq!(
        shared
            .with(move |i| i.store.notes(deck).unwrap().len())
            .await,
        1
    );
    settle(&shared, deck, 1).await;
}

#[tokio::test]
async fn an_uploaded_meno_file_imports_and_a_name_clash_asks_what_to_do() {
    let app = app();
    let deck = import(&app).await;
    let (bytes, _) = get_raw(&app, &format!("{deck}/export")).await;
    let r = send(
        &app,
        multipart("/decks/import/file", &[], &[("file", "d.meno", &bytes)]),
    )
    .await;
    assert_eq!(
        r.location.as_deref(),
        Some("/decks/import/clash"),
        "the name is taken"
    );
    let page = get(&app, "/decks/import/clash").await.body;
    assert!(page.contains("already exists"), "{page}");
    let done = post(&app, "/decks/import/clash", "choice=new").await;
    let new = done.location.unwrap();
    assert_ne!(new, deck);
    assert!(get(&app, &new).await.body.contains("(2)"));
    // Nothing pending any more.
    assert_eq!(
        get(&app, "/decks/import/clash").await.location.as_deref(),
        Some("/")
    );

    let r = send(
        &app,
        multipart("/decks/import/file", &[], &[("file", "d.meno", &bytes)]),
    )
    .await;
    assert_eq!(r.location.as_deref(), Some("/decks/import/clash"));
    post(&app, "/decks/import/clash", "choice=replace").await;
    let library = get(&app, "/").await.body;
    assert!(library.matches("/decks/").count() >= 2);
}

#[tokio::test]
async fn a_text_deck_can_be_uploaded_and_a_bad_file_is_refused() {
    let app = app();
    let r = send(
        &app,
        multipart(
            "/decks/import/file",
            &[("name", "Geo")],
            &[("file", "g.txt", DECK.as_bytes())],
        ),
    )
    .await;
    assert!(r.location.unwrap().starts_with("/decks/"));
    let bad = send(
        &app,
        multipart("/decks/import/file", &[], &[("file", "x.meno", b"junk")]),
    )
    .await;
    assert_eq!(bad.location.as_deref(), Some("/"));
    assert!(get(&app, "/")
        .await
        .body
        .contains("Could not read that deck"));
}

/// A real, tiny PNG: images are decoded before they are sent to the model.
fn png(w: u32, h: u32) -> Vec<u8> {
    let mut out = Vec::new();
    image::DynamicImage::new_rgb8(w, h)
        .write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png)
        .unwrap();
    out
}

// ------------------------------------------------------------ OCR languages

/// A stand-in `tesseract` that has English, French and Spanish.
#[cfg(unix)]
fn fake_tesseract(tag: &str) -> (std::path::PathBuf, String) {
    use std::os::unix::fs::PermissionsExt;
    let dir = std::env::temp_dir().join(format!("meno-web-tess-{tag}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let script = dir.join("tesseract");
    std::fs::write(
        &script,
        "#!/bin/sh\necho 'List of available languages in \"/x\" (4):'\necho eng\necho fra\necho osd\necho spa\n",
    )
    .unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    let cmd = script.to_string_lossy().to_string();
    (dir, cmd)
}

fn open_guard() -> Guard {
    Guard {
        token: None,
        check_host: false,
        ..Default::default()
    }
}

/// The form field name of the setting with this label.
fn field(label: &str) -> String {
    meno_core::settings::all()
        .iter()
        .find(|s| s.label == label)
        .unwrap_or_else(|| panic!("no setting called {label}"))
        .key()
}

fn languages_index() -> String {
    field("OCR languages")
}

#[cfg(unix)]
#[tokio::test]
async fn ocr_languages_are_check_boxes_named_in_words() {
    let (dir, cmd) = fake_tesseract("boxes");
    let mut cfg = Config::default();
    cfg.ocr.command = cmd;
    cfg.ocr.languages = "spa+eng".into();
    let (app, _) = app_with(open_guard(), cfg, &[]);
    let n = languages_index();
    let page = get(&app, "/settings").await.body;
    let box_for = |code: &str, name: &str, on: bool| {
        format!(
            r#"<input type="checkbox" name="{n}" value="{code}" {}> {name}</label>"#,
            if on { "checked" } else { "" }
        )
    };
    assert!(page.contains(&box_for("spa", "Spanish", true)), "{page}");
    assert!(page.contains(&box_for("eng", "English", true)));
    assert!(page.contains(&box_for("fra", "French", false)));
    assert!(!page.contains("osd"), "orientation data is not a language");
    assert!(
        page.contains(&format!(r#"<input type="hidden" name="{n}" value="">"#)),
        "the empty field marks the form as carrying the languages"
    );
    std::fs::remove_dir_all(&dir).ok();
}

#[cfg(unix)]
#[tokio::test]
async fn ticked_languages_are_saved_english_last_and_none_is_refused() {
    let (dir, cmd) = fake_tesseract("save");
    let mut cfg = Config::default();
    cfg.ocr.command = cmd;
    let (app, shared) = app_with(open_guard(), cfg, &[]);
    let n = languages_index();

    let ok = post(&app, "/settings", &format!("{n}=&{n}=eng&{n}=spa")).await;
    assert_eq!(ok.status, StatusCode::SEE_OTHER, "{}", ok.body);
    assert_eq!(
        shared.with(|i| i.cfg.ocr.languages.clone()).await,
        "spa+eng"
    );

    let none = post(&app, "/settings", &format!("{n}=")).await;
    assert_eq!(none.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(none.body.contains("choose at least one language"));
    assert_eq!(
        shared.with(|i| i.cfg.ocr.languages.clone()).await,
        "spa+eng",
        "a refused save changes nothing"
    );

    // A form without the field (other settings only) leaves it alone.
    post(
        &app,
        "/settings",
        &format!("{}=9", field("Questions to write at first")),
    )
    .await;
    assert_eq!(
        shared.with(|i| i.cfg.ocr.languages.clone()).await,
        "spa+eng"
    );
    std::fs::remove_dir_all(&dir).ok();
}

#[tokio::test]
async fn without_tesseract_the_page_says_why_and_the_value_is_kept() {
    let mut cfg = Config::default();
    cfg.ocr.command = "definitely-not-a-tesseract".into();
    cfg.ocr.languages = "spa+eng".into();
    let (app, shared) = app_with(open_guard(), cfg, &[]);
    let n = languages_index();
    let page = get(&app, "/settings").await.body;
    assert!(page.contains("Cannot list the choices"), "{page}");
    assert!(page.contains("Tesseract is not installed"));
    assert!(page.contains("Spanish, English"), "says what is set now");
    assert!(
        !page.contains(&format!(r#"name="{n}""#)),
        "no boxes, so saving the form cannot wipe the value"
    );
    // Saving the rest of the form keeps it.
    let ok = post(
        &app,
        "/settings",
        &format!("{}=9", field("Questions to write at first")),
    )
    .await;
    assert_eq!(ok.status, StatusCode::SEE_OTHER);
    assert_eq!(
        shared.with(|i| i.cfg.ocr.languages.clone()).await,
        "spa+eng"
    );
}

// ------------------------------------------------ deck tabs and regenerate

/// A deck of three questions and one note.
async fn deck_with_notes(replies: &'static [&'static str]) -> (Router, Shared, i64) {
    let (app, shared) = app_with(open_guard(), Config::default(), replies);
    let id = three_questions_and_a_note(&shared).await;
    (app, shared, id)
}

/// The same deck, but the model answers only when the test lets it: for checking
/// what the deck looks like while a request is still out.
async fn deck_with_notes_and_a_held_model(
    replies: &'static [&'static str],
) -> (Router, Shared, i64, std::sync::mpsc::Sender<()>) {
    let (tx, rx) = std::sync::mpsc::channel();
    let llm = Arc::new(Held {
        gate: std::sync::Mutex::new(rx),
        inner: FakeLlm::ok(replies.iter().copied()),
    });
    let (app, shared) = app_with_llm(open_guard(), Config::default(), llm);
    let id = three_questions_and_a_note(&shared).await;
    (app, shared, id, tx)
}

/// A model that waits for the test before it answers, then answers from a script.
struct Held {
    gate: std::sync::Mutex<std::sync::mpsc::Receiver<()>>,
    inner: FakeLlm,
}

impl meno_core::llm::Llm for Held {
    fn complete(&self, m: &[meno_core::llm::Message]) -> Result<String, meno_core::llm::LlmError> {
        let _ = self
            .gate
            .lock()
            .unwrap()
            .recv_timeout(std::time::Duration::from_secs(10));
        self.inner.complete(m)
    }
}

async fn three_questions_and_a_note(shared: &Shared) -> i64 {
    shared
        .with(|i| {
            let d = meno_core::format::parse_deck(
                "# Deck: Bio\n\nQ: First old?\nA: a\n\nQ: Second kept?\nA: b\n\nQ: Third old?\nA: c\n",
            )
            .unwrap();
            let deck = i.store.import_deck(&d).unwrap();
            i.store
                .add_note(deck, "cells.md", "Mitochondria make ATP.", &["Mitochondria make ATP.".into()])
                .unwrap();
            deck
        })
        .await
}

async fn questions(shared: &Shared, deck: i64) -> Vec<String> {
    shared
        .with(move |i| {
            i.store
                .items(deck)
                .unwrap()
                .into_iter()
                .map(|q| q.draft.prompt)
                .collect()
        })
        .await
}

#[tokio::test]
async fn a_deck_has_questions_and_notes_tabs() {
    let (app, _, id) = deck_with_notes(&[]).await;
    let q = get(&app, &format!("/decks/{id}")).await.body;
    assert!(q.contains(r#"<nav class="tabs""#), "{q}");
    assert!(q.contains(r#"class="tab on" href="/decks/1" aria-current="page">Questions"#));
    assert!(q.contains(r#"href="/decks/1?tab=notes">Notes <span class="dim">1</span>"#));
    assert!(
        q.contains("First old?") && !q.contains("cells.md"),
        "questions only: {q}"
    );
    assert!(q.contains("Add questions"));

    let n = get(&app, &format!("/decks/{id}?tab=notes")).await.body;
    assert!(n.contains(r#"class="tab on" href="/decks/1?tab=notes" aria-current="page">Notes"#));
    assert!(
        n.contains("cells.md") && !n.contains("First old?"),
        "notes only: {n}"
    );
    assert!(n.contains("Upload notes"));
    assert!(
        n.contains(r#"type="file" name="notes" multiple"#),
        "several files at once: {n}"
    );
}

#[tokio::test]
async fn several_notes_files_are_uploaded_at_once_and_you_land_on_the_notes_tab() {
    let (app, shared, id) = deck_with_notes(&[]).await;
    let r = send(
        &app,
        multipart(
            &format!("/decks/{id}/notes"),
            &[],
            &[
                ("notes", "one.txt", b"alpha one"),
                ("notes", "two.md", b"beta two"),
                ("notes", "three.txt", b"gamma three"),
            ],
        ),
    )
    .await;
    assert_eq!(
        r.location.as_deref(),
        Some(format!("/decks/{id}?tab=notes").as_str())
    );
    settle_jobs(&shared).await;
    let names: Vec<String> = shared
        .with(move |i| {
            i.store
                .notes(id)
                .unwrap()
                .into_iter()
                .map(|n| n.filename)
                .collect()
        })
        .await;
    assert_eq!(names.len(), 4, "{names:?}");
    for n in ["one.txt", "two.md", "three.txt", "cells.md"] {
        assert!(names.iter().any(|x| x == n), "{n} in {names:?}");
    }
    let tab = get(&app, &format!("/decks/{id}?tab=notes")).await.body;
    assert!(
        tab.contains("Notes (4)") && tab.contains("three.txt"),
        "{tab}"
    );
    // Deleting a note comes back to the Notes tab too.
    let note = shared.with(move |i| i.store.notes(id).unwrap()[0].id).await;
    let gone = post(&app, &format!("/notes/{note}/delete"), "").await;
    assert_eq!(
        gone.location.as_deref(),
        Some(format!("/decks/{id}?tab=notes").as_str())
    );
}

#[tokio::test]
async fn the_write_control_adds_or_replaces_and_asks_before_replacing() {
    let (app, _, id) = deck_with_notes(&[]).await;
    let page = get(&app, &format!("/decks/{id}")).await.body;
    assert!(
        page.contains(&format!(r#"action="/decks/{id}/write""#))
            && page.contains(">Generate questions</button>"),
        "{page}"
    );
    assert!(
        page.contains(r#"value="more">Add more questions"#),
        "{page}"
    );
    assert!(
        page.contains(r#"value="replace">Replace them all"#),
        "{page}"
    );
    assert!(
        page.contains("Replace 3 questions with 20 new ones written from your 1 note? Their study history is lost."),
        "{page}"
    );
    assert!(
        !page.contains("Rebuild questions") && !page.contains("Generate more questions"),
        "the two old buttons are one control now"
    );
    // Also reachable from the Notes tab, where notes are added.
    assert!(get(&app, &format!("/decks/{id}?tab=notes"))
        .await
        .body
        .contains(">Generate questions</button>"));
}

#[tokio::test]
async fn writing_questions_posts_to_one_place_and_does_what_was_chosen() {
    let (app, shared, id) = deck_with_notes(&[CATS, GEN, PASS, GEN, PASS]).await;
    let r = post(&app, &format!("/decks/{id}/write"), "how=more").await;
    assert_eq!(r.status, StatusCode::SEE_OTHER);
    settle_regen(&shared, id).await;
    assert_eq!(
        questions(&shared, id).await.len(),
        4,
        "added beside the three"
    );
    let r = post(&app, &format!("/decks/{id}/write"), "how=replace").await;
    assert_eq!(r.status, StatusCode::SEE_OTHER);
    settle_regen(&shared, id).await;
    assert_eq!(questions(&shared, id).await.len(), 1, "replaced them all");
}

#[tokio::test]
async fn regenerate_replaces_every_question_once_the_new_ones_arrive() {
    let (app, shared, id, release) = deck_with_notes_and_a_held_model(&[CATS, GEN, PASS]).await;
    let r = post(&app, &format!("/decks/{id}/regenerate"), "").await;
    assert_eq!(r.status, StatusCode::SEE_OTHER);
    assert_eq!(
        questions(&shared, id).await.len(),
        3,
        "nothing is deleted while the model is still writing"
    );
    // Let the model answer its calls (the categories, the questions, then the check).
    release.send(()).unwrap();
    // Let the model answer both of its calls (the questions, then the check).
    release.send(()).unwrap();
    release.send(()).unwrap();
    settle_regen(&shared, id).await;
    let now = questions(&shared, id).await;
    assert_eq!(now.len(), 1, "{now:?}");
    assert!(
        now.iter().any(|q| q.contains("What makes ATP")),
        "the new one is in"
    );
    assert!(!now.iter().any(|q| q.contains("old?")));
    let page = get(&app, &format!("/decks/{id}")).await.body;
    assert!(page.contains("3 questions replaced with 1 new"), "{page}");
}

/// Wait for the background job and apply its reply, the way a page load does.
async fn settle_regen(shared: &Shared, _deck: i64) {
    for _ in 0..200 {
        let done = shared
            .with(move |i| {
                i.pump();
                i.running_jobs() == 0
            })
            .await;
        if done {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
}

#[tokio::test]
async fn a_regeneration_that_fails_changes_nothing() {
    let (app, shared, id) = deck_with_notes(&[]).await; // the model has nothing to say
    post(&app, &format!("/decks/{id}/regenerate"), "").await;
    for _ in 0..40 {
        let idle = shared
            .with(|i| {
                i.pump();
                i.running_jobs() == 0
            })
            .await;
        if idle {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
    assert_eq!(questions(&shared, id).await.len(), 3);
    let page = get(&app, &format!("/decks/{id}")).await.body;
    assert!(page.contains("your deck is unchanged"), "{page}");
}

#[tokio::test]
async fn regenerate_without_notes_is_disabled_and_refused() {
    let app_and = app_with(open_guard(), Config::default(), &[]);
    let (app, shared) = app_and;
    let deck = import(&app).await;
    let id: i64 = deck.rsplit('/').next().unwrap().parse().unwrap();
    let page = get(&app, &deck).await.body;
    assert!(
        page.contains(r#"value="more">Add more questions"#) && !page.contains(r#"value="replace""#),
        "without notes there is nothing to replace from: {page}"
    );
    let r = post(&app, &format!("/decks/{id}/regenerate"), "").await;
    assert_eq!(r.status, StatusCode::SEE_OTHER);
    assert!(get(&app, &deck).await.body.contains("has no notes"));
    assert_eq!(
        shared.with(move |i| i.store.items(id).unwrap().len()).await,
        2
    );
}

#[tokio::test]
async fn the_library_has_a_study_button_that_starts_endless() {
    let app = app();
    let deck = import(&app).await;
    let page = get(&app, "/").await.body;
    assert!(
        page.contains(&format!(r#"action="{deck}/study""#)),
        "{page}"
    );
    assert!(page.contains(r#"name="mode" value="endless""#));
    assert!(page.contains("Ready to study"));
    let r = post(&app, &format!("{deck}/study"), "mode=endless&tag=").await;
    assert_eq!(r.status, StatusCode::SEE_OTHER);
    assert!(r.location.unwrap().starts_with("/run/"));
}

#[tokio::test]
async fn a_question_can_be_edited_and_a_bad_edit_changes_nothing() {
    let app = app();
    let deck = import(&app).await;
    let page = get(&app, &deck).await.body;
    let id = page
        .split("/items/")
        .nth(1)
        .unwrap()
        .split('/')
        .next()
        .unwrap()
        .to_string();
    let form_page = get(&app, &format!("/items/{id}/edit")).await.body;
    assert!(form_page.contains("What is 2 + 2?"), "{form_page}");
    let r = post(
        &app,
        &format!("/items/{id}/edit"),
        &format!("text={}", enc("Q: Capital of Spain?\nA: Madrid\n")),
    )
    .await;
    assert_eq!(r.status, StatusCode::SEE_OTHER);
    let after = get(&app, &deck).await.body;
    assert!(after.contains("Capital of Spain?") && !after.contains("What is 2 + 2?"));
    let two = post(
        &app,
        &format!("/items/{id}/edit"),
        &format!("text={}", enc("Q: a?\nA: b\n\nQ: c?\nA: d\n")),
    )
    .await;
    assert_eq!(two.status, StatusCode::SEE_OTHER);
    assert!(get(&app, &deck).await.body.contains("Capital of Spain?"));
}

#[tokio::test]
async fn an_unreachable_model_shows_a_banner_on_the_library() {
    let mut cfg = Config::default();
    cfg.llm.base_url = "http://127.0.0.1:1/v1".into();
    cfg.llm.timeout_secs = 1;
    let (app, shared) = app_with(open_guard(), cfg, &[]);
    shared.with(|i| i.test_connection()).await;
    for _ in 0..50 {
        if get(&app, "/").await.body.contains("Open settings") {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    panic!("no banner");
}

/// An endless session whose first question has been given up on, so its
/// feedback is showing. Returns the run id and the page.
async fn endless_in_feedback(app: &Router, deck: &str) -> (String, String) {
    let run = start(app, deck, "endless").await;
    let page = run_page(app, &run).await;
    let r = act(
        app,
        &run,
        &format!("n={}&act=giveup", enc(&stamp_of(&page))),
    )
    .await;
    assert!(r.body.contains("Incorrect"), "{}", r.body);
    (run, r.body)
}

#[tokio::test]
async fn a_question_is_edited_from_the_session_and_you_come_back_to_it() {
    let app = app();
    let deck = import(&app).await;
    let (run, page) = endless_in_feedback(&app, &deck).await;
    assert!(page.contains(r#"value="edit""#) && page.contains(r#"value="delete""#));
    assert!(
        page.contains("<dt>Why</dt>"),
        "the explanation slot is there"
    );
    let r = act(&app, &run, &format!("n={}&act=edit", enc(&stamp_of(&page)))).await;
    let to = r.hx_redirect.expect("a redirect to the editor");
    assert!(
        to.starts_with("/items/") && to.ends_with(&format!("/edit?run={run}")),
        "{to}"
    );
    let form_page = get(&app, &to).await.body;
    assert!(
        form_page.contains(&format!(r#"name="run" value="{run}""#)),
        "{form_page}"
    );
    assert!(
        form_page.contains(&format!(r#"href="/run/{run}""#)),
        "cancel returns to the session"
    );
    let saved = post(
        &app,
        to.split('?').next().unwrap(),
        &format!("run={run}&text={}", enc("Q: Rewritten question?\nA: yes\n")),
    )
    .await;
    assert_eq!(
        saved.location.as_deref(),
        Some(format!("/run/{run}").as_str())
    );
    assert!(
        run_page(&app, &run).await.contains("Rewritten question?"),
        "the session shows the new text"
    );
}

#[tokio::test]
async fn a_question_is_deleted_from_the_session_after_asking_twice() {
    let app = app();
    let deck = import(&app).await;
    let (run, page) = endless_in_feedback(&app, &deck).await;
    let before = get(&app, &deck).await.body;
    let n = enc(&stamp_of(&page));
    act(&app, &run, &format!("n={n}&act=delete")).await;
    assert_eq!(
        get(&app, &deck).await.body,
        before,
        "the first press only asks"
    );
    let r = act(&app, &run, &format!("n={n}&act=delete")).await;
    assert_eq!(r.status, StatusCode::OK);
    let after = get(&app, &deck).await.body;
    assert_ne!(after, before, "the question is gone from the deck");
}

#[tokio::test]
async fn the_stats_page_lists_the_questions_to_work_on_and_accuracy_by_type() {
    let app = app();
    let deck = import(&app).await;
    let (run, page) = endless_in_feedback(&app, &deck).await;
    act(&app, &run, &format!("n={}&act=next", enc(&stamp_of(&page)))).await;
    let stats = get(&app, "/stats").await.body;
    assert!(stats.contains("Questions to work on"), "{stats}");
    assert!(
        stats.contains("Question types") && stats.contains("Short answer"),
        "{stats}"
    );
}

#[tokio::test]
async fn difficulty_and_types_are_chosen_on_the_deck_not_in_the_settings() {
    let (app, _) = app_with(open_guard(), Config::default(), &[]);
    let settings = get(&app, "/settings").await.body;
    assert!(
        !settings.contains("Question difficulty") && !settings.contains("Question types"),
        "they are per deck, so not global settings"
    );
    let deck = import(&app).await;
    let page = get(&app, &deck).await.body;
    assert!(page.contains("New questions"), "{page}");
    for label in [
        "Easy: recall a fact",
        "Hard: apply and compare",
        "Fill in the blank",
        "Multiple choice",
    ] {
        assert!(page.contains(label), "{label}");
    }
    assert!(
        !page.contains(r#"name="difficulty" value="hard" checked"#),
        "no difficulty is ticked by default"
    );
    assert!(
        page.contains(r#"name="types" value="cloze" checked"#),
        "every type is ticked by default"
    );
}

#[tokio::test]
async fn a_decks_style_is_saved_shown_and_reset_for_that_deck_alone() {
    let (app, shared) = app_with(open_guard(), Config::default(), &[]);
    let deck = import(&app).await;
    let other = post(
        &app,
        "/decks/import",
        &format!("text={}&name=Other", enc("Q: x?\nA: y\n")),
    )
    .await
    .location
    .unwrap();
    let r = post(
        &app,
        &format!("{deck}/style"),
        "difficulty=hard&difficulty=easy&types=cloze",
    )
    .await;
    assert_eq!(r.status, StatusCode::SEE_OTHER);
    assert_eq!(r.location.as_deref(), Some(deck.as_str()));
    let page = get(&app, &deck).await.body;
    assert!(page.contains("easy + hard · Fill in the blank"), "{page}");
    assert!(
        page.contains(r#"name="difficulty" value="hard" checked"#),
        "{page}"
    );
    assert!(
        page.contains(r#"name="types" value="cloze" checked"#),
        "{page}"
    );
    assert!(
        !page.contains(r#"name="types" value="short" checked"#),
        "{page}"
    );
    let untouched = get(&app, &other).await.body;
    assert!(
        untouched.contains("any difficulty · every type"),
        "another deck is unchanged"
    );

    let id: i64 = deck.trim_start_matches("/decks/").parse().unwrap();
    let stored = shared.with(move |i| i.store.deck_style(id).unwrap()).await;
    assert_eq!(stored.types, [meno_core::config::QuestionType::Cloze]);

    // Nothing ticked is the default again; junk values are ignored.
    post(
        &app,
        &format!("{deck}/style"),
        "difficulty=brutal&types=essay",
    )
    .await;
    assert!(get(&app, &deck)
        .await
        .body
        .contains("any difficulty · every type"));
    let missing = post(&app, "/decks/999/style", "types=cloze").await;
    assert_eq!(missing.location.as_deref(), Some("/"));
}

// ------------------------------------------------------------ security

#[tokio::test]
async fn pages_forbid_inline_script_and_say_so_in_a_content_security_policy() {
    let (app, _) = app_with(open_guard(), Config::default(), &[]);
    let deck = import(&app).await;
    let csp = get(&app, "/").await.csp.expect("a Content-Security-Policy");
    let script_src = csp
        .split(';')
        .find(|d| d.trim_start().starts_with("script-src"))
        .expect("a script-src");
    assert!(
        !script_src.contains("unsafe-inline") && !script_src.contains("unsafe-eval"),
        "{csp}"
    );
    for want in [
        "default-src 'none'",
        "frame-ancestors 'none'",
        "object-src 'none'",
        "form-action 'self'",
        "base-uri 'none'",
    ] {
        assert!(csp.contains(want), "{want} in {csp}");
    }
    // So the pages must not rely on inline handlers or inline scripts.
    let run = start(&app, &deck, "endless").await;
    for path in [
        "/".to_string(),
        deck.clone(),
        format!("{deck}?tab=notes"),
        "/settings".to_string(),
        "/stats".to_string(),
        format!("/run/{run}"),
    ] {
        let body = get(&app, &path).await.body;
        for banned in [
            " onsubmit=",
            " onclick=",
            " onchange=",
            " onload=",
            "javascript:",
        ] {
            assert!(!body.contains(banned), "{banned} on {path}");
        }
        let mut rest = body.as_str();
        while let Some(at) = rest.find("<script") {
            let tag = &rest[at..rest[at..].find('>').map_or(rest.len(), |e| at + e)];
            assert!(tag.contains("src="), "an inline script on {path}: {tag}");
            rest = &rest[at + 7..];
        }
    }
}

#[tokio::test]
async fn confirmations_are_data_attributes_the_script_handles() {
    let (app, _) = app_with(open_guard(), Config::default(), &[]);
    let deck = import(&app).await;
    let page = get(&app, &deck).await.body;
    assert!(
        page.contains(r#"data-confirm="Delete this deck and its history?""#),
        "{page}"
    );
    assert!(
        page.contains(r#"data-confirm="Delete this question?""#),
        "{page}"
    );
    let script = get(&app, "/static/meno.js").await.body;
    assert!(script.contains("dataset.confirm"), "the script asks");
}

#[tokio::test]
async fn a_post_that_says_it_came_from_another_site_is_refused_even_without_an_origin() {
    let (app, _) = app_with(open_guard(), Config::default(), &[]);
    let post_from = |site: Option<&str>| {
        let mut b = Request::post("/decks/import")
            .header(header::HOST, "localhost:7878")
            .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded");
        if let Some(s) = site {
            b = b.header("sec-fetch-site", s);
        }
        b.body(Body::from("text=x")).unwrap()
    };
    for hostile in ["cross-site", "same-site"] {
        assert_eq!(
            send(&app, post_from(Some(hostile))).await.status,
            StatusCode::FORBIDDEN,
            "{hostile}"
        );
    }
    for fine in [Some("same-origin"), Some("none"), None] {
        assert_ne!(
            send(&app, post_from(fine)).await.status,
            StatusCode::FORBIDDEN,
            "{fine:?}"
        );
    }
}

#[tokio::test]
async fn guessing_the_token_is_stopped_after_ten_tries() {
    let app = guarded();
    for _ in 0..10 {
        assert_eq!(
            post(&app, "/login", "token=not-the-token").await.status,
            StatusCode::UNAUTHORIZED
        );
    }
    // Locked: even the right token is refused for a while, and says how long.
    let locked = post(&app, "/login", "token=correct-horse").await;
    assert_eq!(locked.status, StatusCode::TOO_MANY_REQUESTS);
    assert!(locked.cookie.is_none());
    let bearer = |t: &str| {
        Request::get("/")
            .header(header::AUTHORIZATION, format!("Bearer {t}"))
            .body(Body::empty())
            .unwrap()
    };
    assert_eq!(
        send(&app, bearer("correct-horse")).await.status,
        StatusCode::TOO_MANY_REQUESTS,
        "a bearer header is no way round it"
    );
    assert_eq!(
        get(&app, "/static/style.css").await.status,
        StatusCode::OK,
        "the stylesheet is not behind the lock"
    );
}

#[tokio::test]
async fn wrong_bearer_tokens_count_toward_the_lock_and_right_logins_do_not() {
    // A wrong token on a page is sent back to the login form (303), and counted.
    let app = guarded();
    let bearer = |t: &str| {
        Request::get("/")
            .header(header::AUTHORIZATION, format!("Bearer {t}"))
            .body(Body::empty())
            .unwrap()
    };
    for _ in 0..9 {
        assert_eq!(
            send(&app, bearer("wrong-token")).await.status,
            StatusCode::SEE_OTHER
        );
    }
    // Signing in correctly many times never adds to the count.
    for _ in 0..30 {
        assert_eq!(
            post(&app, "/login", "token=correct-horse").await.status,
            StatusCode::SEE_OTHER
        );
    }
    assert_eq!(
        send(&app, bearer("wrong-token")).await.status,
        StatusCode::SEE_OTHER
    );
    assert_eq!(
        send(&app, bearer("wrong-token")).await.status,
        StatusCode::TOO_MANY_REQUESTS,
        "the tenth wrong one closes it"
    );
}

#[tokio::test]
async fn the_cookie_is_secure_only_when_a_proxy_says_the_page_is_https() {
    let app = guarded();
    let login = |proto: Option<&str>| {
        let mut b = Request::post("/login")
            .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded");
        if let Some(p) = proto {
            b = b.header("x-forwarded-proto", p);
        }
        b.body(Body::from("token=correct-horse")).unwrap()
    };
    let plain = send(&app, login(None)).await.cookie.unwrap();
    assert!(!plain.contains("Secure"), "{plain}");
    let behind_tls = send(&app, login(Some("https"))).await.cookie.unwrap();
    assert!(
        behind_tls.contains("; Secure")
            && behind_tls.contains("HttpOnly")
            && behind_tls.contains("SameSite=Strict"),
        "{behind_tls}"
    );
}

#[test]
fn session_ids_are_long_and_do_not_repeat() {
    let mut seen = std::collections::HashSet::new();
    for _ in 0..2000 {
        let id = format!(
            "{:016x}{:016x}",
            crate::state::unguessable(),
            crate::state::unguessable()
        );
        assert_eq!(id.len(), 32);
        assert!(seen.insert(id));
    }
}

// ---------------------------------------------------- background reading

/// A vision model that waits until the test lets it answer, or panics.
struct Gate {
    open: std::sync::Mutex<std::sync::mpsc::Receiver<()>>,
    panic: bool,
}

impl meno_core::llm::Llm for Gate {
    fn complete(&self, _m: &[meno_core::llm::Message]) -> Result<String, meno_core::llm::LlmError> {
        let _ = self
            .open
            .lock()
            .unwrap()
            .recv_timeout(std::time::Duration::from_secs(10));
        if self.panic {
            panic!("the reader met a file it did not expect");
        }
        Ok("The nucleus holds DNA.".into())
    }
}

fn gated(panic: bool) -> (Router, Shared, std::sync::mpsc::Sender<()>) {
    let (tx, rx) = std::sync::mpsc::channel();
    let mut cfg = Config::default();
    cfg.llm.vision_model = "llava".into();
    let (app, shared) = app_with_llm(
        open_guard(),
        cfg,
        Arc::new(Gate {
            open: std::sync::Mutex::new(rx),
            panic,
        }),
    );
    (app, shared, tx)
}

fn upload_image(name: &str) -> Request<Body> {
    multipart(
        "/decks/new",
        &[("name", name)],
        &[("notes", "s.png", &png(1, 1))],
    )
}

#[tokio::test]
async fn a_slow_upload_does_not_freeze_the_rest_of_the_server() {
    let (app, shared, open) = gated(false);
    let r = send(&app, upload_image("Slow")).await;
    assert_eq!(
        r.status,
        StatusCode::SEE_OTHER,
        "the upload returned at once"
    );
    // The reader is stuck waiting; everything else still answers.
    let library = tokio::time::timeout(std::time::Duration::from_secs(3), get(&app, "/"))
        .await
        .expect("the library answers while a note is being read");
    assert_eq!(library.status, StatusCode::OK);
    let status = get(&app, "/status").await.body;
    assert!(status.contains(r#""busy":true"#), "{status}");
    open.send(()).unwrap();
    settle_jobs(&shared).await;
    let status = get(&app, "/status").await.body;
    assert!(
        status.contains(r#""busy":false"#) && status.contains(r#""review":true"#),
        "{status}"
    );
}

#[tokio::test]
async fn too_many_uploads_at_once_are_refused_not_piled_up() {
    let (app, shared, open) = gated(false);
    for name in ["One", "Two"] {
        send(&app, upload_image(name)).await;
    }
    let third = send(&app, upload_image("Three")).await;
    assert_eq!(third.location.as_deref(), Some("/"));
    assert!(
        get(&app, "/")
            .await
            .body
            .contains("Still reading the notes you added"),
        "the reason is given"
    );
    assert_eq!(
        shared.with(|i| i.store.decks().unwrap().len()).await,
        2,
        "no third deck"
    );
    for _ in 0..2 {
        open.send(()).unwrap();
    }
    settle_jobs(&shared).await;
    // Once they are done there is room again.
    let again = send(&app, upload_image("Four")).await;
    assert!(again
        .location
        .as_deref()
        .is_some_and(|l| l.starts_with("/decks/")));
    open.send(()).unwrap();
    settle_jobs(&shared).await;
}

#[tokio::test]
async fn a_reader_that_panics_is_reported_and_the_spinner_stops() {
    let (app, shared, open) = gated(true);
    let r = send(&app, upload_image("Crash")).await;
    assert_eq!(r.status, StatusCode::SEE_OTHER);
    open.send(()).unwrap();
    settle_jobs(&shared).await;
    let status = get(&app, "/status").await.body;
    assert!(
        status.contains(r#""busy":false"#),
        "nothing is left spinning: {status}"
    );
    let page = get(&app, "/").await.body;
    assert!(
        page.contains("Something went wrong in the background"),
        "{page}"
    );
    // And the server still works afterwards.
    assert_eq!(get(&app, "/stats").await.status, StatusCode::OK);
}

#[tokio::test]
async fn a_first_run_with_no_model_can_still_import_and_study() {
    // Nothing configured, and the model never answers.
    let (app, _) = app_with(open_guard(), Config::default(), &[]);
    let first = get(&app, "/").await.body;
    assert!(first.contains("No decks yet"), "{first}");
    assert!(
        first.contains("href=\"/settings\"") && first.contains("needs none"),
        "{first}"
    );
    let deck = import(&app).await;
    let run = start(&app, &deck, "cards").await;
    let page = run_page(&app, &run).await;
    assert!(page.contains("Show answer"), "{page}");
    // Studying with answers works; a wrong one is marked, and the missing
    // explanation does not put an error in the way.
    let endless = start(&app, &deck, "endless").await;
    let n = stamp_of(&run_page(&app, &endless).await);
    let r = act(&app, &endless, &format!("n={}&act=answer&a=zebra", enc(&n))).await;
    assert!(
        r.body.contains("Incorrect") && r.body.contains("Expected"),
        "{}",
        r.body
    );
    assert!(
        !r.body.contains("rror"),
        "no raw error on the question: {}",
        r.body
    );
}

// ---------------------------------------------- every button does something

/// The actions the buttons of a page post (`name="act" value="…"`).
fn acts_on(html: &str) -> Vec<String> {
    let mut found = Vec::new();
    let mut rest = html;
    while let Some(at) = rest.find(r#"name="act" value=""#) {
        let after = &rest[at + r#"name="act" value=""#.len()..];
        let act: String = after.chars().take_while(|c| *c != '"').collect();
        if !found.contains(&act) {
            found.push(act);
        }
        rest = after;
    }
    found
}

/// How many of the buttons on `html` the run (as it is right now) understands,
/// failing for any it does not.
async fn check_buttons(shared: &Shared, run: &str, html: &str, what: &str) -> usize {
    let acts = acts_on(html);
    assert!(
        !acts.is_empty(),
        "{what}: a study page with no buttons: {html}"
    );
    for a in &acts {
        let (run_id, act_name) = (run.to_string(), a.clone());
        let keys = shared
            .with(move |i| match i.session(&run_id) {
                Some(crate::state::Session::Run(r)) => {
                    // "answer" needs a typed answer to mean anything.
                    let fields = vec![("a".to_string(), "x".to_string())];
                    crate::state::keys_for(r, &act_name, &fields).len()
                }
                _ => 0,
            })
            .await;
        assert!(
            keys > 0 || crate::state::handled_directly(a),
            "{what}: there is a {a:?} button the run ignores"
        );
    }
    acts.len()
}

/// A button that posts an action the run does not understand does nothing when
/// pressed, which is worse than having no button. Check every button a study
/// page shows, at each step, against what the run accepts.
#[tokio::test]
async fn every_button_on_a_study_page_is_wired_to_something() {
    let (app, shared) = app_with(open_guard(), Config::default(), &[]);
    let deck = import(&app).await;
    let mut checked = 0;
    for mode in ["endless", "cards"] {
        let run = start(&app, &deck, mode).await;
        let asking = run_page(&app, &run).await;
        checked += check_buttons(&shared, &run, &asking, &format!("{mode}, first step")).await;
        let n = enc(&stamp_of(&asking));
        let next = if mode == "endless" {
            act(&app, &run, &format!("n={n}&act=answer&a=zebra")).await
        } else {
            act(&app, &run, &format!("n={n}&act=reveal")).await
        };
        checked += check_buttons(&shared, &run, &next.body, &format!("{mode}, second step")).await;
    }
    assert!(checked >= 8, "the check looked at real buttons: {checked}");
}

#[tokio::test]
async fn the_first_delete_press_says_to_click_delete_again_not_to_press_a_key() {
    let app = app();
    let deck = import(&app).await;
    let (run, page) = endless_in_feedback(&app, &deck).await;
    let n = enc(&stamp_of(&page));
    let r = act(&app, &run, &format!("n={n}&act=delete")).await;
    assert!(r.body.contains("Delete it again to confirm"), "{}", r.body);
    assert!(
        !r.body.contains("Press d"),
        "the browser has no d key: {}",
        r.body
    );
}

#[tokio::test]
async fn an_unclear_question_is_marked_and_not_asked_again_in_the_session() {
    let app = app();
    let deck = import(&app).await;
    let (run, page) = endless_in_feedback(&app, &deck).await;
    assert!(page.contains("This is unclear"));
    let before = run_page(&app, &run).await;
    let r = act(
        &app,
        &run,
        &format!("n={}&act=unclear", enc(&stamp_of(&page))),
    )
    .await;
    assert_eq!(r.status, StatusCode::OK);
    let after = run_page(&app, &run).await;
    assert_ne!(stamp_of(&before), stamp_of(&after), "it moved on");
}

#[tokio::test]
async fn a_deck_can_be_set_to_study_only_what_it_has() {
    let app = app();
    let deck = import(&app).await;
    let page = get(&app, &deck).await.body;
    assert!(
        page.contains("Study only the questions already here"),
        "{page}"
    );
    post(&app, &format!("{deck}/generating"), "to=off").await;
    let page = get(&app, &deck).await.body;
    assert!(page.contains("Write new questions as I study"), "{page}");
    post(&app, &format!("{deck}/generating"), "to=on").await;
    assert!(get(&app, &deck)
        .await
        .body
        .contains("Study only the questions already here"));
}
