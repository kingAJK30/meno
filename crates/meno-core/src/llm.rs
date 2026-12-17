//! A minimal OpenAI-compatible chat client, behind a trait so the rest of the
//! core can be tested with a fake model.

use std::sync::Mutex;
use std::time::Duration;

use serde::Deserialize;

use crate::config::LlmConfig;

#[derive(Debug, thiserror::Error)]
pub enum LlmError {
    #[error("cannot reach the model server: {0}")]
    Unreachable(String),
    #[error("model server returned {status}: {body}")]
    Http { status: u16, body: String },
    #[error("unexpected response from the model server: {0}")]
    BadResponse(String),
}

impl LlmError {
    /// The server was reached but did not answer in time.
    pub fn is_timeout(&self) -> bool {
        match self {
            LlmError::Unreachable(d) => {
                let d = d.to_lowercase();
                d.contains("timed out") || d.contains("timeout")
            }
            LlmError::Http { status, .. } => matches!(status, 408 | 504),
            LlmError::BadResponse(_) => false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Role {
    System,
    User,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Message {
    pub role: Role,
    pub content: String,
    /// Images sent with the message, as `data:` URLs. Needs a vision model.
    pub images: Vec<String>,
}

impl Message {
    pub fn system(s: impl Into<String>) -> Self {
        Self {
            role: Role::System,
            content: s.into(),
            images: Vec::new(),
        }
    }
    pub fn user(s: impl Into<String>) -> Self {
        Self {
            role: Role::User,
            content: s.into(),
            images: Vec::new(),
        }
    }

    /// A user message carrying images (as `data:` URLs) beside its text.
    pub fn user_with_images(s: impl Into<String>, images: Vec<String>) -> Self {
        Self {
            role: Role::User,
            content: s.into(),
            images,
        }
    }
}

/// Anything that can answer a chat prompt.
pub trait Llm: Send + Sync {
    fn complete(&self, messages: &[Message]) -> Result<String, LlmError>;

    /// A short reply, wanted fast (a verdict, an explanation of a line or two):
    /// no thinking, and a small cap on the length. A model that cannot be told
    /// this answers as usual.
    fn complete_quick(&self, messages: &[Message]) -> Result<String, LlmError> {
        self.complete(messages)
    }
}

pub struct OpenAiClient {
    cfg: LlmConfig,
    agent: ureq::Agent,
}

/// How long to wait for the connection to be made, as opposed to the whole
/// request. A server that is down, or a host that does not answer, is told apart
/// from one that is merely slow: it is given up on much sooner, and reported as
/// unreachable. (On Windows a closed port does not refuse at once, it just hangs,
/// so without this a model that is not running looks like a slow one.)
fn connect_timeout(overall_secs: u64) -> Duration {
    Duration::from_secs((overall_secs / 2).clamp(1, 10))
}

/// A failed request, with a failure to connect described as one.
fn unreachable(e: ureq::Error) -> LlmError {
    match e {
        ureq::Error::Timeout(ureq::Timeout::Connect | ureq::Timeout::Resolve) => {
            LlmError::Unreachable("could not connect to the server".into())
        }
        other => LlmError::Unreachable(other.to_string()),
    }
}

impl OpenAiClient {
    pub fn new(cfg: LlmConfig) -> Self {
        static TLS: std::sync::Once = std::sync::Once::new();
        // Ignore the error: another provider may already be installed process-wide.
        TLS.call_once(|| {
            #[allow(deprecated)] // ring is the only provider that builds without cmake/clang
            let _ = rustls::crypto::ring::default_provider().install_default();
        });
        let agent = ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(cfg.timeout_secs.max(1))))
            .timeout_connect(Some(connect_timeout(cfg.timeout_secs)))
            .http_status_as_error(false)
            .build()
            .into();
        Self { cfg, agent }
    }

    /// Quick reachability check: asks the server for its model list.
    /// Returns the model ids on success.
    pub fn list_models(&self) -> Result<Vec<String>, LlmError> {
        let url = format!("{}/models", self.cfg.base_url.trim_end_matches('/'));
        let mut req = self.agent.get(&url);
        if let Some(k) = self.cfg.resolved_api_key() {
            req = req.header("Authorization", &format!("Bearer {k}"));
        }
        let mut resp = req.call().map_err(unreachable)?;
        let status = resp.status().as_u16();
        let body = resp
            .body_mut()
            .read_to_string()
            .map_err(|e| LlmError::BadResponse(e.to_string()))?;
        if status >= 400 {
            return Err(LlmError::Http { status, body });
        }
        #[derive(Deserialize)]
        struct Models {
            data: Vec<Model>,
        }
        #[derive(Deserialize)]
        struct Model {
            id: String,
        }
        let m: Models =
            serde_json::from_str(&body).map_err(|e| LlmError::BadResponse(e.to_string()))?;
        Ok(m.data.into_iter().map(|m| m.id).collect())
    }
}

impl Llm for OpenAiClient {
    fn complete(&self, messages: &[Message]) -> Result<String, LlmError> {
        self.send(messages, self.cfg.max_tokens, &self.cfg.reasoning_effort)
    }

    fn complete_quick(&self, messages: &[Message]) -> Result<String, LlmError> {
        // Thinking is what makes a short answer slow; ask for none.
        self.send(messages, self.cfg.max_tokens.min(QUICK_TOKENS), "none")
    }
}

/// The most a quick reply may run to.
const QUICK_TOKENS: u32 = 300;

impl OpenAiClient {
    fn send(
        &self,
        messages: &[Message],
        max_tokens: u32,
        effort: &str,
    ) -> Result<String, LlmError> {
        let url = format!(
            "{}/chat/completions",
            self.cfg.base_url.trim_end_matches('/')
        );
        let body = serde_json::json!({
            "model": self.cfg.model,
            "temperature": self.cfg.temperature,
            "max_tokens": max_tokens,
            "stream": false,
            "messages": messages.iter().map(|m| serde_json::json!({
                "role": match m.role { Role::System => "system", Role::User => "user" },
                "content": wire_content(m),
            })).collect::<Vec<_>>(),
        });
        let mut body = body;
        if !effort.is_empty() {
            body["reasoning_effort"] = effort.into();
        }
        let mut req = self.agent.post(&url);
        if let Some(k) = self.cfg.resolved_api_key() {
            req = req.header("Authorization", &format!("Bearer {k}"));
        }
        let mut resp = req.send_json(&body).map_err(unreachable)?;
        let status = resp.status().as_u16();
        let text = resp
            .body_mut()
            .read_to_string()
            .map_err(|e| LlmError::BadResponse(e.to_string()))?;
        if status >= 400 {
            return Err(LlmError::Http {
                status,
                body: text.chars().take(300).collect(),
            });
        }
        #[derive(Deserialize)]
        struct Resp {
            choices: Vec<Choice>,
        }
        #[derive(Deserialize)]
        struct Choice {
            message: Msg,
        }
        #[derive(Deserialize)]
        struct Msg {
            content: Option<String>,
        }
        let r: Resp =
            serde_json::from_str(&text).map_err(|e| LlmError::BadResponse(e.to_string()))?;
        let content = r
            .choices
            .into_iter()
            .next()
            .and_then(|c| c.message.content)
            .ok_or_else(|| LlmError::BadResponse("no choices".into()))?;
        let content = strip_thinking(&content);
        if content.is_empty() {
            return Err(LlmError::BadResponse(
                "the model returned an empty reply (a reasoning model may have spent its whole \
                 token budget thinking: set llm.reasoning_effort = \"none\" or raise llm.max_tokens)"
                    .into(),
            ));
        }
        Ok(content)
    }
}

/// A message's `content` field: plain text, or text plus image parts when it has images.
fn wire_content(m: &Message) -> serde_json::Value {
    if m.images.is_empty() {
        return m.content.clone().into();
    }
    let mut parts = vec![serde_json::json!({ "type": "text", "text": m.content })];
    parts.extend(
        m.images
            .iter()
            .map(|url| serde_json::json!({ "type": "image_url", "image_url": { "url": url } })),
    );
    parts.into()
}

/// Remove `<think>…</think>` blocks that reasoning models sometimes put in
/// the content, and trim.
pub fn strip_thinking(s: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    while let Some(start) = rest.find("<think>") {
        out.push_str(&rest[..start]);
        match rest[start..].find("</think>") {
            Some(end) => rest = &rest[start + end + "</think>".len()..],
            None => return out.trim().to_string(), // unterminated: drop the rest
        }
    }
    out.push_str(rest);
    out.trim().to_string()
}

/// A scripted fake for tests: returns queued replies in order and records the
/// prompts it saw.
pub struct FakeLlm {
    replies: Mutex<std::collections::VecDeque<Result<String, LlmError>>>,
    pub seen: Mutex<Vec<Vec<Message>>>,
}

impl FakeLlm {
    pub fn new(replies: impl IntoIterator<Item = Result<String, LlmError>>) -> Self {
        Self {
            replies: Mutex::new(replies.into_iter().collect()),
            seen: Mutex::default(),
        }
    }

    pub fn ok(replies: impl IntoIterator<Item = &'static str>) -> Self {
        Self::new(replies.into_iter().map(|s| Ok(s.to_string())))
    }
}

impl Llm for FakeLlm {
    fn complete(&self, messages: &[Message]) -> Result<String, LlmError> {
        self.seen.lock().unwrap().push(messages.to_vec());
        self.replies
            .lock()
            .unwrap()
            .pop_front()
            .unwrap_or_else(|| Err(LlmError::Unreachable("fake: no more replies".into())))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;

    /// Serve one canned HTTP response, returning the raw request received.
    fn serve_once(status: &str, body: &str) -> (String, std::thread::JoinHandle<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/v1", listener.local_addr().unwrap());
        let resp = format!("HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
        let h = std::thread::spawn(move || {
            let (mut s, _) = listener.accept().unwrap();
            let mut buf = vec![0u8; 16384];
            let mut got = Vec::new();
            loop {
                let n = s.read(&mut buf).unwrap();
                got.extend_from_slice(&buf[..n]);
                let text = String::from_utf8_lossy(&got).to_string();
                if let Some(idx) = text.find("\r\n\r\n") {
                    let len = text
                        .lines()
                        .find_map(|l| {
                            l.to_lowercase()
                                .strip_prefix("content-length:")
                                .map(|v| v.trim().parse::<usize>().unwrap())
                        })
                        .unwrap_or(0);
                    if got.len() >= idx + 4 + len {
                        break;
                    }
                }
                if n == 0 {
                    break;
                }
            }
            s.write_all(resp.as_bytes()).unwrap();
            String::from_utf8_lossy(&got).to_string()
        });
        (url, h)
    }

    fn client(url: String) -> OpenAiClient {
        OpenAiClient::new(LlmConfig {
            base_url: url,
            model: "m".into(),
            api_key: "sekrit".into(),
            api_key_env: String::new(),
            timeout_secs: 5,
            ..Default::default()
        })
    }

    #[test]
    fn sends_openai_request_and_parses_reply() {
        let (url, h) = serve_once(
            "200 OK",
            r#"{"choices":[{"message":{"role":"assistant","content":"<think>hmm</think>hello"}}]}"#,
        );
        let out = client(url)
            .complete(&[Message::system("s"), Message::user("u")])
            .unwrap();
        assert_eq!(out, "hello");
        let req = h.join().unwrap();
        assert!(req.starts_with("POST /v1/chat/completions"), "{req}");
        assert!(req.to_lowercase().contains("authorization: bearer sekrit"));
        let body: serde_json::Value =
            serde_json::from_str(req.split("\r\n\r\n").nth(1).unwrap()).unwrap();
        assert_eq!(body["model"], "m");
        assert_eq!(body["messages"][0]["role"], "system");
        assert_eq!(body["messages"][1]["content"], "u");
    }

    #[test]
    fn http_errors_and_garbage_are_reported() {
        let (url, _h) = serve_once("401 Unauthorized", r#"{"error":"bad key"}"#);
        assert!(matches!(
            client(url).complete(&[Message::user("u")]),
            Err(LlmError::Http { status: 401, .. })
        ));
        let (url, _h) = serve_once("200 OK", "not json");
        assert!(matches!(
            client(url).complete(&[Message::user("u")]),
            Err(LlmError::BadResponse(_))
        ));
    }

    #[test]
    fn unreachable_server_is_a_clean_error() {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/v1", l.local_addr().unwrap());
        drop(l);
        assert!(matches!(
            client(url).complete(&[Message::user("u")]),
            Err(LlmError::Unreachable(_))
        ));
    }

    #[test]
    fn lists_models() {
        let (url, _h) = serve_once("200 OK", r#"{"data":[{"id":"a"},{"id":"b"}]}"#);
        assert_eq!(client(url).list_models().unwrap(), vec!["a", "b"]);
    }

    #[test]
    fn strips_thinking_blocks() {
        assert_eq!(
            strip_thinking("<think>a</think>x<think>b</think> y "),
            "x y"
        );
        assert_eq!(strip_thinking("ok<think>never closed"), "ok");
        assert_eq!(strip_thinking("plain"), "plain");
    }
}

#[cfg(test)]
mod request_tests {
    use super::*;

    fn run(cfg_effort: &str, reply_content: &str) -> (Result<String, LlmError>, String) {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/v1", listener.local_addr().unwrap());
        let body =
            serde_json::json!({"choices":[{"message":{"content": reply_content}}]}).to_string();
        let h = std::thread::spawn(move || {
            use std::io::{Read, Write};
            let (mut s, _) = listener.accept().unwrap();
            let mut got = Vec::new();
            let mut buf = [0u8; 8192];
            while !String::from_utf8_lossy(&got).contains("\"messages\"")
                || !String::from_utf8_lossy(&got).trim_end().ends_with('}')
            {
                let n = s.read(&mut buf).unwrap();
                if n == 0 {
                    break;
                }
                got.extend_from_slice(&buf[..n]);
            }
            let resp = format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
            s.write_all(resp.as_bytes()).unwrap();
            String::from_utf8_lossy(&got).to_string()
        });
        let c = OpenAiClient::new(LlmConfig {
            base_url: url,
            reasoning_effort: cfg_effort.into(),
            timeout_secs: 5,
            ..Default::default()
        });
        let r = c.complete(&[Message::user("hi")]);
        (r, h.join().unwrap())
    }

    #[test]
    fn reasoning_effort_is_sent_only_when_set() {
        let (_, req) = run("none", "ok");
        assert!(req.contains("\"reasoning_effort\": \"none\""), "{req}");
        let (_, req) = run("", "ok");
        assert!(!req.contains("reasoning_effort"), "{req}");
    }

    #[test]
    fn empty_reply_is_an_explained_error() {
        let (r, _) = run("none", "");
        let msg = r.unwrap_err().to_string();
        assert!(
            msg.contains("empty reply") && msg.contains("reasoning_effort"),
            "{msg}"
        );
        let (r, _) = run("none", "<think>only thoughts</think>");
        assert!(r.is_err());
    }

    #[test]
    fn failing_to_connect_is_unreachable_but_a_slow_answer_is_slow() {
        use crate::friendly::llm_message;
        let said = |e: ureq::Error| llm_message(&unreachable(e));
        for connecting in [ureq::Timeout::Connect, ureq::Timeout::Resolve] {
            let msg = said(ureq::Error::Timeout(connecting));
            assert!(msg.starts_with("Can't reach your AI model"), "{msg}");
        }
        for waiting in [ureq::Timeout::Global, ureq::Timeout::RecvResponse] {
            let msg = said(ureq::Error::Timeout(waiting));
            assert!(msg.contains("took too long"), "{msg}");
        }
        assert!(said(ureq::Error::ConnectionFailed).starts_with("Can't reach"));
    }

    #[test]
    fn giving_up_on_the_connection_comes_well_before_giving_up_on_the_answer() {
        assert_eq!(
            connect_timeout(120),
            Duration::from_secs(10),
            "capped, so a dead host is known in seconds"
        );
        assert_eq!(connect_timeout(20), Duration::from_secs(10));
        assert_eq!(connect_timeout(4), Duration::from_secs(2));
        assert_eq!(connect_timeout(2), Duration::from_secs(1));
        assert_eq!(connect_timeout(1), Duration::from_secs(1), "never zero");
        assert_eq!(connect_timeout(0), Duration::from_secs(1));
        for overall in [2u64, 3, 10, 120] {
            assert!(
                connect_timeout(overall) < Duration::from_secs(overall),
                "{overall}"
            );
        }
    }
}
