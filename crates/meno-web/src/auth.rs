//! Who may talk to the server. Loopback needs nothing; anything else needs a
//! token, which is checked from a cookie (after the login form) or a bearer
//! header. Every state-changing request must come from the page's own origin.

use axum::extract::{Request, State};
use axum::http::{header, HeaderMap, Method, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Redirect, Response};

pub const COOKIE: &str = "meno_auth";

#[derive(Clone)]
pub struct Guard {
    pub token: Option<String>,
    /// Bound to loopback without a token: refuse requests whose Host is not a
    /// loopback name, so a hostile page cannot reach the server by DNS rebinding.
    pub check_host: bool,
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
        }
    }
    let path = req.uri().path();
    let open = path == "/login" || path.starts_with("/static/");
    if open || authed(&g, h) {
        return next.run(req).await;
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
