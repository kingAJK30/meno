//! The settings table: every setting once, with how to read and write it.
//! Front-ends build their forms from it.
//!
//! Each setting is one entry in [`all`]: its label, help text, and how to read
//! and write it. Adding a setting means adding one entry there.

use std::fmt::Display;
use std::str::FromStr;
use std::sync::LazyLock;

use crate::config::Config;

type Getter = Box<dyn Fn(&Config) -> String + Send + Sync>;
type Setter = Box<dyn Fn(&mut Config, &str) -> Result<(), String> + Send + Sync>;

pub struct Setting {
    pub label: &'static str,
    pub help: &'static str,
    /// On/off: Enter flips it instead of opening an editor.
    pub toggle: bool,
    /// Shown masked.
    pub secret: bool,
    get: Getter,
    set: Setter,
}

impl Setting {
    pub fn get(&self, c: &Config) -> String {
        (self.get)(c)
    }

    /// Set from typed text. For a toggle the text is ignored and the value flips.
    pub fn set(&self, c: &mut Config, text: &str) -> Result<(), String> {
        (self.set)(c, text.trim())
    }

    fn secret(mut self) -> Self {
        self.secret = true;
        self
    }
}

fn text(
    label: &'static str,
    help: &'static str,
    get: fn(&Config) -> &str,
    set: fn(&mut Config, String),
) -> Setting {
    Setting {
        label,
        help,
        toggle: false,
        secret: false,
        get: Box::new(move |c| get(c).to_string()),
        set: Box::new(move |c, s| {
            set(c, s.to_string());
            Ok(())
        }),
    }
}

fn number<T>(
    label: &'static str,
    help: &'static str,
    (lo, hi): (T, T),
    get: fn(&Config) -> T,
    set: fn(&mut Config, T),
) -> Setting
where
    T: FromStr + Display + PartialOrd + Copy + Send + Sync + 'static,
{
    Setting {
        label,
        help,
        toggle: false,
        secret: false,
        get: Box::new(move |c| get(c).to_string()),
        set: Box::new(move |c, s| {
            let v: T = s
                .parse()
                .map_err(|_| format!("{label}: \"{s}\" is not a valid number"))?;
            if v < lo || v > hi {
                return Err(format!("{label} must be between {lo} and {hi}"));
            }
            set(c, v);
            Ok(())
        }),
    }
}

fn toggle(
    label: &'static str,
    help: &'static str,
    get: fn(&Config) -> bool,
    set: fn(&mut Config, bool),
) -> Setting {
    Setting {
        label,
        help,
        toggle: true,
        secret: false,
        get: Box::new(move |c| if get(c) { "yes" } else { "no" }.into()),
        set: Box::new(move |c, _| {
            let flipped = !get(c);
            set(c, flipped);
            Ok(())
        }),
    }
}

fn url(
    label: &'static str,
    help: &'static str,
    get: fn(&Config) -> &str,
    set: fn(&mut Config, String),
) -> Setting {
    let plain = text(label, help, get, set);
    let inner = plain.set;
    Setting {
        set: Box::new(move |c, s| {
            if !(s.starts_with("http://") || s.starts_with("https://")) {
                return Err(format!("{label} must start with http:// or https://"));
            }
            inner(c, s)
        }),
        ..plain
    }
}

static ALL: LazyLock<Vec<Setting>> = LazyLock::new(|| {
    vec![
        url(
            "Server URL",
            "OpenAI-compatible base URL",
            |c| &c.llm.base_url,
            |c, v| c.llm.base_url = v,
        ),
        text(
            "Model",
            "model id as the server lists it",
            |c| &c.llm.model,
            |c, v| c.llm.model = v,
        ),
        text(
            "API key variable",
            "name of an environment variable holding the key",
            |c| &c.llm.api_key_env,
            |c, v| c.llm.api_key_env = v,
        ),
        text(
            "API key",
            "literal key (prefer the variable); blank for local servers",
            |c| &c.llm.api_key,
            |c, v| c.llm.api_key = v,
        )
        .secret(),
        number(
            "Temperature",
            "0.0 to 2.0",
            (0.0, 2.0),
            |c| c.llm.temperature,
            |c, v| c.llm.temperature = v,
        ),
        number(
            "Max tokens",
            "reply budget; raise for reasoning models",
            (16, 200_000),
            |c| c.llm.max_tokens,
            |c, v| c.llm.max_tokens = v,
        ),
        text(
            "Reasoning effort",
            "none / low / medium / high; blank to omit",
            |c| &c.llm.reasoning_effort,
            |c, v| c.llm.reasoning_effort = v,
        ),
        number(
            "Timeout (s)",
            "per request",
            (1, 3600),
            |c| c.llm.timeout_secs,
            |c, v| c.llm.timeout_secs = v,
        ),
        number(
            "Questions per test",
            "auto-generated after each test; 0 turns it off",
            (0, 50),
            |c| c.generation.count,
            |c, v| c.generation.count = v,
        ),
        number(
            "Quality threshold",
            "verifier score 1-5 required on every criterion",
            (1, 5),
            |c| c.generation.min_score,
            |c, v| c.generation.min_score = v,
        ),
        number(
            "Duplicate threshold",
            "text similarity 0-1 at which a question is a duplicate",
            (0.1, 1.0),
            |c| c.generation.duplicate_threshold,
            |c, v| c.generation.duplicate_threshold = v,
        ),
        number(
            "Target retention",
            "0.70-0.99; higher means more frequent reviews",
            (0.7, 0.99),
            |c| c.study.retention,
            |c, v| c.study.retention = v,
        ),
        number(
            "New cards per deck",
            "introduced per flashcard session",
            (0, 500),
            |c| c.study.new_per_deck,
            |c, v| c.study.new_per_deck = v,
        ),
        toggle(
            "Interleave decks",
            "mix decks in flashcard sessions",
            |c| c.study.interleave,
            |c, v| c.study.interleave = v,
        ),
        number(
            "Test length",
            "questions per test",
            (1, 500),
            |c| c.study.test_length,
            |c, v| c.study.test_length = v,
        ),
        toggle(
            "Ask confidence",
            "rate how sure you are before seeing the result",
            |c| c.study.ask_confidence,
            |c, v| c.study.ask_confidence = v,
        ),
        number(
            "Endless auto-advance (ms)",
            "pause before a correct answer moves on in endless mode; 0 waits for Enter",
            (0, 10_000),
            |c| c.study.endless_auto_advance_ms,
            |c, v| c.study.endless_auto_advance_ms = v,
        ),
    ]
});

/// Every setting, in display order.
pub fn all() -> &'static [Setting] {
    &ALL
}
