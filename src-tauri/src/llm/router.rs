//! Free-model router.
//!
//! Keeps an ordered chain of free models. For each request it picks the first
//! model that has a key, is not cooling down, fits the request's size, and
//! supports tools. When a model hits a rate limit, runs out of quota, or
//! fails, the router records why, cools it down until the provider says the
//! limit resets, and moves on to the next model.

use std::collections::{HashMap, HashSet};
use std::sync::{Mutex, RwLock};

use serde::Serialize;
use serde_json::Value;
use sqlx::SqlitePool;

use super::client::{self, Completion};
use super::providers::{self, ModelCandidate, Provider};
use super::ratelimit::{Failure, RateInfo};
use super::text_tools::{self, StreamFilter};
use super::{Message, Usage, estimate_tokens, now_ms};
use crate::db;
use crate::secrets::KeyStore;

/// Tokens reserved for the model's reply when checking context fit.
const OUTPUT_RESERVE: u64 = 2048;
/// Safety limit on models per provider. Every free model is listed; the
/// panel groups them by provider, so no provider can push another out.
const MAX_PER_PROVIDER: usize = 100;

/// Events the router reports while serving one request.
#[derive(Debug, Clone)]
pub enum RouterEvent {
    Token(String),
    /// A model was picked. `reason` says why the previous one was skipped.
    ModelSelected {
        key: String,
        reason: Option<String>,
    },
    /// Text already streamed from a failed model should be thrown away.
    DiscardPartial,
}

#[derive(Debug, Default, Clone)]
struct LimitState {
    cooldown_until: Option<i64>,
    reason: Option<String>,
    last_rate: RateInfo,
    /// Failures in a row since the last success; drives `backoff_until`.
    strikes: u32,
    /// Largest request (in our token estimate) the model accepts, learned
    /// from a "request too large" error such as Groq's per-minute caps.
    max_request_tokens: Option<u64>,
}

/// Converts a provider's stated limit into our token estimate, using the
/// refused request's size in both units: our `needed` vs its `requested`.
fn learned_cap(limit: u64, requested: Option<u64>, needed: u64) -> u64 {
    match requested {
        Some(r) if r > 0 => (limit as u128 * needed as u128 / r as u128) as u64,
        _ => limit,
    }
}

/// Cooldown for a model that keeps failing. Free models often refuse with
/// a bare 429 and no reset time, so the provider's guess (or our 60 s
/// default) is stretched: 5, then 15, then 30 minutes for repeat failures.
fn backoff_until(provider_until: i64, strikes: u32, now: i64) -> i64 {
    const MIN: i64 = 60_000;
    let floor = match strikes {
        0 | 1 => 0,
        2 => 5 * MIN,
        3 => 15 * MIN,
        _ => 30 * MIN,
    };
    provider_until.max(now + floor)
}

/// A user-added OpenAI-compatible service. The key, if any, lives in the
/// keychain under the slot's id.
#[derive(Debug, Clone, PartialEq, Serialize, serde::Deserialize)]
pub struct CustomProvider {
    pub id: Provider,
    pub name: String,
    pub base_url: String,
}

/// Checks a custom provider's name and address; returns them cleaned.
fn validate_custom(name: &str, base_url: &str) -> Result<(String, String), String> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > 40 {
        return Err("Give the provider a name of 1 to 40 characters.".into());
    }
    let url = base_url.trim().trim_end_matches('/');
    let rest = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))
        .ok_or("The address must start with https:// (or http:// for a local server).")?;
    if rest.is_empty() || rest.contains(char::is_whitespace) {
        return Err("That address doesn't look right. Example: https://api.example.com/v1".into());
    }
    Ok((name.to_string(), url.to_string()))
}

/// The user's choices about the model chain, saved in the `model_prefs`
/// setting. Keys are `provider/model`. Models the user hasn't placed keep
/// their default order after the placed ones, so newly discovered models
/// still show up.
#[derive(Debug, Clone, Default, PartialEq, Serialize, serde::Deserialize)]
#[serde(default)]
pub struct ModelPrefs {
    /// Preferred order, first is tried first.
    pub order: Vec<String>,
    /// Models never picked.
    pub disabled: Vec<String>,
    /// Always tried before every other model.
    pub pinned: Option<String>,
    /// Preferred provider order; providers not listed follow in the
    /// default order (Groq, OpenRouter, Ollama).
    pub provider_order: Vec<Provider>,
    /// Providers turned off as a whole: none of their models are picked.
    pub disabled_providers: Vec<Provider>,
}

impl ModelPrefs {
    /// A pinned model is never also off, and lists hold no duplicates.
    fn normalized(mut self) -> Self {
        let mut seen = HashSet::new();
        self.order.retain(|k| seen.insert(k.clone()));
        let mut seen = HashSet::new();
        self.disabled.retain(|k| seen.insert(k.clone()));
        let mut seen = HashSet::new();
        self.provider_order.retain(|p| seen.insert(*p));
        let mut seen = HashSet::new();
        self.disabled_providers.retain(|p| seen.insert(*p));
        if let Some(p) = &self.pinned {
            self.disabled.retain(|k| k != p);
        }
        self
    }
}

