//! Putting a verified download in place of the running app (docs/app-updates.md, §5).
//!
//! | System  | File        | How                                                              |
//! |---------|-------------|------------------------------------------------------------------|
//! | macOS   | `.dmg`      | copy `Pingrid.app` out of the image next to the current bundle; a |
//! |         |             | helper swaps the bundles after we exit and opens the new one     |
//! | Windows | `.exe`      | the NSIS installer, silent (`/S`), restarts the app itself (`/R`) |
//! | Linux   | `.AppImage` | replace the file `$APPIMAGE` points at, start it after we exit   |
//! | Android | `.apk`      | `PackageInstaller` session; Android asks the person              |
//!
//! Every step that can fail runs before the app exits: once it exits, the
//! new version is in place or the old one is untouched.

#![cfg_attr(any(target_os = "android", target_os = "ios"), allow(dead_code))]

use std::path::{Path, PathBuf};
#[cfg(not(any(target_os = "android", target_os = "ios")))]
use std::process::{Command, Stdio};
use tauri::AppHandle;
#[cfg(any(target_os = "macos", target_os = "linux"))]
use tauri::Manager;

/// Extension of the store's build for this system.
pub const EXT: &str = if cfg!(target_os = "macos") {
    "dmg"
} else if cfg!(target_os = "windows") {
    "exe"
} else if cfg!(target_os = "android") {
    "apk"
} else {
    "AppImage"
};

/// Why this copy cannot update itself; the person gets the store page instead.
/// The strings are i18n keys on the frontend (`update.manual.*`).
pub const MANUAL_LOCATION: &str = "location";
#[cfg_attr(target_os = "macos", allow(dead_code))]
pub const MANUAL_PACKAGE: &str = "package";
pub const MANUAL_ARCH: &str = "arch";

#[derive(Debug)]
pub enum StageError {
    /// Not something a retry fixes: send the person to the store page.
    Manual(&'static str),
    Failed(String),
}

impl From<std::io::Error> for StageError {
    fn from(e: std::io::Error) -> Self {
        StageError::Failed(e.to_string())
    }
}

/// A verified update, ready to replace `target`.
#[derive(Debug, Clone)]
pub struct Staged {
    /// What gets replaced: the .app bundle, the AppImage file. Unused on Windows and Android.
    pub target: PathBuf,
    /// The new version, already in place next to `target` (or the installer / APK).
    pub staged: PathBuf,
}

/// What `install` left to do.
pub enum After {
    /// The swap happens once this process is gone: exit now.
    Exit,
    /// Android: the system's install dialog is up; the app keeps running.
    #[cfg_attr(not(target_os = "android"), allow(dead_code))]
    Stay,
}

/* ------------------------------ preflight ------------------------------ */

/// Can this copy replace itself at all? Checked before downloading, so a
/// copy that cannot update does not spend one of the store's downloads.
pub fn preflight(app: &AppHandle) -> Result<(), &'static str> {
    let _ = app;
    #[cfg(target_os = "macos")]
    {
        let bundle = mac::current_bundle().ok_or(MANUAL_LOCATION)?;
        // Gatekeeper's randomized read-only copy. A copy started from the disk
        // image itself fails the write test below.
        if bundle.to_string_lossy().contains("/AppTranslocation/") {
            return Err(MANUAL_LOCATION);
        }
        let parent = bundle.parent().ok_or(MANUAL_LOCATION)?;
        if !dir_is_writable(parent) {
            return Err(MANUAL_LOCATION);
        }
    }
    #[cfg(target_os = "windows")]
    {
        // The store ships the NSIS installer, which leaves uninstall.exe next
        // to the app. An MSI install (Program Files) would get a second copy.
        let exe = std::env::current_exe().map_err(|_| MANUAL_LOCATION)?;
        let dir = exe.parent().ok_or(MANUAL_LOCATION)?;
        if !dir.join("uninstall.exe").is_file() {
            return Err(MANUAL_PACKAGE);
        }
    }
    #[cfg(target_os = "linux")]
    {
        // .deb and .rpm belong to the package manager; only an AppImage is ours to replace.
        let target = linux::appimage().ok_or(MANUAL_PACKAGE)?;
        let dir = target.parent().ok_or(MANUAL_LOCATION)?;
        if !dir_is_writable(dir) {
            return Err(MANUAL_LOCATION);
        }
    }
    Ok(())
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn dir_is_writable(dir: &Path) -> bool {
    let probe = dir.join(format!(".pingrid-write-test-{}", std::process::id()));
    match std::fs::create_dir(&probe) {
        Ok(()) => std::fs::remove_dir(&probe).is_ok(),
        Err(_) => false,
    }
}

/* -------------------------------- stage -------------------------------- */

/// Unpack and check the download; nothing running is touched yet.
pub fn stage(app: &AppHandle, file: &Path, version: &str) -> Result<Staged, StageError> {
    let _ = (app, version);
    #[cfg(target_os = "macos")]
    return mac::stage(app, file, version);
    #[cfg(target_os = "linux")]
    return linux::stage(file);
    #[cfg(any(target_os = "windows", target_os = "android"))]
    return Ok(Staged { target: file.to_path_buf(), staged: file.to_path_buf() });
    #[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows", target_os = "android")))]
    return Err(StageError::Manual(MANUAL_PACKAGE));
}

/* ------------------------------- install ------------------------------- */

pub fn install(app: &AppHandle, staged: &Staged) -> Result<After, String> {
    let _ = (app, staged);
    #[cfg(target_os = "macos")]
    return mac::install(app, staged).map(|()| After::Exit);
    #[cfg(target_os = "windows")]
    return windows::install(staged).map(|()| After::Exit);
    #[cfg(target_os = "linux")]
    return linux::install(app, staged).map(|()| After::Exit);
    #[cfg(target_os = "android")]
    return super::android::install_apk(app, &staged.staged).map(|()| After::Stay);
    #[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows", target_os = "android")))]
    return Err("updates are not supported on this system".into());
}

/// Leftovers of an update that was staged and never installed.
pub fn cleanup_staged(app: &AppHandle) {
    let _ = app;
    #[cfg(target_os = "macos")]
    if let Some(bundle) = mac::current_bundle() {
        let staged = mac::staged_path(&bundle);
        if staged.exists() {
            let _ = std::fs::remove_dir_all(&staged);
        }
    }
    #[cfg(target_os = "linux")]
    if let Some(target) = linux::appimage() {
        let _ = std::fs::remove_file(linux::staged_path(&target));
    }
}

/// Start `program` with `args` so that it outlives this process.
#[cfg(not(any(target_os = "android", target_os = "ios")))]
fn spawn_detached(cmd: &mut Command) -> std::io::Result<()> {
    cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const DETACHED_PROCESS: u32 = 0x0000_0008;
        const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
        cmd.creation_flags(DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP);
    }
    cmd.spawn().map(drop)
}

