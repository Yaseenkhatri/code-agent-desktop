pub mod agent;
pub mod commands;
pub mod db;
pub mod llm;
pub mod mcp;
pub mod secrets;
pub mod tools;

use tauri::{Emitter, Manager};

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_dialog::init())
        .manage(agent::AgentState::default())
        .manage(mcp::McpRegistry::default())
        .setup(|app| {
            let data_dir = app.path().app_data_dir()?;
            let pool = tauri::async_runtime::block_on(db::init(&data_dir))?;
            let router =
                tauri::async_runtime::block_on(llm::router::ModelRouter::load(pool.clone()))?;
            app.manage(pool);
            app.manage(router);
            // Rebuild the model list in the background so the saved one is
            // never stale (new or removed free models, changed rules).
            let handle = app.handle().clone();
            tauri::async_runtime::spawn(async move {
                let router = handle.state::<llm::router::ModelRouter>();
                if router.refresh_models().await.is_ok() {
                    let _ = handle.emit("usage:updated", ());
                }
            });
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            agent::run_agent_turn,
            agent::resolve_tool_approval,
            agent::cancel_agent_turn,
            agent::new_session,
            agent::set_auto_approve_edits,
            agent::undo_last_change,
            agent::list_sessions,
            agent::open_session,
            agent::delete_session,
            commands::get_settings,
            commands::add_api_key,
            commands::remove_api_key,
            commands::refresh_models,
            commands::get_model_status,
            commands::get_model_prefs,
            commands::set_model_prefs,
            commands::set_allow_paid_models,
            commands::list_custom_providers,
            commands::save_custom_provider,
            commands::remove_custom_provider,
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