/// The chain in the order the user chose: the pinned model, then each
/// provider in the user's provider order, and within a provider the models
/// they placed, then the rest in default order (stable sort).
pub fn apply_prefs(chain: &[ModelCandidate], prefs: &ModelPrefs) -> Vec<ModelCandidate> {
    let provider_rank = |p: Provider| {
        prefs
            .provider_order
            .iter()
            .position(|q| *q == p)
            .unwrap_or(Provider::ALL.len() + providers::default_rank(p))
    };
    let mut ordered = chain.to_vec();
    ordered.sort_by_key(|c| {
        let key = c.key();
        (
            prefs.pinned.as_deref() != Some(key.as_str()),
            provider_rank(c.provider),
            prefs
                .order
                .iter()
                .position(|k| *k == key)
                .unwrap_or(usize::MAX),
        )
    });
    ordered
}

/// Per-model status for the usage panel.
#[derive(Debug, Clone, Serialize)]
pub struct ModelStatus {
    pub key: String,
    pub provider: Provider,
    pub model: String,
    pub context_window: u64,
    /// False for models that run tools in text mode.
    pub supports_tools: bool,
    /// "ready" | "cooling" | "no_key" | "auth_failed" | "disabled"
    pub state: &'static str,
    /// Turned off by the user: never picked.
    pub disabled: bool,
    /// Pinned by the user: always tried first.
    pub pinned: bool,
    /// The whole provider is turned off.
    pub provider_disabled: bool,
    pub cooldown_until: Option<i64>,
    pub reason: Option<String>,
    pub active: bool,
    pub requests_today: i64,
    pub prompt_tokens_today: i64,
    pub completion_tokens_today: i64,
    pub failures_today: i64,
    pub remaining_requests: Option<u64>,
    pub remaining_tokens: Option<u64>,
}

#[derive(Debug, Clone, Serialize)]
pub struct RefreshResult {
    pub chain: Vec<ModelCandidate>,
    pub errors: Vec<String>,
}

pub struct ModelRouter {
    http: reqwest::Client,
    pool: SqlitePool,
    pub keys: KeyStore,
    /// Default order from discovery; `chain()` applies the user's prefs.
    chain: RwLock<Vec<ModelCandidate>>,
    prefs: RwLock<ModelPrefs>,
    custom: RwLock<Vec<CustomProvider>>,
    /// Off by default: paid providers (OpenAI) are neither listed nor used.
    allow_paid: std::sync::atomic::AtomicBool,
    limits: Mutex<HashMap<String, LimitState>>,
    auth_failed: Mutex<HashSet<Provider>>,
    active: Mutex<Option<String>>,
}

fn today(now: i64) -> i64 {
    now.div_euclid(86_400_000)
}

impl ModelRouter {
    pub async fn load(pool: SqlitePool) -> Result<Self, sqlx::Error> {
        let chain: Vec<ModelCandidate> = db::get_setting(&pool, "model_chain")
            .await?
            .and_then(|json| serde_json::from_str(&json).ok())
            .unwrap_or_default();
        let custom: Vec<CustomProvider> = db::get_setting(&pool, "custom_providers")
            .await?
            .and_then(|json| serde_json::from_str(&json).ok())
            .unwrap_or_default();
        let allow_paid = db::get_setting(&pool, "allow_paid_models")
            .await?
            .as_deref()
            == Some("true");
        let prefs: ModelPrefs = db::get_setting(&pool, "model_prefs")
            .await?
            .and_then(|json| serde_json::from_str(&json).ok())
            .unwrap_or_default();

        let mut limits = HashMap::new();
        for (key, until, reason) in db::load_cooldowns(&pool, now_ms()).await? {
            limits.insert(
                key,
                LimitState {
                    cooldown_until: Some(until),
                    reason: Some(reason),
                    ..LimitState::default()
                },
            );
        }

        Ok(Self {
            http: client::build_http_client(),
            pool,
            keys: KeyStore::default(),
            chain: RwLock::new(chain),
            prefs: RwLock::new(prefs),
            custom: RwLock::new(custom),
            allow_paid: std::sync::atomic::AtomicBool::new(allow_paid),
            limits: Mutex::new(limits),
            auth_failed: Mutex::new(HashSet::new()),
            active: Mutex::new(None),
        })
    }

    pub fn http(&self) -> &reqwest::Client {
        &self.http
    }

    /// The chain in the order the user chose (disabled models included).
    pub fn chain(&self) -> Vec<ModelCandidate> {
        let base = self.chain.read().expect("chain lock");
        apply_prefs(&base, &self.prefs.read().expect("prefs lock"))
    }