/// Waits for this process to exit, then runs the rest of the script.
/// `$1` is our pid; the script gives up after two minutes.
#[cfg(any(target_os = "macos", target_os = "linux"))]
const WAIT_FOR_EXIT: &str = r#"pid="$1"; shift
i=0
while kill -0 "$pid" 2>/dev/null; do
  i=$((i + 1))
  [ "$i" -gt 1200 ] && exit 1
  sleep 0.1
done
"#;

/* -------------------------------- macOS -------------------------------- */

#[cfg(target_os = "macos")]
mod mac {
    use super::*;

    /// …/Pingrid.app for …/Pingrid.app/Contents/MacOS/pingrid.
    pub fn current_bundle() -> Option<PathBuf> {
        let exe = std::env::current_exe().ok()?.canonicalize().ok()?;
        let bundle = exe.parent()?.parent()?.parent()?;
        (bundle.extension()? == "app").then(|| bundle.to_path_buf())
    }

    /// Hidden, next to the bundle: the final swap is a rename on one volume.
    pub fn staged_path(bundle: &Path) -> PathBuf {
        let stem = bundle.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "Pingrid".into());
        bundle.with_file_name(format!(".{stem}-update.app"))
    }

    fn run(cmd: &mut Command) -> Result<String, String> {
        let out = cmd.output().map_err(|e| e.to_string())?;
        if out.status.success() {
            Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
        } else {
            Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
        }
    }

    fn plist_value(plist: &Path, key: &str) -> Option<String> {
        run(Command::new("/usr/libexec/PlistBuddy").arg("-c").arg(format!("Print :{key}")).arg(plist)).ok()
    }

    /// Detaches the image when staging ends, whichever way it ends.
    struct Mounted(PathBuf);

    impl Drop for Mounted {
        fn drop(&mut self) {
            if run(Command::new("/usr/bin/hdiutil").arg("detach").arg(&self.0).arg("-quiet")).is_err() {
                let _ = run(Command::new("/usr/bin/hdiutil").arg("detach").arg(&self.0).arg("-force").arg("-quiet"));
            }
            let _ = std::fs::remove_dir(&self.0);
        }
    }

    pub fn stage(app: &AppHandle, dmg: &Path, version: &str) -> Result<Staged, StageError> {
        let bundle = current_bundle().ok_or(StageError::Manual(MANUAL_LOCATION))?;
        let mnt = dmg.with_file_name(format!("mnt-{}", std::process::id()));
        let _ = std::fs::remove_dir(&mnt);
        std::fs::create_dir_all(&mnt)?;
        run(Command::new("/usr/bin/hdiutil")
            .args(["attach", "-nobrowse", "-readonly", "-noautoopen", "-mountpoint"])
            .arg(&mnt)
            .arg(dmg))
        .map_err(|e| StageError::Failed(format!("hdiutil attach: {e}")))?;
        let mounted = Mounted(mnt);

        let new_app = std::fs::read_dir(&mounted.0)?
            .filter_map(Result::ok)
            .map(|e| e.path())
            .find(|p| p.extension().is_some_and(|x| x == "app") && !p.is_symlink() && p.is_dir())
            .ok_or_else(|| StageError::Failed("no .app in the disk image".into()))?;

        // The image must hold this app, at the version the store announced.
        let info = new_app.join("Contents/Info.plist");
        let id = plist_value(&info, "CFBundleIdentifier").unwrap_or_default();
        if id != app.config().identifier {
            return Err(StageError::Failed(format!("disk image holds {id:?}, not this app")));
        }
        let inside = plist_value(&info, "CFBundleShortVersionString").unwrap_or_default();
        if super::super::version::compare(&inside, version) != Some(std::cmp::Ordering::Equal) {
            return Err(StageError::Failed(format!("disk image holds version {inside:?}, store said {version}")));
        }
        let exe_name = plist_value(&info, "CFBundleExecutable").unwrap_or_default();
        let header = read_head(&new_app.join("Contents/MacOS").join(&exe_name))?;
        if !macho_has_arch(&header, own_cpu_type()) {
            return Err(StageError::Manual(MANUAL_ARCH));
        }

        let staged = staged_path(&bundle);
        if staged.exists() {
            std::fs::remove_dir_all(&staged)?;
        }
        // ditto keeps symlinks, permissions, extended attributes and the code signature.
        if let Err(e) = run(Command::new("/usr/bin/ditto").arg(&new_app).arg(&staged)) {
            let _ = std::fs::remove_dir_all(&staged);
            return Err(StageError::Failed(format!("ditto: {e}")));
        }
        drop(mounted);
        Ok(Staged { target: bundle, staged })
    }

    const SWAP: &str = r#"app="$1"; new="$2"
