//! Android: the APK goes to the system through `PackageInstaller`
//! (gen/android/…/UpdaterPlugin.kt). Android shows its own dialog and
//! replaces the app if the person agrees; the new APK must carry the same
//! signing key, or Android refuses it.

use std::path::Path;
use tauri::plugin::{Builder, PluginHandle, TauriPlugin};
use tauri::{AppHandle, Manager, Wry};

struct Installer(PluginHandle<Wry>);

pub fn init() -> TauriPlugin<Wry> {
    Builder::new("pingrid-updater")
        .setup(|app, api| {
            let handle = api.register_android_plugin("app.syntrope.pingrid", "UpdaterPlugin")?;
            app.manage(Installer(handle));
            Ok(())
        })
        .build()
}

pub fn install_apk(app: &AppHandle, apk: &Path) -> Result<(), String> {
    let installer = app.try_state::<Installer>().ok_or("installer plugin is not loaded")?;
    installer
        .0
        .run_mobile_plugin::<serde_json::Value>("installApk", serde_json::json!({ "path": apk.to_string_lossy() }))
        .map(drop)
        .map_err(|e| e.to_string())
}
