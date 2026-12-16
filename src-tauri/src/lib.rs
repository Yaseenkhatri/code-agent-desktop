pub mod agent;
pub mod db;
pub mod mcp;
pub mod tools;

use agent::{AgentState, resolve_tool_approval, run_agent_turn};
use tauri::Manager;

/// Template demo command; remove once App.tsx stops calling it.
#[tauri::command]
fn greet(name: &str) -> String {
    format!("Hello, {}! You've been greeted from Rust!", name)
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .manage(AgentState::default())
        .manage(mcp::McpRegistry::default())
        .setup(|app| {
            let data_dir = app.path().app_data_dir()?;
            let pool = tauri::async_runtime::block_on(db::init(&data_dir))?;
            app.manage(pool);
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            greet,
            run_agent_turn,
            resolve_tool_approval
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