old="$app.old-$$"
if mv "$app" "$old"; then
  if mv "$new" "$app"; then
    rm -rf "$old"
  else
    mv "$old" "$app"
  fi
fi
# -n: start this copy even if another copy of Pingrid is running elsewhere.
open -n "$app"
"#;

    pub fn install(app: &AppHandle, staged: &Staged) -> Result<(), String> {
        if !staged.staged.is_dir() {
            return Err("staged update is gone".into());
        }
        let script = staged_script(app, "swap.sh", &format!("{WAIT_FOR_EXIT}{SWAP}"))?;
        spawn_detached(
            Command::new("/bin/sh")
                .arg(script)
                .arg(std::process::id().to_string())
                .arg(&staged.target)
                .arg(&staged.staged),
        )
        .map_err(|e| e.to_string())
    }
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn staged_script(app: &AppHandle, name: &str, body: &str) -> Result<PathBuf, String> {
    let dir = app.path().app_cache_dir().map_err(|e| e.to_string())?.join("updates");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let path = dir.join(name);
    std::fs::write(&path, body).map_err(|e| e.to_string())?;
    Ok(path)
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn read_head(path: &Path) -> std::io::Result<Vec<u8>> {
    use std::io::Read;
    let mut buf = Vec::with_capacity(4096);
    std::fs::File::open(path)?.take(4096).read_to_end(&mut buf)?;
    Ok(buf)
}

/* ------------------------------- Windows ------------------------------- */

#[cfg(target_os = "windows")]
mod windows {
    use super::*;

    pub fn install(staged: &Staged) -> Result<(), String> {
        // Tauri's NSIS template: /S silent, /UPDATE keeps shortcuts and
        // settings as they are, /R starts the app again when it is done.
        // It closes this process itself if we are still running.
        spawn_detached(Command::new(&staged.staged).args(["/S", "/UPDATE", "/R"])).map_err(|e| e.to_string())
    }
}

/* -------------------------------- Linux -------------------------------- */

#[cfg(target_os = "linux")]
mod linux {
    use super::*;

    /// The AppImage file we were started from (set by the AppImage runtime).
    pub fn appimage() -> Option<PathBuf> {
        let path = PathBuf::from(std::env::var_os("APPIMAGE")?);
        path.is_file().then_some(path)
    }

    pub fn staged_path(target: &Path) -> PathBuf {
        let name = target.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "Pingrid.AppImage".into());
        target.with_file_name(format!(".{name}.update"))
    }

    pub fn stage(file: &Path) -> Result<Staged, StageError> {
        use std::os::unix::fs::PermissionsExt;
        let target = appimage().ok_or(StageError::Manual(MANUAL_PACKAGE))?;
        // The store's AppImage is built for one architecture; a copy started on
        // another must not swap itself for a file it cannot run.
        if elf_machine(&read_head(file)?) != Some(own_elf_machine()) {
            return Err(StageError::Manual(MANUAL_ARCH));
        }
        // Copied next to the target first, so the final swap is a rename.
        let staged = staged_path(&target);
        std::fs::copy(file, &staged)?;
        std::fs::set_permissions(&staged, std::fs::Permissions::from_mode(0o755))?;
        Ok(Staged { target, staged })
    }

    const START: &str = "exec \"$1\"\n";

    pub fn install(app: &AppHandle, staged: &Staged) -> Result<(), String> {
        std::fs::rename(&staged.staged, &staged.target).map_err(|e| e.to_string())?;
        let script = staged_script(app, "restart.sh", &format!("{WAIT_FOR_EXIT}{START}"))?;
        let mut cmd = Command::new("/bin/sh");
        cmd.arg(script).arg(std::process::id().to_string()).arg(&staged.target);
        // Our AppImage's mount goes away with us; the new one sets up its own.
        let appdir = std::env::var("APPDIR").unwrap_or_default();
        for (key, value) in appimage_env_fixups(std::env::vars(), &appdir) {
            match value {
                Some(v) => cmd.env(key, v),
                None => cmd.env_remove(key),
            };
        }
        spawn_detached(&mut cmd).map_err(|e| e.to_string())
    }
}

