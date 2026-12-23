//! Provider presets and model discovery.
//!
//! Model names change often, so nothing is hardcoded: the free-model chain is
//! built from each provider's live `/models` list.

use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Provider {
    Groq,
    OpenRouter,
    OpenAI,
    Ollama,
    /// User-added OpenAI-compatible services (name, address and optional
    /// key in the `custom_providers` setting and the keychain).
    Custom1,
    Custom2,
    Custom3,
}

impl Provider {
    pub const ALL: [Provider; 7] = [
        Provider::Groq,
        Provider::OpenRouter,
        Provider::OpenAI,
        Provider::Ollama,
        Provider::Custom1,
        Provider::Custom2,
        Provider::Custom3,
    ];

    pub const CUSTOM: [Provider; 3] = [Provider::Custom1, Provider::Custom2, Provider::Custom3];

    pub fn id(self) -> &'static str {
        match self {
            Provider::Groq => "groq",
            Provider::OpenRouter => "openrouter",
            Provider::OpenAI => "openai",
            Provider::Ollama => "ollama",
            Provider::Custom1 => "custom1",
            Provider::Custom2 => "custom2",
            Provider::Custom3 => "custom3",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|p| p.id() == id)
    }

    /// Built-in address. Custom providers have none: theirs is saved by
    /// the user (`ModelRouter::base_url`).
    pub fn base_url(self) -> &'static str {
        match self {
            Provider::Groq => "https://api.groq.com/openai/v1",
            Provider::OpenRouter => "https://openrouter.ai/api/v1",
            Provider::OpenAI => "https://api.openai.com/v1",
            Provider::Ollama => "http://localhost:11434/v1",
            Provider::Custom1 | Provider::Custom2 | Provider::Custom3 => "",
        }
    }

    pub fn is_custom(self) -> bool {
        Self::CUSTOM.contains(&self)
    }

    pub fn label(self) -> &'static str {
        match self {
            Provider::Groq => "Groq",
            Provider::OpenRouter => "OpenRouter",
            Provider::OpenAI => "OpenAI",
            Provider::Ollama => "Ollama",
            Provider::Custom1 | Provider::Custom2 | Provider::Custom3 => "Custom provider",
        }
    }

    /// Paid providers are used only when the user allows paid models.
    pub fn is_paid(self) -> bool {
        self == Provider::OpenAI
    }

    /// A key is required to use it. Ollama runs locally; for custom
    /// providers the key is optional (local servers often have none).
    pub fn needs_key(self) -> bool {
        !matches!(self, Provider::Ollama) && !self.is_custom()
    }

    /// A key may be stored for it.
    pub fn takes_key(self) -> bool {
        self != Provider::Ollama
    }
}

/// One model the router may use.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ModelCandidate {
    pub provider: Provider,
    pub model: String,
    pub context_window: u64,
    pub supports_tools: bool,
}

impl ModelCandidate {
    /// Stable key used for limit tracking and the database.
    pub fn key(&self) -> String {
        format!("{}/{}", self.provider.id(), self.model)
    }
}

/// Smallest context a text-mode model needs to fit the tool instructions
/// plus a useful amount of code.
const MIN_TEXT_MODE_CONTEXT: u64 = 16_000;

/// Fetches the free models a provider offers right now. Models without
/// native tool support are included and marked, to run in text mode.
/// OpenAI is paid: the router asks for its models only when the user has
/// allowed paid models.
pub async fn discover(
    http: &reqwest::Client,
    provider: Provider,
    base_url: &str,
    key: Option<&str>,
) -> Result<Vec<ModelCandidate>, String> {
    let url = match provider {
        Provider::Ollama => "http://localhost:11434/api/tags".to_string(),
        _ => format!("{}/models", base_url.trim_end_matches('/')),
    };
    let mut req = http.get(&url);
    if let Some(k) = key {
        req = req.bearer_auth(k);
    }
    let resp = req.send().await.map_err(|e| e.to_string())?;
    if !resp.status().is_success() {
        return Err(format!("{} returned HTTP {}", provider.id(), resp.status()));
    }
    let body: Value = resp.json().await.map_err(|e| e.to_string())?;
    let mut models = parse_models(provider, &body);
    if provider == Provider::Ollama {
        mark_ollama_tool_support(http, &mut models).await;
    }
    Ok(models)
}

