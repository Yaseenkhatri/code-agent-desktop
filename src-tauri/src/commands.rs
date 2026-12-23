//! Settings commands for the UI: API keys, the free-model chain, and usage.

use std::sync::atomic::Ordering;

use serde::Serialize;
use tauri::State;

use crate::agent::AgentState;
use crate::llm::providers::{self, Provider};
use crate::llm::router::{ModelPrefs, ModelRouter, ModelStatus, RefreshResult};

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

#[derive(Serialize)]
pub struct AddKeyResult {
    provider: &'static str,
    /// True when this replaced a key already saved for the same provider.
    replaced: bool,
    refresh: RefreshResult,
}

/// Saves a pasted key of any supported provider: the provider is detected
/// from the key itself, then the model chain is rebuilt.
#[tauri::command]
pub async fn add_api_key(
    key: String,
    router: State<'_, ModelRouter>,
) -> Result<AddKeyResult, String> {
    let provider = providers::identify_key(router.http(), &key).await?;
    let replaced = router.keys.get(provider).is_some();
    router.keys.set(provider, &key)?;
    router.clear_auth_failure(provider);
    Ok(AddKeyResult {
        provider: provider.id(),
        replaced,
        refresh: router.refresh_models().await?,
    })
}

/// Deletes a provider's saved key, then rebuilds the model chain.
#[tauri::command]
pub async fn remove_api_key(
    provider: String,
    router: State<'_, ModelRouter>,
) -> Result<RefreshResult, String> {
    let provider = Provider::from_id(&provider).ok_or("unknown provider")?;
    router.keys.set(provider, "")?;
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

#[tauri::command]
pub fn get_model_prefs(router: State<'_, ModelRouter>) -> ModelPrefs {
    router.prefs()
}

/// Saves the user's model order, off and pinned choices; returns the
/// updated status list in the new order.
#[tauri::command]
pub async fn set_model_prefs(
    prefs: ModelPrefs,
    router: State<'_, ModelRouter>,
) -> Result<Vec<ModelStatus>, String> {
    router.set_prefs(prefs).await?;
    Ok(router.status().await)
}