    /// Where a provider's API lives: built in, or saved for a custom one.
    pub fn base_url(&self, provider: Provider) -> Option<String> {
        if provider.is_custom() {
            self.custom
                .read()
                .expect("custom lock")
                .iter()
                .find(|c| c.id == provider)
                .map(|c| c.base_url.clone())
        } else {
            Some(provider.base_url().to_string())
        }
    }

    pub fn custom_providers(&self) -> Vec<CustomProvider> {
        self.custom.read().expect("custom lock").clone()
    }

    async fn save_custom_list(&self, list: Vec<CustomProvider>) -> Result<(), String> {
        let json = serde_json::to_string(&list).map_err(|e| e.to_string())?;
        db::set_setting(&self.pool, "custom_providers", &json)
            .await
            .map_err(|e| e.to_string())?;
        *self.custom.write().expect("custom lock") = list;
        Ok(())
    }

    /// Adds or updates a custom provider. Its model list is fetched first:
    /// if that fails nothing is saved. `key`: `None` keeps the saved key,
    /// an empty string removes it. Returns the slot and how many models it has.
    pub async fn save_custom(
        &self,
        id: Option<Provider>,
        name: &str,
        base_url: &str,
        key: Option<String>,
    ) -> Result<(Provider, usize, RefreshResult), String> {
        let (name, base_url) = validate_custom(name, base_url)?;
        let mut list = self.custom_providers();
        let id = match id {
            Some(id) if id.is_custom() => id,
            Some(_) => return Err("Not a custom provider.".into()),
            None => *Provider::CUSTOM
                .iter()
                .find(|p| !list.iter().any(|c| c.id == **p))
                .ok_or("You can add up to 3 custom providers. Remove one first.")?,
        };
        let test_key = match &key {
            Some(k) => Some(k.trim().to_string()).filter(|k| !k.is_empty()),
            None => self.keys.get(id),
        };
        let models = providers::discover(&self.http, id, &base_url, test_key.as_deref())
            .await
            .map_err(|e| format!("Couldn't load the model list from {base_url}/models: {e}"))?;
        if models.is_empty() {
            return Err(format!(
                "{base_url}/models answered, but lists no chat models."
            ));
        }
        if let Some(k) = &key {
            self.keys.set(id, k)?;
        }
        let entry = CustomProvider { id, name, base_url };
        match list.iter_mut().find(|c| c.id == id) {
            Some(existing) => *existing = entry,
            None => list.push(entry),
        }
        self.save_custom_list(list).await?;
        self.clear_auth_failure(id);
        let refresh = self.refresh_models().await?;
        Ok((id, models.len(), refresh))
    }

    /// Removes a custom provider, its key and its models.
    pub async fn remove_custom(&self, id: Provider) -> Result<RefreshResult, String> {
        let list: Vec<CustomProvider> = self
            .custom_providers()
            .into_iter()
            .filter(|c| c.id != id)
            .collect();
        self.save_custom_list(list).await?;
        self.keys.set(id, "")?;
        self.refresh_models().await
    }

    pub fn allow_paid(&self) -> bool {
        self.allow_paid.load(std::sync::atomic::Ordering::SeqCst)
    }

    /// Turns paid models on or off, then rebuilds the model list so they
    /// appear or disappear.
    pub async fn set_allow_paid(&self, enabled: bool) -> Result<RefreshResult, String> {
        db::set_setting(
            &self.pool,
            "allow_paid_models",
            if enabled { "true" } else { "false" },
        )
        .await
        .map_err(|e| e.to_string())?;
        self.allow_paid
            .store(enabled, std::sync::atomic::Ordering::SeqCst);
        self.refresh_models().await
    }

    pub fn prefs(&self) -> ModelPrefs {
        self.prefs.read().expect("prefs lock").clone()
    }

    /// Saves the user's order, off and pinned choices; they apply to the
    /// next request.
    pub async fn set_prefs(&self, prefs: ModelPrefs) -> Result<(), String> {
        let prefs = prefs.normalized();
        let json = serde_json::to_string(&prefs).map_err(|e| e.to_string())?;
        db::set_setting(&self.pool, "model_prefs", &json)
            .await
            .map_err(|e| e.to_string())?;
        *self.prefs.write().expect("prefs lock") = prefs;
        Ok(())
    }

    /// Call after the user changes a key so a failed provider gets retried.
    pub fn clear_auth_failure(&self, provider: Provider) {
        self.auth_failed
            .lock()
            .expect("auth lock")
            .remove(&provider);
    }

    /// Rebuilds the chain from every provider's live model list.
    pub async fn refresh_models(&self) -> Result<RefreshResult, String> {
        let mut found = Vec::new();
        let mut errors = Vec::new();
        for provider in Provider::ALL {
            let key = self.keys.get(provider);
            if (provider.needs_key() && key.is_none()) || (provider.is_paid() && !self.allow_paid())
            {
                continue;
            }
            // Custom slots without a saved provider are skipped.
            let Some(base_url) = self.base_url(provider) else {
                continue;
            };
            match providers::discover(&self.http, provider, &base_url, key.as_deref()).await {
                Ok(models) => found.extend(models),
                // Ollama not running is normal; don't report it.
                Err(_) if provider == Provider::Ollama => {}
                Err(e) => errors.push(e),
            }
        }
        let chain = providers::build_chain(found, MAX_PER_PROVIDER);
        let json = serde_json::to_string(&chain).map_err(|e| e.to_string())?;
        db::set_setting(&self.pool, "model_chain", &json)
            .await
            .map_err(|e| e.to_string())?;
        *self.chain.write().expect("chain lock") = chain.clone();
        Ok(RefreshResult { chain, errors })
    }

