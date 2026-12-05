//! Updates from the syntrope store, by the store's protocol
//! (selfMarket docs/app-updates.md): check the store's update file, download
//! the newer build, verify size and SHA-256, put it in place, restart.
//!
//! tauri-plugin-updater does not fit: it wants minisign signatures and
//! `.app.tar.gz` archives, while the store serves ordinary installers.
//!
//! The frontend starts a check (on launch when the setting is on, or from the
//! button), follows `updater://status`, and calls `update_install` once the
//! status is `ready` and nothing is left unsaved.

#[cfg(target_os = "android")]
pub mod android;
mod feed;
mod fetch;
mod install;
mod version;

use feed::Release;
use fetch::DownloadError;
use install::{After, StageError, Staged};
use serde::Serialize;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tauri::{AppHandle, Emitter, Manager, State};

pub const EVENT: &str = "updater://status";
/// 429s in a row before a run gives up until the next launch or click.
const MAX_WAITS: u32 = 5;

/// What the settings panel shows. `reason` values are i18n keys on the frontend.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(tag = "phase", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum Status {
    Idle,
    Checking,
    /// Nothing newer in the store (or no build for this system at all).
    UpToDate { version: String },
    Downloading { version: String, received: u64, total: u64 },
    /// The store's gate said 429: the next try is not before `until_ms`.
    Waiting { version: String, until_ms: u64 },
    /// Downloaded, verified and unpacked; `update_install` finishes the job.
    Ready { version: String },
    Installing { version: String },
    /// A newer version exists, but this copy cannot replace itself.
    Manual { version: String, page: Option<String>, reason: String },
    /// `check`, `download`, `corrupt` or `install`.
    Failed { reason: String },
}

#[derive(Default)]
pub struct Updater(Mutex<Inner>);

#[derive(Default)]
struct Inner {
    status: Option<Status>,
    running: bool,
    /// Someone pressed the button during this run: failures are shown, not swallowed.
    manual: bool,
    staged: Option<(String, Staged)>,
}

impl Updater {
    fn status(&self) -> Status {
        self.0.lock().unwrap().status.clone().unwrap_or(Status::Idle)
    }
}

fn set(app: &AppHandle, status: Status) {
    let state = app.state::<Updater>();
    state.0.lock().unwrap().status = Some(status.clone());
    let _ = app.emit(EVENT, status);
}

/// A failure in a run nobody asked for is not news: back to idle, try again next launch.
fn fail(app: &AppHandle, reason: &str, detail: &str) {
    eprintln!("[pingrid] update {reason}: {detail}");
    let manual = app.state::<Updater>().0.lock().unwrap().manual;
    set(app, if manual { Status::Failed { reason: reason.into() } } else { Status::Idle });
}

/// The running version. `PINGRID_UPDATE_AS=0.0.1` makes the updater treat
/// the app as that version, to try an update against the live store.
fn current_version(app: &AppHandle) -> String {
    std::env::var("PINGRID_UPDATE_AS")
        .ok()
        .filter(|v| version::is_valid(v))
        .unwrap_or_else(|| app.package_info().version.to_string())
}

fn cache_dir(app: &AppHandle) -> Result<PathBuf, String> {
    let dir = app.path().app_cache_dir().map_err(|e| e.to_string())?.join("updates");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    Ok(dir)
}

fn download_path(dir: &std::path::Path, version: &str) -> PathBuf {
    dir.join(format!("{}-{version}.{}", feed::SLUG, install::EXT))
}

fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}

/// On launch, before any check can start: drop downloads of versions not
/// newer than this one, and a staged copy that never got installed.
pub fn cleanup(app: &AppHandle) {
    install::cleanup_staged(app);
    let Ok(dir) = app.path().app_cache_dir().map(|d| d.join("updates")) else { return };
    let Ok(entries) = std::fs::read_dir(&dir) else { return };
    let current = current_version(app);
    let prefix = format!("{}-", feed::SLUG);
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        let keep = name
            .strip_prefix(&prefix)
            .and_then(|rest| rest.strip_suffix(&format!(".{}", install::EXT)))
            .is_some_and(|v| version::is_newer(v, &current));
        if keep {
            continue;
        }
        if path.is_dir() {
            // A disk image mount point left by a crash is just an empty folder.
            let _ = std::fs::remove_dir(&path);
        } else {
            let _ = std::fs::remove_file(&path);
        }
    }
}

/* ------------------------------- commands ------------------------------ */

#[tauri::command]
pub fn update_status(state: State<'_, Updater>) -> Status {
    state.status()
}