/* ------------------------- checks on file headers ------------------------ */

// Header checks: each system uses one of them, the tests use all.

/// Mach-O CPU types (mach/machine.h).
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
const CPU_TYPE_X86_64: u32 = 0x0100_0007;
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
const CPU_TYPE_ARM64: u32 = 0x0100_000C;

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn own_cpu_type() -> u32 {
    if cfg!(target_arch = "aarch64") {
        CPU_TYPE_ARM64
    } else {
        CPU_TYPE_X86_64
    }
}

/// Does this Mach-O executable (thin or universal) contain code for `cpu`?
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub fn macho_has_arch(head: &[u8], cpu: u32) -> bool {
    let be = |at: usize| head.get(at..at + 4).map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]));
    let le = |at: usize| head.get(at..at + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
    match be(0) {
        // MH_MAGIC_64 / MH_MAGIC, stored little-endian on every Mac CPU.
        Some(0xCFFA_EDFE) | Some(0xCEFA_EDFE) => le(4) == Some(cpu),
        // FAT_MAGIC / FAT_MAGIC_64: big-endian list of architectures.
        Some(0xCAFE_BABE) | Some(0xCAFE_BABF) => {
            let entry = if be(0) == Some(0xCAFE_BABE) { 20 } else { 32 };
            let count = be(4).unwrap_or(0).min(16) as usize;
            (0..count).any(|i| be(8 + i * entry) == Some(cpu))
        }
        _ => false,
    }
}

/// ELF `e_machine` values.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
const EM_X86_64: u16 = 62;
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
const EM_AARCH64: u16 = 183;

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn own_elf_machine() -> u16 {
    if cfg!(target_arch = "aarch64") {
        EM_AARCH64
    } else {
        EM_X86_64
    }
}

/// The CPU an ELF file (an AppImage's runtime) is built for.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub fn elf_machine(head: &[u8]) -> Option<u16> {
    if head.get(..4)? != b"\x7fELF" {
        return None;
    }
    let bytes = [*head.get(18)?, *head.get(19)?];
    Some(match head.get(5)? {
        1 => u16::from_le_bytes(bytes),
        2 => u16::from_be_bytes(bytes),
        _ => return None,
    })
}