    /// Picks the first usable model, or explains why none is usable.
    fn pick(
        &self,
        needed_tokens: u64,
        skip: &HashSet<String>,
        now: i64,
    ) -> Result<ModelCandidate, String> {
        let chain = self.chain();
        let prefs = self.prefs();
        if chain.is_empty() {
            return Err(
                "No models configured. Add an API key in Settings, then refresh models.".into(),
            );
        }
        let limits = self.limits.lock().expect("limits lock");
        let auth_failed = self.auth_failed.lock().expect("auth lock");
        let mut soonest: Option<i64> = None;
        let mut too_small = 0;
        let mut turned_off = 0;

        for c in chain.iter() {
            let key = c.key();
            // A paid model never runs unless allowed, even from a stale list;
            // a removed custom provider's models never run either.
            if (c.provider.is_paid() && !self.allow_paid())
                || (c.provider.is_custom() && self.base_url(c.provider).is_none())
            {
                continue;
            }
            if prefs.disabled.contains(&key) || prefs.disabled_providers.contains(&c.provider) {
                turned_off += 1;
                continue;
            }
            if skip.contains(&key)
                || auth_failed.contains(&c.provider)
                || !self.keys.has_key(c.provider)
            {
                continue;
            }
            let learned = limits
                .get(&key)
                .and_then(|l| l.max_request_tokens)
                .unwrap_or(u64::MAX);
            if c.context_window.min(learned) < needed_tokens {
                too_small += 1;
                continue;
            }
            if let Some(until) = limits.get(&key).and_then(|l| l.cooldown_until)
                && until > now
            {
                soonest = Some(soonest.map_or(until, |s| s.min(until)));
                continue;
            }
            return Ok(c.clone());
        }

        Err(match soonest {
            Some(at) => format!(
                "All free models are rate-limited. The next one frees up in {}s.",
                (at - now + 999) / 1000
            ),
            None if too_small > 0 => format!(
                "This conversation (~{needed_tokens} tokens) is too large for every available model. Start a new chat."
            ),
            None if turned_off == chain.len() => {
                "Every model is turned off. Turn one on in the model panel.".into()
            }
            None => "No usable model: check your API keys in Settings.".into(),
        })
    }

    /// Sends one chat request, switching models until one succeeds.
    pub async fn chat(
        &self,
        messages: &[Message],
        tools: Option<&Value>,
        on: &mut (dyn FnMut(RouterEvent) + Send),
    ) -> Result<Completion, String> {
        let mut size = messages
            .iter()
            .map(|m| {
                serde_json::to_string(m)
                    .map(|s| estimate_tokens(&s))
                    .unwrap_or(0)
            })
            .sum::<u64>();
        if let Some(t) = tools {
            size += estimate_tokens(&t.to_string());
        }
        let needed = size + OUTPUT_RESERVE;

        let mut skip = HashSet::new();
        let mut reason: Option<String> = None;
        loop {
            let candidate = self.pick(needed, &skip, now_ms())?;
            let key = candidate.key();
            *self.active.lock().expect("active lock") = Some(key.clone());
            on(RouterEvent::ModelSelected {
                key: key.clone(),
                reason: reason.take(),
            });

            let api_key = self.keys.get(candidate.provider);
            let base_url = self.base_url(candidate.provider).unwrap_or_default();
            // Models without native tool support get the tools as text.
            let text_tools = tools.filter(|_| !candidate.supports_tools);
            let text_messages = text_tools.map(|t| text_tools::to_text_messages(messages, t));
            let mut filter = StreamFilter::default();
            let result = {
                let mut on_token = |t: &str| {
                    let shown = if text_tools.is_some() {
                        filter.push(t)
                    } else {
                        t.to_string()
                    };
                    if !shown.is_empty() {
                        on(RouterEvent::Token(shown));
                    }
                };
                client::stream_chat(
                    &self.http,
                    &candidate,
                    &base_url,
                    api_key.as_deref(),
                    text_messages.as_deref().unwrap_or(messages),
                    if text_tools.is_some() { None } else { tools },
                    &mut on_token,
                )
                .await
            };

            match result {
                Ok(mut completion) => {
                    if let Some(t) = text_tools {
                        let rest = filter.finish();
                        if !rest.is_empty() {
                            on(RouterEvent::Token(rest));
                        }
                        apply_text_tool_calls(&mut completion, t, now_ms());
                    }
                    let usage = completion.usage.unwrap_or(Usage {
                        prompt_tokens: size,
                        completion_tokens: estimate_tokens(&completion.content),
                    });
                    self.after_success(&key, &completion.rate, usage).await;
                    return Ok(completion);
                }
                Err(e) => {
                    let e = *e;
                    if e.partial {
                        on(RouterEvent::DiscardPartial);
                    }
                    let _ = db::record_usage(&self.pool, today(now_ms()), &key, 0, 0, true).await;
                    reason = Some(
                        self.after_failure(&candidate, e.failure, e.rate, needed, &mut skip)
                            .await?,
                    );
                }
            }
        }
    }

