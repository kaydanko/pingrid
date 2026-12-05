mod awake;
mod checker;
mod legacy;
mod probe;
mod tls;
mod updater;
mod ws;

use tauri_plugin_sql::{Migration, MigrationKind};

fn migrations() -> Vec<Migration> {
    vec![Migration {
        version: 1,
        description: "create_core_tables",
        sql: "CREATE TABLE IF NOT EXISTS resources (
                  id TEXT PRIMARY KEY,
                  position INTEGER NOT NULL DEFAULT 0,
                  data TEXT NOT NULL
              );
              CREATE TABLE IF NOT EXISTS kv (
                  key TEXT PRIMARY KEY,
                  value TEXT NOT NULL
              );",
        kind: MigrationKind::Up,
    }]
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let builder = tauri::Builder::default();
    // Android installs updates through PackageInstaller, from Kotlin.
    #[cfg(target_os = "android")]
    let builder = builder.plugin(updater::android::init());
    builder
        .plugin(
            tauri_plugin_sql::Builder::default()
                .add_migrations("sqlite:pingrid.db", migrations())
                .build(),
        )
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_opener::init())
        .manage(awake::AwakeState::default())
        .manage(updater::Updater::default())
        .setup(|app| {
            legacy::migrate(app.handle());
            updater::cleanup(app.handle());
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            checker::check_http,
            checker::post_json,
            checker::post_form,
            tls::inspect_tls,
            awake::keep_awake,
            updater::update_status,
            updater::update_check,
            updater::update_install,
        ])
        .run(tauri::generate_context!())
        .expect("error while running Pingrid");
}
