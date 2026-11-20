//! `<data>/claude.conf`: KEY=value like agent.conf. The API key is never
//! logged or shown: `Conf` deliberately has no `Debug`, and errors name the
//! file and the key's name, never its value.

use crate::conf;
use std::path::Path;

pub const MODELS: [(&str, &str); 3] = [("claude-opus-5-5", "Opus 5.5"), ("claude-sonnet-5-5", "Sonnet 5.5"), ("claude-haiku-5-5", "Haiku 5.5")];

#[derive(Clone)]
pub struct Conf {
    pub api_key: String,
    pub model: String,
    pub effort: String,
    pub max_tokens: u32,
    /// how much history one request may carry, KB
    pub history_kb: usize,
    /// no trailing slash
    pub api_url: String,
}

impl Conf {
    pub fn load(data: &Path) -> Result<Conf, String> {
        let s = std::fs::read_to_string(data.join("claude.conf")).map_err(|_| "no claude.conf".to_string())?;
        Conf::parse(&s)
    }

    pub fn parse(text: &str) -> Result<Conf, String> {
        let mut c = Conf { api_key: String::new(), model: MODELS[0].0.into(), effort: "low".into(), max_tokens: 4096, history_kb: 12, api_url: "https://api.anthropic.com".into() };
        for (k, v) in conf::pairs(text) {
            match k {
                "api_key" => c.api_key = v,
                "model" if !v.is_empty() => c.model = v,
                "effort" if !v.is_empty() => c.effort = v,
                "max_tokens" => c.max_tokens = v.parse().unwrap_or(4096).clamp(256, 16384),
                "history_kb" => c.history_kb = v.parse().unwrap_or(12).clamp(2, 96),
                "api_url" if !v.is_empty() => c.api_url = v.trim_end_matches('/').into(),
                _ => {}
            }
        }
        if c.api_key.is_empty() {
            return Err("claude.conf: api_key is needed".into());
        }
        if !c.model.starts_with("claude-") {
            return Err("claude.conf: model must be a claude-* name".into());
        }
        // plain http only to this phone (tests against scripts/claude-mock.py)
        let local = ["http://127.0.0.1", "http://localhost"].iter().any(|p| c.api_url.strip_prefix(p).is_some_and(|r| r.is_empty() || r.starts_with(':')));
        if !c.api_url.starts_with("https://") && !local {
            return Err("claude.conf: api_url must be https (http only for 127.0.0.1)".into());
        }
        Ok(c)
    }

    /// Rewrite only the `model=` line (Options > Model).
    pub fn set_model(data: &Path, model: &str) -> bool {
        let p = data.join("claude.conf");
        let text = std::fs::read_to_string(&p).unwrap_or_default();
        let new = conf::set_line(&text, "model", model);
        let tmp = data.join("claude.conf.tmp");
        std::fs::write(&tmp, new).and_then(|_| std::fs::rename(&tmp, &p)).is_ok()
    }

    pub fn model_name(&self) -> &str {
        name_of(&self.model)
    }
}

/// A model's name ("claude-sonnet-5-5" -> "Sonnet 5.5"), or its id when it
/// is not one of `MODELS`.
pub fn name_of(id: &str) -> &str {
    MODELS.iter().find(|m| m.0 == id).map_or(id, |m| m.1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_and_overrides() {
        let c = Conf::parse("api_key=sk-test\n").unwrap();
        assert_eq!((c.model.as_str(), c.effort.as_str(), c.max_tokens, c.history_kb), ("claude-opus-5-5", "low", 4096, 12));
        assert_eq!(c.api_url, "https://api.anthropic.com");
        let c = Conf::parse("# c\napi_key=\"k\"\nmodel=claude-haiku-5-5\neffort=medium\nhistory_kb=48\napi_url=http://127.0.0.1:8099/\n").unwrap();
        assert_eq!((c.model_name(), c.effort.as_str(), c.history_kb, c.api_url.as_str()), ("Haiku 5.5", "medium", 48, "http://127.0.0.1:8099"));
    }

    #[test]
    fn refuses_what_would_leak_or_not_work() {
        assert!(Conf::parse("model=claude-opus-5-5").err().unwrap().contains("api_key"));
        assert!(Conf::parse("api_key=k\napi_url=http://example.com").is_err());
        assert!(Conf::parse("api_key=k\napi_url=http://127.0.0.1.evil.com").is_err());
        assert!(Conf::parse("api_key=k\nmodel=gpt").is_err());
        // the error never carries the key
        assert!(!Conf::parse("api_key=SECRET\nmodel=x").err().unwrap().contains("SECRET"));
    }

    #[test]
    fn model_rewrite_keeps_the_rest() {
        let d = std::env::temp_dir().join(format!("claude-conf-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("claude.conf"), "# mine\napi_key=k\nmodel=claude-opus-5-5\n").unwrap();
        assert!(Conf::set_model(&d, "claude-sonnet-5-5"));
        assert_eq!(std::fs::read_to_string(d.join("claude.conf")).unwrap(), "# mine\napi_key=k\nmodel=claude-sonnet-5-5\n");
        assert_eq!(Conf::load(&d).unwrap().model, "claude-sonnet-5-5");
        let _ = std::fs::remove_dir_all(&d);
    }
}