    async fn after_success(&self, key: &str, rate: &RateInfo, usage: Usage) {
        let exhausted = rate.exhausted_until();
        {
            let mut limits = self.limits.lock().expect("limits lock");
            let state = limits.entry(key.to_string()).or_default();
            state.last_rate = rate.clone();
            state.strikes = 0;
            state.cooldown_until = exhausted;
            state.reason = exhausted.map(|_| "quota used up; waiting for reset".to_string());
        }
        if let Some(until) = exhausted {
            let _ = db::save_cooldown(&self.pool, key, until, "quota used up").await;
        }
        let _ = db::record_usage(
            &self.pool,
            today(now_ms()),
            key,
            usage.prompt_tokens,
            usage.completion_tokens,
            false,
        )
        .await;
    }

    /// Records a failure. Returns the reason to show when switching, or an
    /// error if switching models cannot help.
    async fn after_failure(
        &self,
        candidate: &ModelCandidate,
        failure: Failure,
        rate: RateInfo,
        needed: u64,
        skip: &mut HashSet<String>,
    ) -> Result<String, String> {
        let key = candidate.key();
        let strikes = {
            let mut limits = self.limits.lock().expect("limits lock");
            let state = limits.entry(key.clone()).or_default();
            state.strikes += 1;
            state.strikes
        };
        let now = now_ms();
        let (cooldown, reason) = match failure {
            Failure::RateLimited { until, message } => (
                Some(backoff_until(until, strikes, now)),
                format!("rate limited: {message}"),
            ),
            Failure::ModelUnavailable { until, message } => {
                (Some(until), format!("unavailable: {message}"))
            }
            Failure::Transient { until, message } => (
                Some(backoff_until(until, strikes, now)),
                format!("error: {message}"),
            ),
            Failure::TooLarge {
                message,
                limit,
                requested,
            } => {
                skip.insert(key.clone());
                // Remember the size limit so later, still-large requests skip
                // this model instead of failing on it at every step.
                if let Some(limit) = limit {
                    let cap = learned_cap(limit, requested, needed);
                    let mut limits = self.limits.lock().expect("limits lock");
                    let state = limits.entry(key.clone()).or_default();
                    state.max_request_tokens =
                        Some(state.max_request_tokens.map_or(cap, |c| c.min(cap)));
                }
                (None, format!("request too large: {message}"))
            }
            Failure::Auth { message } => {
                self.auth_failed
                    .lock()
                    .expect("auth lock")
                    .insert(candidate.provider);
                (
                    None,
                    format!("{} key rejected: {message}", candidate.provider.id()),
                )
            }
            Failure::Fatal { message } => return Err(message),
        };

        {
            let mut limits = self.limits.lock().expect("limits lock");
            let state = limits.entry(key.clone()).or_default();
            state.last_rate = rate;
            if cooldown.is_some() {
                state.cooldown_until = cooldown;
            }
            state.reason = Some(reason.clone());
        }
        if let Some(until) = cooldown {
            let _ = db::save_cooldown(&self.pool, &key, until, &reason).await;
        }
        Ok(format!("{key} {reason}"))
    }

    /// Snapshot of every model in the chain for the usage panel.
    pub async fn status(&self) -> Vec<ModelStatus> {
        let now = now_ms();
        let usage = db::load_usage(&self.pool, today(now))
            .await
            .unwrap_or_default();
        let chain = self.chain();
        let prefs = self.prefs();
        let limits = self.limits.lock().expect("limits lock").clone();
        let auth_failed = self.auth_failed.lock().expect("auth lock").clone();
        let active = self.active.lock().expect("active lock").clone();

        chain
            .into_iter()
            .map(|c| {
                let key = c.key();
                let limit = limits.get(&key).cloned().unwrap_or_default();
                let cooling = limit.cooldown_until.filter(|&u| u > now);
                let provider_disabled = prefs.disabled_providers.contains(&c.provider);
                let disabled = prefs.disabled.contains(&key);
                let state = if disabled || provider_disabled {
                    "disabled"
                } else if !self.keys.has_key(c.provider) {
                    "no_key"
                } else if auth_failed.contains(&c.provider) {
                    "auth_failed"
                } else if cooling.is_some() {
                    "cooling"
                } else {
                    "ready"
                };
                let u = usage.get(&key).copied().unwrap_or_default();
                ModelStatus {
                    active: active.as_deref() == Some(key.as_str()),
                    provider: c.provider,
                    model: c.model,
                    context_window: c.context_window,
                    supports_tools: c.supports_tools,
                    state,
                    disabled,
                    pinned: prefs.pinned.as_deref() == Some(key.as_str()),
                    provider_disabled,
                    cooldown_until: cooling,
                    reason: if state == "ready" { None } else { limit.reason },
                    requests_today: u.requests,
                    prompt_tokens_today: u.prompt_tokens,
                    completion_tokens_today: u.completion_tokens,
                    failures_today: u.failures,
                    remaining_requests: limit.last_rate.remaining_requests,
                    remaining_tokens: limit.last_rate.remaining_tokens,
                    key,
                }
            })
            .collect()
    }
}

