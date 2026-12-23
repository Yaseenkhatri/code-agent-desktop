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
    /// Paid providers (OpenAI) are listed and used only when this is on.
    allow_paid_models: bool,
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
                free: !p.is_paid(),
            })
            .collect(),
        allow_paid_models: router.allow_paid(),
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

/// Turns paid models (OpenAI) on or off and rebuilds the model list.
#[tauri::command]
pub async fn set_allow_paid_models(
    enabled: bool,
    router: State<'_, ModelRouter>,
) -> Result<RefreshResult, String> {
    router.set_allow_paid(enabled).await
}

#[derive(Serialize)]
pub struct CustomProviderInfo {
    id: &'static str,
    name: String,
    base_url: String,
    has_key: bool,
}

#[tauri::command]
pub fn list_custom_providers(router: State<'_, ModelRouter>) -> Vec<CustomProviderInfo> {
    router
        .custom_providers()
        .into_iter()
        .map(|c| CustomProviderInfo {
            id: c.id.id(),
            has_key: router.keys.get(c.id).is_some(),
            name: c.name,
            base_url: c.base_url,
        })
        .collect()
}

#[derive(Serialize)]
pub struct SaveCustomResult {
    id: &'static str,
    /// Chat models the provider lists.
    models: usize,
    refresh: RefreshResult,
}

/// Adds (`id` empty) or updates a custom OpenAI-compatible provider after
/// checking its model list. `key`: omitted keeps the saved key, empty
/// removes it.
#[tauri::command]
pub async fn save_custom_provider(
    id: Option<String>,
    name: String,
    base_url: String,
    key: Option<String>,
    router: State<'_, ModelRouter>,
) -> Result<SaveCustomResult, String> {
    let id = match id.as_deref() {
        Some(id) => Some(Provider::from_id(id).ok_or("unknown provider")?),
        None => None,
    };
    let (id, models, refresh) = router.save_custom(id, &name, &base_url, key).await?;
    Ok(SaveCustomResult {
        id: id.id(),
        models,
        refresh,
    })
}

#[tauri::command]
pub async fn remove_custom_provider(
    id: String,
    router: State<'_, ModelRouter>,
) -> Result<RefreshResult, String> {
    let id = Provider::from_id(&id)
        .filter(|p| p.is_custom())
        .ok_or("unknown custom provider")?;
    router.remove_custom(id).await
}