/// Ollama's model list doesn't say which models support tools, and a
/// native tool request to one that doesn't fails. `/api/show` reports it
/// per model; anything unconfirmed runs in text mode, which works for all.
async fn mark_ollama_tool_support(http: &reqwest::Client, models: &mut [ModelCandidate]) {
    let checks = futures_util::future::join_all(models.iter().map(|m| async move {
        let resp = http
            .post("http://localhost:11434/api/show")
            .json(&serde_json::json!({ "model": m.model }))
            .send()
            .await
            .ok()?;
        let body: Value = resp.json().await.ok()?;
        Some(ollama_supports_tools(&body))
    }))
    .await;
    for (m, supports) in models.iter_mut().zip(checks) {
        m.supports_tools = supports.unwrap_or(false);
    }
}

/// Reads `capabilities` from an Ollama `/api/show` reply. Older Ollama
/// versions don't send it, so a missing list means no.
pub fn ollama_supports_tools(show: &Value) -> bool {
    show["capabilities"]
        .as_array()
        .is_some_and(|caps| caps.iter().any(|c| c.as_str() == Some("tools")))
}

pub fn parse_models(provider: Provider, body: &Value) -> Vec<ModelCandidate> {
    let empty = Vec::new();
    match provider {
        Provider::OpenRouter => {
            let mut models: Vec<ModelCandidate> = body["data"]
                .as_array()
                .unwrap_or(&empty)
                .iter()
                .filter(|m| is_openrouter_free(m))
                .filter_map(|m| {
                    Some(ModelCandidate {
                        provider,
                        model: m["id"].as_str()?.to_string(),
                        context_window: m["context_length"].as_u64().unwrap_or(8192),
                        supports_tools: has_tools_param(m),
                    })
                })
                // Text mode spends part of the context on tool instructions.
                .filter(|m| m.supports_tools || m.context_window >= MIN_TEXT_MODE_CONTEXT)
                .collect();
            // Native tool support first (more reliable), then largest context.
            models.sort_by_key(|m| {
                (
                    std::cmp::Reverse(m.supports_tools),
                    std::cmp::Reverse(m.context_window),
                )
            });
            models
        }
        Provider::Groq => body["data"]
            .as_array()
            .unwrap_or(&empty)
            .iter()
            .filter(|m| m["active"].as_bool().unwrap_or(true))
            .filter_map(|m| {
                let id = m["id"].as_str()?;
                is_chat_model(id).then(|| ModelCandidate {
                    provider,
                    model: id.to_string(),
                    context_window: m["context_window"].as_u64().unwrap_or(8192),
                    supports_tools: true,
                })
            })
            .collect(),
        Provider::Ollama => body["models"]
            .as_array()
            .unwrap_or(&empty)
            .iter()
            .filter_map(|m| {
                let id = m["name"].as_str()?;
                is_chat_model(id).then(|| ModelCandidate {
                    provider,
                    model: id.to_string(),
                    context_window: 8192,
                    // Confirmed per model by `mark_ollama_tool_support`.
                    supports_tools: false,
                })
            })
            .collect(),
        // OpenAI's list has no context sizes or capabilities, so chat models
        // are recognised by what they are not.
        Provider::Custom1 | Provider::Custom2 | Provider::Custom3 => body["data"]
            .as_array()
            .unwrap_or(&empty)
            .iter()
            .filter_map(|m| {
                let id = m["id"].as_str()?;
                is_chat_model(id).then(|| ModelCandidate {
                    provider,
                    model: id.to_string(),
                    context_window: custom_context(m),
                    // Native tools unless the provider says otherwise.
                    supports_tools: m["supported_parameters"]
                        .as_array()
                        .is_none_or(|ps| ps.iter().any(|p| p.as_str() == Some("tools"))),
                })
            })
            .collect(),
        Provider::OpenAI => body["data"]
            .as_array()
            .unwrap_or(&empty)
            .iter()
            .filter_map(|m| {
                let id = m["id"].as_str()?;
                (is_chat_model(id) && is_openai_chat_model(id)).then(|| ModelCandidate {
                    provider,
                    model: id.to_string(),
                    context_window: OPENAI_CONTEXT,
                    supports_tools: true,
                })
            })
            .collect(),
    }
}