/// Start a check; follow `updater://status` for the rest. A click during a
/// run (or while an update waits to be installed) does not start another.
#[tauri::command]
pub fn update_check(app: AppHandle, state: State<'_, Updater>, manual: bool) -> Status {
    {
        let mut inner = state.0.lock().unwrap();
        inner.manual |= manual;
        if inner.running {
            return inner.status.clone().unwrap_or(Status::Idle);
        }
        if let (Some((version, _)), Some(Status::Ready { .. })) = (&inner.staged, &inner.status) {
            return Status::Ready { version: version.clone() };
        }
        inner.running = true;
        inner.manual = manual;
    }
    set(&app, Status::Checking);
    let run_app = app.clone();
    tauri::async_runtime::spawn(async move {
        run(&run_app).await;
        run_app.state::<Updater>().0.lock().unwrap().running = false;
    });
    Status::Checking
}

/// Put the staged update in place. On desktop the app exits here and comes
/// back as the new version; on Android the system's dialog takes over.
#[tauri::command]
pub async fn update_install(app: AppHandle, state: State<'_, Updater>) -> Result<(), String> {
    let (version, staged) = state.0.lock().unwrap().staged.clone().ok_or("no update is ready")?;
    set(&app, Status::Installing { version: version.clone() });
    match install::install(&app, &staged) {
        Ok(After::Exit) => {
            app.exit(0);
            Ok(())
        }
        Ok(After::Stay) => {
            // If the person cancels Android's dialog, the button can bring it back.
            set(&app, Status::Ready { version });
            Ok(())
        }
        Err(e) => {
            state.0.lock().unwrap().staged = None;
            eprintln!("[pingrid] update install: {e}");
            set(&app, Status::Failed { reason: "install".into() });
            Err(e)
        }
    }
}

/* --------------------------------- run --------------------------------- */

async fn run(app: &AppHandle) {
    let current = current_version(app);
    let Some(os) = feed::store_os() else {
        set(app, Status::UpToDate { version: current });
        return;
    };

    let release = match fetch::get_feed(&feed::feed_url(os)).await {
        Ok((status, body)) => match feed::parse(status, &body, feed::SLUG, os) {
            Ok(Some(r)) => r,
            Ok(None) => {
                set(app, Status::UpToDate { version: current });
                return;
            }
            Err(e) => return fail(app, "check", &e.to_string()),
        },
        Err(e) => return fail(app, "check", &e),
    };
    if !version::is_newer(&release.version, &current) {
        set(app, Status::UpToDate { version: current });
        return;
    }

    let manual = |reason: &str| Status::Manual { version: release.version.clone(), page: release.page.clone(), reason: reason.into() };
    if let Err(reason) = install::preflight(app) {
        set(app, manual(reason));
        return;
    }

    let file = match cache_dir(app) {
        Ok(dir) => download_path(&dir, &release.version),
        Err(e) => return fail(app, "download", &e),
    };
    // A download kept from an earlier launch saves one of the store's downloads.
    if !fetch::verify(&file, &release).unwrap_or(false) {
        if let Err(e) = download(app, &release, &file).await {
            return fail(app, if e == DownloadError::Corrupt { "corrupt" } else { "download" }, &e.to_string());
        }
    }

    match install::stage(app, &file, &release.version) {
        Ok(staged) => {
            app.state::<Updater>().0.lock().unwrap().staged = Some((release.version.clone(), staged));
            set(app, Status::Ready { version: release.version.clone() });
        }
        Err(StageError::Manual(reason)) => set(app, manual(reason)),
        Err(StageError::Failed(e)) => fail(app, "install", &e),
    }
}

/// Download, waiting out the store's 429s exactly as long as it asks.
async fn download(app: &AppHandle, release: &Release, file: &std::path::Path) -> Result<(), DownloadError> {
    let version = release.version.clone();
    let mut waits = 0;
    loop {
        set(app, Status::Downloading { version: version.clone(), received: 0, total: release.size });
        let last = Mutex::new((Instant::now(), 0u64));
        let progress = |received: u64, total: u64| {
            let mut last = last.lock().unwrap();
            let step = total / 100;
            if received == total || (received - last.1 >= step && last.0.elapsed() >= Duration::from_millis(250)) {
                *last = (Instant::now(), received);
                set(app, Status::Downloading { version: version.clone(), received, total });
            }
        };
        match fetch::download(release, file, progress).await {
            Err(DownloadError::RateLimited(wait)) if waits < MAX_WAITS => {
                waits += 1;
                set(app, Status::Waiting { version: version.clone(), until_ms: now_ms() + wait.as_millis() as u64 });
                tokio::time::sleep(wait).await;
            }
            other => return other,
        }
    }
}
