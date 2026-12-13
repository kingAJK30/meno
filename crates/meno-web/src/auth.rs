//! Who may talk to the server. Loopback needs nothing; anything else needs a
//! token, which is checked from a cookie (after the login form) or a bearer
//! header. Every state-changing request must come from the page's own origin.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use axum::extract::{Request, State};
use axum::http::{header, HeaderMap, Method, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Redirect, Response};

pub const COOKIE: &str = "meno_auth";

#[derive(Clone, Default)]
pub struct Guard {
    pub token: Option<String>,
    /// Bound to loopback without a token: refuse requests whose Host is not a
    /// loopback name, so a hostile page cannot reach the server by DNS rebinding.
    pub check_host: bool,
    /// Slows down anyone guessing the token.
    pub limiter: Limiter,
}

/// Wrong tokens allowed in one window before everything is refused for a while.
const MAX_FAILURES: usize = 10;
const WINDOW: Duration = Duration::from_secs(60);

/// Counts wrong tokens. After `MAX_FAILURES` within a minute every request is
/// refused (429) until the oldest of them is a minute old, which makes guessing a
/// token take far longer than the token is worth. Shared by every clone of the
/// guard, so it covers the login form and the bearer header alike.
#[derive(Clone, Default)]
pub struct Limiter(Arc<Mutex<VecDeque<Instant>>>);

impl Limiter {
    fn recent(&self, now: Instant) -> std::sync::MutexGuard<'_, VecDeque<Instant>> {
        let mut q = self.0.lock().unwrap_or_else(|e| e.into_inner());
        while q.front().is_some_and(|t| now.duration_since(*t) >= WINDOW) {
            q.pop_front();
        }
        q
    }

    /// Whether too many wrong tokens have been tried lately.
    pub fn locked(&self) -> bool {
        self.recent(Instant::now()).len() >= MAX_FAILURES
    }

    /// Note one wrong token.
    pub fn fail(&self) {
        let now = Instant::now();
        self.recent(now).push_back(now);
    }
}

/// Compare without stopping at the first difference.
pub fn same(a: &str, b: &str) -> bool {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    let mut diff = a.len() ^ b.len();
    for i in 0..a.len().max(b.len()) {
        diff |= usize::from(a.get(i).copied().unwrap_or(0) ^ b.get(i).copied().unwrap_or(0));
    }
    diff == 0
}

/// Tokens go in a cookie, so they may use only characters that are safe there.
pub fn valid_token(t: &str) -> bool {
    t.len() >= 8
        && t.chars()
            .all(|c| c.is_ascii_alphanumeric() || "-._~+/=".contains(c))
}

fn cookie<'a>(h: &'a HeaderMap, name: &str) -> Option<&'a str> {
    h.get(header::COOKIE)?
        .to_str()
        .ok()?
        .split(';')
        .filter_map(|p| p.trim().split_once('='))
        .find(|(k, _)| *k == name)
        .map(|(_, v)| v)
}

fn bearer(h: &HeaderMap) -> Option<&str> {
    h.get(header::AUTHORIZATION)?
        .to_str()
        .ok()?
        .strip_prefix("Bearer ")
}

pub fn authed(guard: &Guard, h: &HeaderMap) -> bool {
    let Some(token) = &guard.token else {
        return true;
    };
    [cookie(h, COOKIE), bearer(h)]
        .into_iter()
        .flatten()
        .any(|given| same(given, token))
}

fn host_name(host: &str) -> &str {
    match host.strip_prefix('[') {
        Some(rest) => rest.split(']').next().unwrap_or(rest),
        None => host.split(':').next().unwrap_or(host),
    }
}

fn is_loopback_host(host: &str) -> bool {
    matches!(host_name(host), "localhost" | "127.0.0.1" | "::1")
}

pub async fn guard(State(g): State<Guard>, req: Request, next: Next) -> Response {
    let h = req.headers();
    let host = h
        .get(header::HOST)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    if g.check_host && !is_loopback_host(host) {
        return (StatusCode::BAD_REQUEST, "unexpected Host header").into_response();
    }
    if !matches!(*req.method(), Method::GET | Method::HEAD | Method::OPTIONS) {
        if let Some(origin) = h.get(header::ORIGIN).and_then(|v| v.to_str().ok()) {
            let authority = origin.split_once("://").map_or(origin, |(_, a)| a);
            if authority != host {
                return (StatusCode::FORBIDDEN, "cross-origin request refused").into_response();
            }
        } else if let Some(site) = h.get("sec-fetch-site").and_then(|v| v.to_str().ok()) {
            // A browser that sends no Origin still says where the request came
            // from; anything but this site (or the address bar) is refused.
            if !matches!(site, "same-origin" | "none") {
                return (StatusCode::FORBIDDEN, "cross-site request refused").into_response();
            }
        }
    }
    let path = req.uri().path();
    let is_static = path.starts_with("/static/");
    if g.token.is_some() && !is_static && g.limiter.locked() {
        return (
            StatusCode::TOO_MANY_REQUESTS,
            [(header::RETRY_AFTER, "60")],
            "too many wrong tokens; wait a minute",
        )
            .into_response();
    }
    let open = path == "/login" || is_static;
    if open || authed(&g, h) {
        return next.run(req).await;
    }
    if cookie(h, COOKIE).is_some() || bearer(h).is_some() {
        g.limiter.fail();
    }
    if *req.method() == Method::GET && !h.contains_key("hx-request") {
        Redirect::to("/login").into_response()
    } else {
        StatusCode::UNAUTHORIZED.into_response()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compares_equal_and_unequal() {
        assert!(same("abc", "abc"));
        assert!(!same("abc", "abd"));
        assert!(!same("abc", "abcd"));
        assert!(!same("", "a"));
    }

    #[test]
    fn ten_wrong_tokens_in_a_minute_lock_the_door() {
        let l = Limiter::default();
        for _ in 0..MAX_FAILURES - 1 {
            l.fail();
        }
        assert!(!l.locked());
        l.fail();
        assert!(l.locked());
        assert!(
            !Limiter::default().locked(),
            "each server has its own count"
        );
    }

    #[test]
    fn old_failures_are_forgotten() {
        let l = Limiter::default();
        let long_ago = Instant::now() - WINDOW - Duration::from_secs(1);
        for _ in 0..MAX_FAILURES * 2 {
            l.0.lock().unwrap().push_back(long_ago);
        }
        assert!(!l.locked(), "a minute later the count starts again");
    }

    #[test]
    fn tokens_must_be_cookie_safe_and_long_enough() {
        assert!(valid_token("s3cret-token_ok"));
        assert!(!valid_token("short"));
        assert!(!valid_token("has space in it"));
        assert!(!valid_token("semi;colon-token"));
    }

    #[test]
    fn host_names_are_read_with_or_without_port_and_brackets() {
        assert!(is_loopback_host("localhost:7878"));
        assert!(is_loopback_host("127.0.0.1"));
        assert!(is_loopback_host("[::1]:80"));
        assert!(!is_loopback_host("evil.example:7878"));
        assert!(!is_loopback_host("127.0.0.1.evil.example"));
    }
}
