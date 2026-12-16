//! Settings commands for the UI: API keys, the free-model chain, and usage.

use std::sync::atomic::Ordering;

use serde::Serialize;
use tauri::State;

use crate::agent::AgentState;
use crate::llm::providers::Provider;
use crate::llm::router::{ModelRouter, ModelStatus, RefreshResult};

#[derive(Serialize)]
pub struct ProviderInfo {
    id: &'static str,
    needs_key: bool,
    has_key: bool,
    /// Whether the router adds this provider's models automatically.
    free: bool,
}

#[derive(Serialize)]
pub struct Settings {
    providers: Vec<ProviderInfo>,
    auto_approve_edits: bool,
}

#[tauri::command]
pub fn get_settings(router: State<'_, ModelRouter>, agent: State<'_, AgentState>) -> Settings {
    Settings {
        providers: Provider::ALL
            .into_iter()
            .map(|p| ProviderInfo {
                id: p.id(),
                needs_key: p.needs_key(),
                has_key: p.needs_key() && router.keys.get(p).is_some(),
                free: p != Provider::OpenAI,
            })
            .collect(),
        auto_approve_edits: agent.auto_approve_edits.load(Ordering::SeqCst),
    }
}

/// Saves (or, with an empty key, removes) a provider key, then rebuilds the model chain.
#[tauri::command]
pub async fn set_api_key(
    provider: String,
    key: String,
    router: State<'_, ModelRouter>,
) -> Result<RefreshResult, String> {
    let provider = Provider::from_id(&provider).ok_or("unknown provider")?;
    router.keys.set(provider, &key)?;
    router.clear_auth_failure(provider);
    router.refresh_models().await
}

#[tauri::command]
pub async fn refresh_models(router: State<'_, ModelRouter>) -> Result<RefreshResult, String> {
    router.refresh_models().await
}

#[tauri::command]
pub async fn get_model_status(router: State<'_, ModelRouter>) -> Result<Vec<ModelStatus>, String> {
    Ok(router.status().await)
}
