//! API keys live in the OS keychain (Windows Credential Manager, macOS
//! Keychain, Linux Secret Service), never in SQLite or config files.

use std::collections::HashMap;
use std::sync::Mutex;

use crate::llm::providers::Provider;

const SERVICE: &str = "code-agent-desktop";

/// Keychain-backed key store with an in-memory cache.
#[derive(Default)]
pub struct KeyStore {
    cache: Mutex<HashMap<Provider, Option<String>>>,
}

impl KeyStore {
    pub fn get(&self, provider: Provider) -> Option<String> {
        if !provider.takes_key() {
            return None;
        }
        let mut cache = self.cache.lock().expect("key cache poisoned");
        cache
            .entry(provider)
            .or_insert_with(|| {
                keyring::Entry::new(SERVICE, provider.id())
                    .and_then(|e| e.get_password())
                    .ok()
                    .filter(|k| !k.trim().is_empty())
            })
            .clone()
    }

    pub fn has_key(&self, provider: Provider) -> bool {
        !provider.needs_key() || self.get(provider).is_some()
    }

    pub fn set(&self, provider: Provider, key: &str) -> Result<(), String> {
        let key = key.trim();
        let entry = keyring::Entry::new(SERVICE, provider.id()).map_err(|e| e.to_string())?;
        if key.is_empty() {
            // Deleting a key that was never stored is fine.
            let _ = entry.delete_credential();
        } else {
            entry.set_password(key).map_err(|e| e.to_string())?;
        }
        self.cache
            .lock()
            .expect("key cache poisoned")
            .insert(provider, (!key.is_empty()).then(|| key.to_string()));
        Ok(())
    }
}