/// Free means every listed price is zero: tokens, but also per-request,
/// image, web-search and reasoning fees. A model with no price list counts
/// only if its id ends in `:free`.
fn is_openrouter_free(m: &Value) -> bool {
    let Some(prices) = m["pricing"].as_object().filter(|p| !p.is_empty()) else {
        return m["id"].as_str().is_some_and(|id| id.ends_with(":free"));
    };
    prices.values().all(|v| {
        let price = match v {
            Value::String(s) => s.trim().parse::<f64>().ok(),
            Value::Number(n) => n.as_f64(),
            _ => None,
        };
        price == Some(0.0)
    })
}

fn has_tools_param(m: &Value) -> bool {
    m["supported_parameters"]
        .as_array()
        .is_some_and(|ps| ps.iter().any(|p| p.as_str() == Some("tools")))
}

/// Filters out speech, embedding, moderation and image models.
/// Context assumed for a custom provider's model that doesn't report one.
const CUSTOM_DEFAULT_CONTEXT: u64 = 32_000;

/// Reads the context size the way different OpenAI-compatible servers name
/// it (OpenRouter, Groq, Mistral, vLLM).
fn custom_context(m: &Value) -> u64 {
    [
        "context_length",
        "context_window",
        "max_context_length",
        "max_model_len",
    ]
    .iter()
    .find_map(|k| m[*k].as_u64())
    .unwrap_or(CUSTOM_DEFAULT_CONTEXT)
}

/// Context assumed for OpenAI chat models, whose list doesn't report it.
const OPENAI_CONTEXT: u64 = 128_000;

/// OpenAI also lists image, audio, realtime, search, moderation and old
/// completion-only models; none of them work as a chat agent.
fn is_openai_chat_model(id: &str) -> bool {
    let id = id.to_lowercase();
    ![
        "dall-e",
        "davinci",
        "babbage",
        "moderation",
        "realtime",
        "audio",
        "transcribe",
        "search",
        "computer-use",
        "instruct",
        "codex",
        "sora",
    ]
    .iter()
    .any(|bad| id.contains(bad))
}

fn is_chat_model(id: &str) -> bool {
    let id = id.to_lowercase();
    ![
        "whisper", "tts", "embed", "guard", "playai", "orpheus", "vision", "image",
    ]
    .iter()
    .any(|bad| id.contains(bad))
}

/// Guesses a key's provider from its prefix. `sk-or-` must be checked before
/// the plain `sk-` that OpenAI uses.
pub fn detect_from_prefix(key: &str) -> Option<Provider> {
    let key = key.trim();
    if key.starts_with("gsk_") {
        Some(Provider::Groq)
    } else if key.starts_with("sk-or-") {
        Some(Provider::OpenRouter)
    } else if key.starts_with("sk-") {
        Some(Provider::OpenAI)
    } else {
        None
    }
}

/// Result of testing a key against one provider.
#[derive(Debug, Clone, PartialEq)]
pub enum KeyCheck {
    Valid,
    Rejected,
    /// Network error or unexpected status: the key could not be judged.
    Unknown(String),
}

/// Tests a key with a cheap authenticated request. OpenRouter's `/models` is
/// public, so it is checked with `/key` instead.
pub async fn check_key(http: &reqwest::Client, provider: Provider, key: &str) -> KeyCheck {
    let url = match provider {
        Provider::Ollama => return KeyCheck::Valid,
        Provider::OpenRouter => format!("{}/key", provider.base_url()),
        _ => format!("{}/models", provider.base_url()),
    };
    match http.get(&url).bearer_auth(key.trim()).send().await {
        Ok(r) if r.status().is_success() => KeyCheck::Valid,
        Ok(r) if matches!(r.status().as_u16(), 401 | 403) => KeyCheck::Rejected,
        Ok(r) => KeyCheck::Unknown(format!("HTTP {}", r.status())),
        Err(e) => KeyCheck::Unknown(e.to_string()),
    }
}

