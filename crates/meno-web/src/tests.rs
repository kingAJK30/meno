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

fn app_with(guard: Guard, mut cfg: Config, replies: &'static [&'static str]) -> (Router, Shared) {
    cfg.generation.count = 0;
    let llm = Arc::new(FakeLlm::ok(replies.iter().copied()));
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
async fn a_test_from_import_to_results() {
    let app = app();
    let deck = import(&app).await;
    let run = start(&app, &deck, "test").await;
    let mut asked = Vec::new();
    for _ in 0..2 {
        let page = run_page(&app, &run).await;
        let answer = if page.contains("2 + 2") { "4" } else { "Paris" };
        asked.push(answer);
        let n = stamp_of(&page);
        let r = act(&app, &run, &format!("n={}&act=answer&a={answer}", enc(&n))).await;
        assert_eq!(r.status, StatusCode::OK);
        // Confidence, then the verdict, then on.
        let n = stamp_of(&r.body);
        let r = act(&app, &run, &format!("n={}&act=conf3", enc(&n))).await;
        assert!(r.body.contains("Correct"), "{}", r.body);
        let n = stamp_of(&r.body);
        let r = act(&app, &run, &format!("n={}&act=next", enc(&n))).await;
        assert!(r.status == StatusCode::OK);
        if asked.len() == 2 {
            assert_eq!(
                r.hx_redirect.as_deref(),
                Some(format!("/run/{run}").as_str())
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
    let run = start(&app, &deck, "test").await;
    let page = run_page(&app, &run).await;
    let n = stamp_of(&page);
    let r = act(&app, &run, &format!("n={}&act=answer&a=zebra", enc(&n))).await;
    let n = stamp_of(&r.body);
    let r = act(&app, &run, &format!("n={}&act=confskip", enc(&n))).await;
    assert!(r.body.contains("Incorrect"));
    assert!(r.body.contains("zebra"));
}

#[tokio::test]
async fn a_stale_form_does_not_answer_the_next_question() {
    let app = app();
    let deck = import(&app).await;
    let run = start(&app, &deck, "test").await;
    let n = stamp_of(&run_page(&app, &run).await);
    let r = act(&app, &run, &format!("n={}&act=answer&a=x", enc(&n))).await;
    assert!(r.body.contains("How sure"));
    // The same form again, as a double click would send it: nothing changes.
    let again = act(&app, &run, &format!("n={}&act=answer&a=x", enc(&n))).await;
    assert!(again.body.contains("How sure"));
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
    let run = start(&app, &deck, "test").await;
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
async fn questions_can_be_added_flagged_and_deleted() {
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
    post(&app, &format!("/items/{id}/flag"), "").await;
    assert!(get(&app, &deck).await.body.contains("unflag"));
    post(&app, &format!("/items/{id}/delete"), "").await;
    let after = get(&app, &deck).await.body;
    assert!(after.contains("Capital of France?") && !after.contains("Largest planet?"));
}

#[tokio::test]
async fn export_downloads_the_deck_text() {
    let app = app();
    let deck = import(&app).await;
    let r = get(&app, &format!("{deck}/export")).await;
    assert!(r.body.contains("Capital of France?"));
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
        },
        Config::default(),
        &[],
    );
    let page = get(&app, "/settings").await.body;
    assert!(page.contains("Server URL"));
    let bad = post(&app, "/settings", "s0=ftp%3A%2F%2Fnope").await;
    assert_eq!(bad.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(bad.body.contains("must start with http"));
    let ok = post(
        &app,
        "/settings",
        "s0=http%3A%2F%2Fhost%3A1%2Fv1&s1=m&s3=sk-secret-value&s9=3&s10=0.5",
    )
    .await;
    assert_eq!(ok.status, StatusCode::SEE_OTHER, "{}", ok.body);
    let cfg = shared.with(|i| i.cfg.clone()).await;
    assert_eq!(cfg.llm.base_url, "http://host:1/v1");
    assert_eq!(cfg.llm.api_key, "sk-secret-value");
    assert!(!get(&app, "/settings")
        .await
        .body
        .contains("sk-secret-value"));
    // Saving again with the key field blank keeps it.
    post(&app, "/settings", "s0=http%3A%2F%2Fhost%3A1%2Fv1").await;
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
