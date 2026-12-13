//! User configuration (TOML) and standard paths.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    #[error("reading config: {0}")]
    Io(#[from] std::io::Error),
    #[error("parsing config: {0}")]
    Parse(#[from] toml::de::Error),
    #[error("writing config: {0}")]
    Write(#[from] toml::ser::Error),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LlmConfig {
    /// OpenAI-compatible base URL, e.g. `http://localhost:11434/v1`.
    pub base_url: String,
    pub model: String,
    /// Vision model used to read images added as notes. Shares the server and
    /// key above. Empty means images cannot be added.
    pub vision_model: String,
    /// How many vision requests run at once. 1 suits a server that handles one
    /// request at a time (Ollama's default); raise it with `OLLAMA_NUM_PARALLEL`.
    pub vision_parallel: usize,
    /// Name of an environment variable holding the API key. Preferred over
    /// `api_key` so the secret stays out of the file.
    pub api_key_env: String,
    /// Literal API key. Optional; local servers usually need none.
    pub api_key: String,
    pub temperature: f32,
    pub max_tokens: u32,
    /// Sent as `reasoning_effort` ("none", "low", "medium", "high"). Reasoning
    /// models otherwise spend their token budget thinking. Set to "" to omit
    /// the field for servers that reject it.
    pub reasoning_effort: String,
    pub timeout_secs: u64,
}

impl Default for LlmConfig {
    fn default() -> Self {
        Self {
            base_url: "http://localhost:11434/v1".into(),
            model: "qwen3:8b".into(),
            vision_model: String::new(),
            vision_parallel: 1,
            api_key_env: "MENO_API_KEY".into(),
            api_key: String::new(),
            temperature: 0.7,
            max_tokens: 4096,
            reasoning_effort: "none".into(),
            timeout_secs: 120,
        }
    }
}

impl LlmConfig {
    /// The settings for reading images: the same server and key, with the
    /// vision model. `None` when no vision model is set.
    pub fn vision(&self) -> Option<LlmConfig> {
        (!self.vision_model.trim().is_empty()).then(|| LlmConfig {
            model: self.vision_model.trim().to_string(),
            // A page of text is a long reply, and vision models are slow and often
            // think before they answer, so give them more room than a chat turn.
            max_tokens: self.max_tokens.max(8192),
            timeout_secs: self.timeout_secs.max(600),
            ..self.clone()
        })
    }

    /// The API key to send, if any: the env var if set and non-empty, else the literal.
    pub fn resolved_api_key(&self) -> Option<String> {
        let from_env = (!self.api_key_env.is_empty())
            .then(|| std::env::var(&self.api_key_env).ok())
            .flatten();
        from_env
            .filter(|k| !k.is_empty())
            .or_else(|| Some(self.api_key.clone()).filter(|k| !k.is_empty()))
    }
}

/// Reading scanned pages and pictures with an OCR engine (Tesseract) before a
/// vision model is tried.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct OcrConfig {
    /// The Tesseract program. Empty turns OCR off, so every scanned page goes to
    /// the vision model.
    pub command: String,
    /// Tesseract language codes, joined with `+`: "eng", "eng+spa".
    pub languages: String,
    /// A page whose mean word confidence is below this goes to the vision model.
    pub min_confidence: f32,
    /// At most this many pages of one file go to the vision model, least
    /// confident first; the rest keep their OCR text. Bounds the slow part.
    pub vision_pages: usize,
    /// Pages read at once. 0 means one per core, at most 8.
    pub workers: usize,
}

impl Default for OcrConfig {
    fn default() -> Self {
        Self {
            command: "tesseract".into(),
            languages: "eng".into(),
            min_confidence: 70.0,
            vision_pages: 4,
            workers: 0,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct StudyConfig {
    /// Target probability of recall when an item comes up for review.
    pub retention: f64,
    pub new_per_deck: usize,
    pub interleave: bool,
    pub test_length: usize,
    /// Ask "how sure are you?" after each test answer, before showing the result.
    pub ask_confidence: bool,
    /// Endless sessions: milliseconds before a correct answer moves on by
    /// itself. 0 waits for Enter.
    pub endless_auto_advance_ms: u64,
}

impl Default for StudyConfig {
    fn default() -> Self {
        Self {
            retention: 0.9,
            new_per_deck: 10,
            interleave: true,
            test_length: 20,
            ask_confidence: false,
            endless_auto_advance_ms: 700,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct GenerationConfig {
    /// New questions generated after each test. 0 disables auto-generation.
    pub count: usize,
    /// Questions written when a deck is first made from notes.
    pub first_batch: usize,
    /// Minimum verifier score (1 to 5) on every criterion.
    pub min_score: u8,
    /// Text similarity (0 to 1) at or above which a candidate is a duplicate.
    pub duplicate_threshold: f64,
}

impl Default for GenerationConfig {
    fn default() -> Self {
        Self {
            count: 5,
            first_batch: 20,
            min_score: 4,
            duplicate_threshold: 0.8,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub llm: LlmConfig,
    pub study: StudyConfig,
    pub generation: GenerationConfig,
    pub ocr: OcrConfig,
}

impl Config {
    /// Load from `path`; a missing file yields the defaults.
    pub fn load(path: &Path) -> Result<Self, ConfigError> {
        match std::fs::read_to_string(path) {
            Ok(s) => Ok(toml::from_str(&s)?),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(e.into()),
        }
    }

    pub fn save(&self, path: &Path) -> Result<(), ConfigError> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        std::fs::write(path, toml::to_string_pretty(self)?)?;
        Ok(())
    }
}

/// Where meno keeps its files (XDG on Linux).
#[derive(Debug, Clone)]
pub struct Paths {
    pub config_file: PathBuf,
    pub database: PathBuf,
}

impl Paths {
    pub fn standard() -> Option<Self> {
        let dirs = directories::ProjectDirs::from("", "", "meno")?;
        Some(Self {
            config_file: dirs.config_dir().join("config.toml"),
            database: dirs.data_dir().join("meno.db"),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_file_gives_defaults_and_partial_files_fill_in() {
        let dir = std::env::temp_dir().join(format!("meno-cfg-{}", std::process::id()));
        let path = dir.join("config.toml");
        assert_eq!(Config::load(&path).unwrap(), Config::default());
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            &path,
            "[llm]\nmodel = \"llama3\"\n[generation]\ncount = 0\n",
        )
        .unwrap();
        let c = Config::load(&path).unwrap();
        assert_eq!(c.llm.model, "llama3");
        assert_eq!(c.llm.base_url, LlmConfig::default().base_url);
        assert_eq!(c.generation.count, 0);
        assert_eq!(c.study, StudyConfig::default());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn save_then_load_round_trips() {
        let dir = std::env::temp_dir().join(format!("meno-cfg2-{}", std::process::id()));
        let path = dir.join("nested/config.toml");
        let mut c = Config::default();
        c.llm.temperature = 0.2;
        c.save(&path).unwrap();
        assert_eq!(Config::load(&path).unwrap(), c);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn invalid_toml_is_an_error_not_defaults() {
        let dir = std::env::temp_dir().join(format!("meno-cfg3-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("config.toml");
        std::fs::write(&path, "llm = = =").unwrap();
        assert!(matches!(Config::load(&path), Err(ConfigError::Parse(_))));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn api_key_prefers_env_var() {
        let mut c = LlmConfig {
            api_key: "literal".into(),
            api_key_env: "MENO_TEST_KEY_UNSET".into(),
            ..Default::default()
        };
        assert_eq!(c.resolved_api_key().as_deref(), Some("literal"));
        c.api_key.clear();
        assert_eq!(c.resolved_api_key(), None);
    }
}

#[cfg(test)]
mod vision_tests {
    use super::*;

    #[test]
    fn the_vision_settings_share_the_server_and_get_more_room() {
        assert!(
            LlmConfig::default().vision().is_none(),
            "unset means no vision"
        );
        let c = LlmConfig {
            vision_model: " llava ".into(),
            ..Default::default()
        };
        let v = c.vision().unwrap();
        assert_eq!(v.model, "llava");
        assert_eq!(v.base_url, c.base_url);
        assert!(v.max_tokens >= 8192 && v.timeout_secs >= 600);
        let big = LlmConfig {
            vision_model: "v".into(),
            max_tokens: 20_000,
            timeout_secs: 900,
            ..Default::default()
        };
        assert_eq!(
            (
                big.vision().unwrap().max_tokens,
                big.vision().unwrap().timeout_secs
            ),
            (20_000, 900)
        );
    }
}