/// Works out which provider a pasted key belongs to. A recognised prefix is
/// confirmed with one request; an unknown prefix is tried against every
/// provider that takes a key.
pub async fn identify_key(http: &reqwest::Client, key: &str) -> Result<Provider, String> {
    let key = key.trim();
    if key.is_empty() {
        return Err("Paste a key first.".into());
    }
    if let Some(provider) = detect_from_prefix(key) {
        return match check_key(http, provider, key).await {
            KeyCheck::Rejected => Err(format!(
                "This looks like a {} key, but {} rejected it. Check that it was copied in full.",
                provider.label(),
                provider.label()
            )),
            // Offline or a provider hiccup: trust the prefix.
            KeyCheck::Valid | KeyCheck::Unknown(_) => Ok(provider),
        };
    }
    let candidates: Vec<Provider> = Provider::ALL
        .into_iter()
        .filter(|p| p.needs_key())
        .collect();
    let checks =
        futures_util::future::join_all(candidates.iter().map(|&p| check_key(http, p, key))).await;
    if let Some((&provider, _)) = candidates
        .iter()
        .zip(&checks)
        .find(|(_, c)| **c == KeyCheck::Valid)
    {
        return Ok(provider);
    }
    if checks.iter().any(|c| matches!(c, KeyCheck::Unknown(_))) {
        return Err(
            "Couldn't verify this key: check your internet connection and try again.".into(),
        );
    }
    Err("No supported provider accepted this key. Supported: Groq, OpenRouter, OpenAI.".into())
}

/// Default provider order: Groq (fast, generous free tier), OpenRouter,
/// local Ollama, then paid OpenAI.
pub fn default_rank(p: Provider) -> usize {
    match p {
        Provider::Groq => 0,
        Provider::OpenRouter => 1,
        Provider::Ollama => 2,
        Provider::Custom1 => 3,
        Provider::Custom2 => 4,
        Provider::Custom3 => 5,
        Provider::OpenAI => 6,
    }
}