/// Reads the tool calls out of a text-mode reply. Ids get a timestamp so
/// they stay unique across turns, as the native API requires.
fn apply_text_tool_calls(completion: &mut Completion, tools: &Value, now: i64) {
    let parsed =
        text_tools::parse_text_tool_calls(&completion.content, &text_tools::tool_names(tools));
    completion.content = parsed.text;
    completion.tool_calls = parsed
        .calls
        .into_iter()
        .enumerate()
        .map(|(i, mut c)| {
            c.id = format!("text_{now}_{i}");
            c
        })
        .collect();
    completion.tool_errors = parsed.errors;
}

#[cfg(test)]
mod tests {
    use super::*;

    // Ollama needs no API key, so these tests never touch the OS keychain.
    fn local(model: &str, context_window: u64) -> ModelCandidate {
        ModelCandidate {
            provider: Provider::Ollama,
            model: model.into(),
            context_window,
            supports_tools: true,
        }
    }

    #[test]
    fn text_mode_reply_becomes_tool_calls_with_unique_ids() {
        let tools = serde_json::json!([
            {"type": "function", "function": {"name": "read_file", "parameters": {}}}
        ]);
        let mut c = Completion {
            content: "Checking.
<tool_call>{\"name\":\"read_file\",\"arguments\":{\"path\":\"a\"}}</tool_call>
<tool_call>oops</tool_call>"
                .into(),
            tool_calls: Vec::new(),
            usage: None,
            rate: RateInfo::default(),
            tool_errors: Vec::new(),
        };
        apply_text_tool_calls(&mut c, &tools, 42);
        assert_eq!(c.content, "Checking.");
        assert_eq!(c.tool_calls.len(), 1);
        assert_eq!(c.tool_calls[0].id, "text_42_0");
        assert_eq!(c.tool_calls[0].function.name, "read_file");
        assert_eq!(c.tool_errors.len(), 1);
    }

    #[test]
    fn backoff_grows_with_repeated_failures() {
        let now = 1_000_000;
        let provider = now + 60_000;
        assert_eq!(backoff_until(provider, 1, now), provider);
        assert_eq!(backoff_until(provider, 2, now), now + 5 * 60_000);
        assert_eq!(backoff_until(provider, 3, now), now + 15 * 60_000);
        assert_eq!(backoff_until(provider, 9, now), now + 30 * 60_000);
        // A longer reset reported by the provider always wins.
        let daily = now + 6 * 60 * 60_000;
        assert_eq!(backoff_until(daily, 2, now), daily);
    }

    #[tokio::test]
    async fn repeated_rate_limits_back_off_and_success_resets() {
        let r = router_with(vec![local("a", 32_000), local("b", 32_000)]).await;
        let a = local("a", 32_000);
        let limited = || Failure::RateLimited {
            until: now_ms() + 60_000,
            message: "Provider returned error".into(),
        };
        for _ in 0..2 {
            r.after_failure(
                &a,
                limited(),
                RateInfo::default(),
                1000,
                &mut HashSet::new(),
            )
            .await
            .unwrap();
        }
        let until = r.limits.lock().unwrap()["ollama/a"].cooldown_until.unwrap();
        assert!(until >= now_ms() + 4 * 60_000, "second strike waits ~5 min");

        let usage = Usage {
            prompt_tokens: 1,
            completion_tokens: 1,
        };
        r.after_success("ollama/a", &RateInfo::default(), usage)
            .await;
        assert_eq!(r.limits.lock().unwrap()["ollama/a"].strikes, 0);
    }

    #[test]
    fn learned_cap_converts_provider_tokens_to_our_estimate() {
        // We estimated 10k, the provider counted 12k and allows 6k: our
        // estimate must stay under 5k for the request to fit.
        assert_eq!(learned_cap(6000, Some(12_000), 10_000), 5000);
        assert_eq!(learned_cap(6000, None, 10_000), 6000);
    }

    #[tokio::test]
    async fn learned_size_limit_skips_model_for_later_requests() {
        let r = router_with(vec![local("a", 32_000), local("b", 32_000)]).await;
        r.after_failure(
            &local("a", 32_000),
            Failure::TooLarge {
                message: "TPM".into(),
                limit: Some(8000),
                requested: Some(9000),
            },
            RateInfo::default(),
            9000,
            &mut HashSet::new(),
        )
        .await
        .unwrap();
        // A fresh request that is still too big skips "a"...
        assert_eq!(r.pick(9000, &HashSet::new(), 0).unwrap().model, "b");
        // ...but a small one may use it again.
        assert_eq!(r.pick(2000, &HashSet::new(), 0).unwrap().model, "a");
    }

    #[test]
    fn prefs_pin_then_order_then_default() {
        let chain = vec![local("a", 1), local("b", 1), local("c", 1), local("d", 1)];
        let prefs = ModelPrefs {
            order: vec!["ollama/c".into(), "ollama/gone".into(), "ollama/b".into()],
            pinned: Some("ollama/d".into()),
            ..ModelPrefs::default()
        };
        let order: Vec<String> = apply_prefs(&chain, &prefs)
            .into_iter()
            .map(|c| c.model)
            .collect();
        assert_eq!(order, ["d", "c", "b", "a"]);
        assert_eq!(apply_prefs(&chain, &ModelPrefs::default()), chain);
    }

    #[test]
    fn pinning_turns_a_model_back_on() {
        let p = ModelPrefs {
            order: vec!["x".into(), "x".into()],
            disabled: vec!["x".into(), "y".into()],
            pinned: Some("x".into()),
            ..ModelPrefs::default()
        }
        .normalized();
        assert_eq!(p.order, ["x"]);
        assert_eq!(p.disabled, ["y"]);
    }

    #[tokio::test]
    async fn pick_follows_prefs_and_survives_restart() {
        let r = router_with(vec![
            local("a", 32_000),
            local("b", 32_000),
            local("c", 32_000),
        ])
        .await;
        r.set_prefs(ModelPrefs {
            order: vec!["ollama/c".into()],
            disabled: vec!["ollama/a".into()],
            ..ModelPrefs::default()
        })
        .await
        .unwrap();
        assert_eq!(r.pick(1000, &HashSet::new(), 0).unwrap().model, "c");
        let skip: HashSet<String> = ["ollama/c".to_string()].into();
        assert_eq!(
            r.pick(1000, &skip, 0).unwrap().model,
            "b",
            "a is turned off"
        );

        let reloaded = ModelRouter::load(r.pool.clone()).await.unwrap();
        assert_eq!(reloaded.prefs().disabled, ["ollama/a"]);

        r.set_prefs(ModelPrefs {
            disabled: vec!["ollama/a".into(), "ollama/b".into(), "ollama/c".into()],
            ..ModelPrefs::default()
        })
        .await
        .unwrap();
        let err = r.pick(1000, &HashSet::new(), 0).unwrap_err();
        assert!(err.contains("Every model is turned off"), "{err}");
    }

    #[test]
    fn provider_order_groups_models_and_keeps_pin_first() {
        let m = |provider, model: &str| ModelCandidate {
            provider,
            model: model.into(),
            context_window: 32_000,
            supports_tools: true,
        };
        let chain = vec![
            m(Provider::Groq, "g1"),
            m(Provider::Groq, "g2"),
            m(Provider::OpenRouter, "r1"),
            m(Provider::Ollama, "o1"),
        ];
        let prefs = ModelPrefs {
            provider_order: vec![Provider::OpenRouter],
            order: vec!["groq/g2".into()],
            pinned: Some("ollama/o1".into()),
            ..ModelPrefs::default()
        };
        let order: Vec<String> = apply_prefs(&chain, &prefs)
            .into_iter()
            .map(|c| c.model)
            .collect();
        assert_eq!(order, ["o1", "r1", "g2", "g1",]);
    }

    #[tokio::test]
    async fn disabled_provider_is_never_picked() {
        let r = router_with(vec![local("a", 32_000)]).await;
        r.set_prefs(ModelPrefs {
            disabled_providers: vec![Provider::Ollama],
            ..ModelPrefs::default()
        })
        .await
        .unwrap();
        let err = r.pick(1000, &HashSet::new(), 0).unwrap_err();
        assert!(err.contains("Every model is turned off"), "{err}");
        let status = r.status().await;
        assert!(status[0].provider_disabled);
        assert_eq!(status[0].state, "disabled");
    }

    #[tokio::test]
    async fn paid_models_never_run_unless_allowed() {
        let paid = ModelCandidate {
            provider: Provider::OpenAI,
            model: "gpt-next".into(),
            context_window: 128_000,
            supports_tools: true,
        };
        // A stale list holds a paid model ahead of a free one.
        let r = router_with(vec![paid, local("free", 32_000)]).await;
        assert!(!r.allow_paid());
        assert_eq!(r.pick(1000, &HashSet::new(), 0).unwrap().model, "free");
    }

    #[test]
    fn validates_custom_provider_details() {
        assert_eq!(
            validate_custom(" Cerebras ", "https://api.example.ai/v1/ ").unwrap(),
            (
                "Cerebras".to_string(),
                "https://api.example.ai/v1".to_string()
            )
        );
        assert!(validate_custom("Local", "http://localhost:1234/v1").is_ok());
        assert!(validate_custom("", "https://x.ai/v1").is_err());
        assert!(validate_custom("X", "api.example.ai/v1").is_err());
        assert!(validate_custom("X", "https://").is_err());
    }

    #[tokio::test]
    async fn removed_custom_provider_models_never_run() {
        let custom = ModelCandidate {
            provider: Provider::Custom1,
            model: "c".into(),
            context_window: 32_000,
            supports_tools: true,
        };
        // A saved chain still lists a custom model, but its provider is gone.
        let r = router_with(vec![custom, local("free", 32_000)]).await;
        assert_eq!(r.base_url(Provider::Custom1), None);
        assert_eq!(r.pick(1000, &HashSet::new(), 0).unwrap().model, "free");
    }

    async fn router_with(chain: Vec<ModelCandidate>) -> ModelRouter {
        let router = ModelRouter::load(db::init_in_memory().await).await.unwrap();
        *router.chain.write().unwrap() = chain;
        router
    }

    #[tokio::test]
    async fn picks_first_model_in_chain() {
        let r = router_with(vec![local("a", 32_000), local("b", 32_000)]).await;
        let picked = r.pick(1000, &HashSet::new(), 0).unwrap();
        assert_eq!(picked.model, "a");
    }

    #[tokio::test]
    async fn switches_to_next_model_after_rate_limit() {
        let r = router_with(vec![local("a", 32_000), local("b", 32_000)]).await;
        let a = local("a", 32_000);
        let reason = r
            .after_failure(
                &a,
                Failure::RateLimited {
                    until: now_ms() + 60_000,
                    message: "limit".into(),
                },
                RateInfo::default(),
                1000,
                &mut HashSet::new(),
            )
            .await
            .unwrap();
        assert!(reason.contains("rate limited"));
        let picked = r.pick(1000, &HashSet::new(), now_ms()).unwrap();
        assert_eq!(picked.model, "b");

        // Cooldown survives a restart via the database.
        let reloaded = ModelRouter::load(r.pool.clone()).await.unwrap();
        assert!(reloaded.limits.lock().unwrap().contains_key("ollama/a"));
    }

    #[tokio::test]
    async fn returns_to_model_after_cooldown_ends() {
        let r = router_with(vec![local("a", 32_000), local("b", 32_000)]).await;
        r.limits.lock().unwrap().insert(
            "ollama/a".into(),
            LimitState {
                cooldown_until: Some(5_000),
                ..LimitState::default()
            },
        );
        assert_eq!(r.pick(1000, &HashSet::new(), 4_000).unwrap().model, "b");
        assert_eq!(r.pick(1000, &HashSet::new(), 6_000).unwrap().model, "a");
    }

    #[tokio::test]
    async fn skips_models_too_small_for_the_request() {
        let r = router_with(vec![local("small", 8_000), local("big", 128_000)]).await;
        assert_eq!(r.pick(20_000, &HashSet::new(), 0).unwrap().model, "big");
        let err = r.pick(500_000, &HashSet::new(), 0).unwrap_err();
        assert!(err.contains("too large"));
    }

    #[tokio::test]
    async fn reports_when_all_models_are_rate_limited() {
        let r = router_with(vec![local("a", 32_000)]).await;
        r.limits.lock().unwrap().insert(
            "ollama/a".into(),
            LimitState {
                cooldown_until: Some(30_000),
                ..LimitState::default()
            },
        );
        let err = r.pick(1000, &HashSet::new(), 0).unwrap_err();
        assert!(err.contains("next one frees up in 30s"), "{err}");
    }

    #[tokio::test]
    async fn too_large_skips_only_for_this_request() {
        let r = router_with(vec![local("a", 32_000), local("b", 32_000)]).await;
        let mut skip = HashSet::new();
        r.after_failure(
            &local("a", 32_000),
            Failure::TooLarge {
                message: "TPM".into(),
                limit: None,
                requested: None,
            },
            RateInfo::default(),
            1000,
            &mut skip,
        )
        .await
        .unwrap();
        assert_eq!(r.pick(1000, &skip, 0).unwrap().model, "b");
        assert_eq!(r.pick(1000, &HashSet::new(), 0).unwrap().model, "a");
    }

    #[tokio::test]
    async fn records_daily_usage() {
        let r = router_with(vec![local("a", 32_000)]).await;
        let usage = Usage {
            prompt_tokens: 100,
            completion_tokens: 20,
        };
        r.after_success("ollama/a", &RateInfo::default(), usage)
            .await;
        r.after_success("ollama/a", &RateInfo::default(), usage)
            .await;
        let status = r.status().await;
        assert_eq!(status[0].requests_today, 2);
        assert_eq!(status[0].prompt_tokens_today, 200);
        assert_eq!(status[0].state, "ready");
    }
}