/// Environment for the AppImage we start after an update: variables the
/// AppImage runtime set for *this* mount are dropped, and path lists lose
/// the entries inside it. The new AppImage sets up its own.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub fn appimage_env_fixups(vars: impl IntoIterator<Item = (String, String)>, appdir: &str) -> Vec<(String, Option<String>)> {
    const OWN: [&str; 5] = ["APPDIR", "APPIMAGE", "OWD", "ARGV0", "APPIMAGE_UUID"];
    let mut out = Vec::new();
    for (key, value) in vars {
        if OWN.contains(&key.as_str()) {
            out.push((key, None));
            continue;
        }
        if appdir.is_empty() || !value.contains(appdir) {
            continue;
        }
        let kept: Vec<&str> = value.split(':').filter(|p| !p.is_empty() && !p.starts_with(appdir)).collect();
        out.push((key, if kept.is_empty() { None } else { Some(kept.join(":")) }));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn thin(cpu: u32) -> Vec<u8> {
        let mut h = vec![0xCF, 0xFA, 0xED, 0xFE];
        h.extend_from_slice(&cpu.to_le_bytes());
        h.extend_from_slice(&[0; 24]);
        h
    }

    fn fat(cpus: &[u32]) -> Vec<u8> {
        let mut h = 0xCAFE_BABEu32.to_be_bytes().to_vec();
        h.extend_from_slice(&(cpus.len() as u32).to_be_bytes());
        for cpu in cpus {
            h.extend_from_slice(&cpu.to_be_bytes());
            h.extend_from_slice(&[0; 16]);
        }
        h
    }

    #[test]
    fn mach_o_architecture_is_read_from_thin_and_universal_binaries() {
        assert!(macho_has_arch(&thin(CPU_TYPE_ARM64), CPU_TYPE_ARM64));
        assert!(!macho_has_arch(&thin(CPU_TYPE_ARM64), CPU_TYPE_X86_64));
        assert!(macho_has_arch(&fat(&[CPU_TYPE_X86_64, CPU_TYPE_ARM64]), CPU_TYPE_ARM64));
        assert!(macho_has_arch(&fat(&[CPU_TYPE_X86_64, CPU_TYPE_ARM64]), CPU_TYPE_X86_64));
        assert!(!macho_has_arch(&fat(&[CPU_TYPE_X86_64]), CPU_TYPE_ARM64));
        assert!(!macho_has_arch(b"#!/bin/sh\n", CPU_TYPE_ARM64));
        assert!(!macho_has_arch(&[], CPU_TYPE_ARM64));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn the_running_test_binary_matches_its_own_architecture() {
        let head = read_head(&std::env::current_exe().unwrap()).unwrap();
        assert!(macho_has_arch(&head, own_cpu_type()));
    }

    #[test]
    fn elf_machine_is_read_from_the_header() {
        let mut x86 = b"\x7fELF\x02\x01\x01".to_vec();
        x86.resize(20, 0);
        x86[18] = 62;
        assert_eq!(elf_machine(&x86), Some(EM_X86_64));
        let mut arm = x86.clone();
        arm[18] = 183;
        assert_eq!(elf_machine(&arm), Some(EM_AARCH64));
        assert_eq!(elf_machine(b"\x7fELF"), None);
        assert_eq!(elf_machine(b"MZ\x90\x00 not an elf at all"), None);
    }

    #[test]
    fn the_new_appimage_does_not_inherit_the_old_mount() {
        let appdir = "/tmp/.mount_PingriAbc123";
        let vars = [
            ("APPDIR", appdir.to_string()),
            ("APPIMAGE", "/home/me/Apps/Pingrid.AppImage".into()),
            ("OWD", "/home/me".into()),
            ("PATH", "/usr/local/bin:/usr/bin".into()),
            ("LD_LIBRARY_PATH", format!("{appdir}/usr/lib:/opt/lib")),
            ("XDG_DATA_DIRS", format!("{appdir}/usr/share:/usr/local/share:/usr/share")),
            ("GDK_PIXBUF_MODULE_FILE", format!("{appdir}/usr/lib/gdk-pixbuf/loaders.cache")),
            ("HOME", "/home/me".into()),
        ]
        .map(|(k, v)| (k.to_string(), v));
        let mut fix = appimage_env_fixups(vars, appdir);
        fix.sort();
        assert_eq!(
            fix,
            vec![
                ("APPDIR".into(), None),
                ("APPIMAGE".into(), None),
                ("GDK_PIXBUF_MODULE_FILE".into(), None),
                ("LD_LIBRARY_PATH".into(), Some("/opt/lib".into())),
                ("OWD".into(), None),
                ("XDG_DATA_DIRS".into(), Some("/usr/local/share:/usr/share".into())),
            ]
        );
    }

    #[test]
    fn without_a_mount_nothing_but_the_runtime_variables_changes() {
        let fix = appimage_env_fixups([("PATH".to_string(), "/usr/bin".to_string())], "");
        assert!(fix.is_empty());
    }
}