/// Default chain order: Groq (fast, generous free tier), then OpenRouter free
/// models (largest context first), then local Ollama.
pub fn build_chain(
    mut discovered: Vec<ModelCandidate>,
    per_provider: usize,
) -> Vec<ModelCandidate> {
    discovered.sort_by_key(|c| default_rank(c.provider)); // stable: keeps per-provider order
    let mut taken: std::collections::HashMap<Provider, usize> = std::collections::HashMap::new();
    discovered.retain(|c| {
        let n = taken.entry(c.provider).or_default();
        *n += 1;
        *n <= per_provider
    });
    discovered
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn detects_provider_from_key_prefix() {
        assert_eq!(detect_from_prefix("gsk_abc123"), Some(Provider::Groq));
        assert_eq!(
            detect_from_prefix("  sk-or-v1-abc "),
            Some(Provider::OpenRouter)
        );
        assert_eq!(detect_from_prefix("sk-proj-abc"), Some(Provider::OpenAI));
        assert_eq!(detect_from_prefix("sk-abc"), Some(Provider::OpenAI));
        assert_eq!(detect_from_prefix("xai-abc"), None);
        assert_eq!(detect_from_prefix(""), None);
    }

    #[test]
    fn openrouter_keeps_free_models_native_tools_first() {
        let body = json!({"data": [
            {"id": "a/model:free", "context_length": 32000, "supported_parameters": ["tools"],
             "pricing": {"prompt": "0", "completion": "0"}},
            {"id": "b/paid", "context_length": 128000, "supported_parameters": ["tools"],
             "pricing": {"prompt": "0.000001", "completion": "0.000002"}},
            {"id": "c/free-no-tools:free", "context_length": 64000, "supported_parameters": [],
             "pricing": {"prompt": "0", "completion": "0"}},
            {"id": "d/big:free", "context_length": 128000, "supported_parameters": ["tools", "temperature"],
             "pricing": {"prompt": "0", "completion": "0"}},
            {"id": "e/tiny-no-tools:free", "context_length": 8192, "supported_parameters": [],
             "pricing": {"prompt": "0", "completion": "0"}}
        ]});
        let models = parse_models(Provider::OpenRouter, &body);
        let ids: Vec<(&str, bool)> = models
            .iter()
            .map(|m| (m.model.as_str(), m.supports_tools))
            .collect();
        assert_eq!(
            ids,
            [
                ("d/big:free", true),
                ("a/model:free", true),
                ("c/free-no-tools:free", false),
            ]
        );
    }

    #[test]
    fn openrouter_free_means_every_price_is_zero() {
        let free = json!({"id": "a:free", "pricing": {"prompt": "0", "completion": "0", "request": "0", "image": "0"}});
        assert!(is_openrouter_free(&free));
        let request_fee = json!({"id": "b:free", "pricing": {"prompt": "0", "completion": "0", "request": "0.002"}});
        assert!(!is_openrouter_free(&request_fee));
        // OpenRouter's auto-router lists -1 (variable price).
        let variable =
            json!({"id": "openrouter/auto", "pricing": {"prompt": "-1", "completion": "-1"}});
        assert!(!is_openrouter_free(&variable));
        assert!(is_openrouter_free(&json!({"id": "c:free"})));
        assert!(!is_openrouter_free(&json!({"id": "d/paid"})));
    }

    #[test]
    fn reads_ollama_tool_capability() {
        assert!(ollama_supports_tools(
            &json!({"capabilities": ["completion", "tools"]})
        ));
        assert!(!ollama_supports_tools(
            &json!({"capabilities": ["completion", "vision"]})
        ));
        // Older Ollama: no capabilities field, so text mode.
        assert!(!ollama_supports_tools(&json!({"modelfile": "..."})));
    }

    #[test]
    fn openai_lists_only_chat_models() {
        let body = json!({"data": [
            {"id": "gpt-next"}, {"id": "o-mini"}, {"id": "text-embedding-3-large"},
            {"id": "whisper-1"}, {"id": "dall-e-3"}, {"id": "gpt-next-realtime-preview"},
            {"id": "omni-moderation-latest"}, {"id": "gpt-next-audio"}
        ]});
        let ids: Vec<String> = parse_models(Provider::OpenAI, &body)
            .into_iter()
            .map(|m| m.model)
            .collect();
        assert_eq!(ids, ["gpt-next", "o-mini"]);
    }

    #[test]
    fn custom_provider_reads_context_and_tools() {
        let body = json!({"data": [
            {"id": "big-model", "max_model_len": 65536},
            {"id": "plain-model"},
            {"id": "no-tools", "context_length": 8000, "supported_parameters": ["temperature"]},
            {"id": "text-embedding-small"}
        ]});
        let models = parse_models(Provider::Custom2, &body);
        let got: Vec<(&str, u64, bool)> = models
            .iter()
            .map(|m| (m.model.as_str(), m.context_window, m.supports_tools))
            .collect();
        assert_eq!(
            got,
            [
                ("big-model", 65536, true),
                ("plain-model", CUSTOM_DEFAULT_CONTEXT, true),
                ("no-tools", 8000, false),
            ]
        );
        assert_eq!(Provider::from_id("custom2"), Some(Provider::Custom2));
        assert!(!Provider::Custom1.needs_key() && Provider::Custom1.takes_key());
    }

    #[test]
    fn groq_skips_non_chat_models() {
        let body = json!({"data": [
            {"id": "llama-big", "context_window": 131072, "active": true},
            {"id": "whisper-large-v3", "context_window": 448, "active": true},
            {"id": "old-model", "context_window": 8192, "active": false}
        ]});
        let models = parse_models(Provider::Groq, &body);
        assert_eq!(models.len(), 1);
        assert_eq!(models[0].context_window, 131072);
    }

    #[test]
    fn chain_puts_groq_first() {
        let c = |p, m: &str| ModelCandidate {
            provider: p,
            model: m.into(),
            context_window: 8192,
            supports_tools: true,
        };
        let chain = build_chain(
            vec![
                c(Provider::Ollama, "o"),
                c(Provider::OpenRouter, "r"),
                c(Provider::Groq, "g"),
            ],
            10,
        );
        let order: Vec<&str> = chain.iter().map(|m| m.model.as_str()).collect();
        assert_eq!(order, ["g", "r", "o"]);
    }

    #[test]
    fn chain_keeps_every_provider_when_one_has_many_models() {
        let c = |provider, model: String| ModelCandidate {
            provider,
            model,
            context_window: 32_000,
            supports_tools: true,
        };
        let mut found: Vec<ModelCandidate> = (0..20)
            .map(|i| c(Provider::Groq, format!("g{i}")))
            .collect();
        found.push(c(Provider::OpenRouter, "r0".into()));
        let chain = build_chain(found, 8);
        assert_eq!(chain.len(), 9);
        assert_eq!(chain[0].model, "g0");
        assert_eq!(chain[8].model, "r0", "OpenRouter must survive the cap");
    }
}
