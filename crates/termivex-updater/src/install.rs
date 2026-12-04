//! Cross-platform archive extraction, atomic self-replacement, and relaunch
//! for Termivex 1-click updates.

use crate::UpdaterError;
use flate2::read::GzDecoder;
use std::fs::{self, File};
use std::io;
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};
use tar::Archive;
use zip::ZipArchive;

/// Describes whether the current installation can replace itself in-place.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InstallCapability {
    /// Current executable (or macOS `.app` bundle) is writable by the user.
    SelfReplaceable,
    /// Installed in a read-only / system-managed path (e.g. `/usr/bin/termivex` via pacman).
    PackageManaged { manager_hint: Option<String> },
}

/// Outcome of an install attempt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InstallOutcome {
    /// Binary or app bundle was replaced and the new process has been spawned.
    /// Caller should now exit the current process cleanly.
    ReplacedAndRelaunched { executable: PathBuf },
    /// Archive was downloaded & verified, but cannot be self-replaced (read-only path or unsupported installer).
    ManualInstallRequired {
        archive_path: PathBuf,
        command_hint: Option<String>,
    },
}

/// Detect whether the currently running Termivex binary can self-replace in-place.
pub fn detect_install_capability() -> InstallCapability {
    let Ok(exe) = resolved_current_exe() else {
        return InstallCapability::PackageManaged { manager_hint: None };
    };

    let target_dir = if let Some(bundle) = enclosing_macos_app_bundle(&exe) {
        bundle.parent().map(Path::to_path_buf)
    } else {
        exe.parent().map(Path::to_path_buf)
    };

    if let Some(dir) = target_dir
        && is_dir_writable(&dir)
    {
        return InstallCapability::SelfReplaceable;
    }

    let manager_hint = if cfg!(target_os = "linux") && Path::new("/etc/arch-release").exists() {
        Some("pacman".to_string())
    } else {
        None
    };

    InstallCapability::PackageManaged { manager_hint }
}

/// True when the 1-click "Update & Restart" flow can finish without manual steps:
/// either the binary is user-writable, or (Linux) a system-managed install can be
/// elevated through `pkexec`, which shows the desktop Polkit password dialog.
pub fn can_one_click_install() -> bool {
    match detect_install_capability() {
        InstallCapability::SelfReplaceable => true,
        InstallCapability::PackageManaged { .. } => {
            cfg!(target_os = "linux") && find_executable_in_path("pkexec").is_some()
        }
    }
}

/// Best-effort cleanup of leftover `.old` / staging files from a previous self-update.
/// Safe to invoke on every app startup.
pub fn cleanup_stale_update_files() {
    let Ok(exe) = resolved_current_exe() else {
        return;
    };

    // Remove `<exe>.old` (used on Windows where running binaries are renamed before replacement)
    let old_exe = append_suffix(&exe, ".old");
    if old_exe.exists() {
        let _ = fs::remove_file(&old_exe);
    }

    // Remove `<Termivex.app>.old` backup bundle on macOS if any remained
    if let Some(bundle) = enclosing_macos_app_bundle(&exe) {
        let old_bundle = append_suffix(&bundle, ".old");
        if old_bundle.exists() {
            let _ = fs::remove_dir_all(&old_bundle);
        }
    }
}

/// Install a verified update archive over the currently running binary (or `.app` bundle)
/// and spawn the new version detached.
///
/// On Arch Linux / Omarchy (`.pkg.tar.zst`) and read-only Linux paths (`/usr/bin/termivex`),
/// invokes `pkexec` so the desktop Polkit dialog prompts for the password, installs the update,
/// and automatically relaunches Termivex without needing manual copy-paste commands.
pub fn install_and_relaunch(archive_path: &Path) -> Result<InstallOutcome, UpdaterError> {
    let exe = resolved_current_exe()?;
    let lower_name = archive_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("")
        .to_lowercase();

    // Arch Linux / Omarchy `.pkg.tar.zst`: 1-click privileged install via `pkexec pacman -U --noconfirm` + auto-relaunch
    if cfg!(target_os = "linux") && lower_name.ends_with(".pkg.tar.zst") {
        if find_executable_in_path("pkexec").is_some()
            && find_executable_in_path("pacman").is_some()
        {
            install_arch_pkg_via_pkexec(archive_path)?;
            let relaunch_exe = if Path::new("/usr/bin/termivex").exists() {
                PathBuf::from("/usr/bin/termivex")
            } else {
                exe.clone()
            };
            spawn_relaunch_binary(&relaunch_exe)?;
            return Ok(InstallOutcome::ReplacedAndRelaunched {
                executable: relaunch_exe,
            });
        }
        let hint = build_manual_command_hint(archive_path, Some("pacman"));
        return Ok(InstallOutcome::ManualInstallRequired {
            archive_path: archive_path.to_path_buf(),
            command_hint: hint,
        });
    }

    let cap = detect_install_capability();
    if let InstallCapability::PackageManaged { manager_hint } = cap {
        // Read-only Linux binary path (e.g. `/usr/bin/termivex` or `/usr/local/bin/termivex`) with `.tar.gz`:
        // elevate via `pkexec install -m 0755` so 1-click update still works with native password dialog.
        if cfg!(target_os = "linux")
            && (lower_name.ends_with(".tar.gz") || lower_name.ends_with(".tgz"))
            && find_executable_in_path("pkexec").is_some()
        {
            install_linux_tarball_via_pkexec(archive_path, &exe)?;
            spawn_relaunch_binary(&exe)?;
            return Ok(InstallOutcome::ReplacedAndRelaunched { executable: exe });
        }

        let command_hint = build_manual_command_hint(archive_path, manager_hint.as_deref());
        return Ok(InstallOutcome::ManualInstallRequired {
            archive_path: archive_path.to_path_buf(),
            command_hint,
        });
    }

    // `.dmg` cannot be atomically self-replaced without mounting.
    if lower_name.ends_with(".dmg") {
        let hint = build_manual_command_hint(archive_path, None);
        return Ok(InstallOutcome::ManualInstallRequired {
            archive_path: archive_path.to_path_buf(),
            command_hint: hint,
        });
    }

    // Windows NSIS installer: run silent in-place update + relaunch (`/S /RELAUNCH /D=<install_dir>`)
    if cfg!(target_os = "windows") && lower_name.ends_with(".exe") {
        let install_dir = exe
            .parent()
            .ok_or_else(|| UpdaterError::Install("Cannot determine install directory".into()))?;
        spawn_windows_nsis_update(archive_path, install_dir)?;
        return Ok(InstallOutcome::ReplacedAndRelaunched { executable: exe });
    }

    // macOS `.app` bundle update from `.tar.gz`
    if cfg!(target_os = "macos")
        && let Some(bundle_path) = enclosing_macos_app_bundle(&exe)
        && (lower_name.ends_with(".tar.gz") || lower_name.ends_with(".tgz"))
    {
        replace_macos_app_bundle(archive_path, &bundle_path)?;
        spawn_relaunch_macos_bundle(&bundle_path)?;
        return Ok(InstallOutcome::ReplacedAndRelaunched {
            executable: bundle_path,
        });
    }

    // Standard binary self-replace (Linux `.tar.gz`, Windows `.zip`, standalone macOS binary)
    replace_binary_from_archive(archive_path, &exe)?;
    spawn_relaunch_binary(&exe)?;
    Ok(InstallOutcome::ReplacedAndRelaunched { executable: exe })
}

/// Build the exact `pkexec pacman -U --noconfirm <archive>` argv for Arch Linux / Omarchy 1-click updates.
pub fn build_arch_pkexec_args(archive_path: &Path) -> Vec<String> {
    vec![
        "pacman".to_string(),
        "-U".to_string(),
        "--noconfirm".to_string(),
        archive_path.to_string_lossy().to_string(),
    ]
}

fn find_executable_in_path(name: &str) -> Option<PathBuf> {
    if let Some(path_var) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path_var) {
            let cand = dir.join(name);
            if cand.is_file() {
                return Some(cand);
            }
        }
    }
    let fallback = PathBuf::from("/usr/bin").join(name);
    if fallback.is_file() {
        Some(fallback)
    } else {
        None
    }
}

fn install_arch_pkg_via_pkexec(archive_path: &Path) -> Result<(), UpdaterError> {
    let pkexec = find_executable_in_path("pkexec")
        .ok_or_else(|| UpdaterError::Install("pkexec not found on system".into()))?;
    let args = build_arch_pkexec_args(archive_path);
    let output = Command::new(&pkexec)
        .args(&args)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| UpdaterError::Install(format!("Failed to launch pkexec: {e}")))?;

    if output.status.success() {
        return Ok(());
    }
    let code = output.status.code().unwrap_or(-1);
    if code == 126 || code == 127 {
        return Err(UpdaterError::Install(
            "Authentication cancelled in system password dialog.".into(),
        ));
    }
    let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
    let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
    let detail = if !stderr.is_empty() { stderr } else { stdout };
    Err(UpdaterError::Install(format!(
        "pacman update failed (exit {code}): {detail}"
    )))
}

fn install_linux_tarball_via_pkexec(
    archive_path: &Path,
    target_exe: &Path,
) -> Result<(), UpdaterError> {
    let pkexec = find_executable_in_path("pkexec")
        .ok_or_else(|| UpdaterError::Install("pkexec not found on system".into()))?;
    let staged = std::env::temp_dir().join(format!("termivex-update-{}.bin", std::process::id()));
    let _ = fs::remove_file(&staged);
    extract_binary_from_tar_gz(archive_path, &staged)?;
    set_executable_permissions(&staged)?;

    let output = Command::new(&pkexec)
        .args(["install", "-m", "0755"])
        .arg(&staged)
        .arg(target_exe)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| {
            let _ = fs::remove_file(&staged);
            UpdaterError::Install(format!("Failed to launch pkexec: {e}"))
        })?;
    let _ = fs::remove_file(&staged);

    if output.status.success() {
        return Ok(());
    }
    let code = output.status.code().unwrap_or(-1);
    if code == 126 || code == 127 {
        return Err(UpdaterError::Install(
            "Authentication cancelled in system password dialog.".into(),
        ));
    }
    let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
    Err(UpdaterError::Install(format!(
        "Privileged install failed (exit {code}): {stderr}"
    )))
}

/// Extract the `termivex` binary from `archive_path` (`.tar.gz` or `.zip`) and atomically
/// replace `target_exe`. Split out as a pure helper so it can be thoroughly unit-tested.
pub fn replace_binary_from_archive(
    archive_path: &Path,
    target_exe: &Path,
) -> Result<(), UpdaterError> {
    let exe_dir = target_exe
        .parent()
        .ok_or_else(|| UpdaterError::Install("Cannot determine executable directory".into()))?;

    let pid = std::process::id();
    let staged_bin = exe_dir.join(format!(".termivex-update-{pid}.new"));
    let _ = fs::remove_file(&staged_bin);

    let lower_name = archive_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("")
        .to_lowercase();

    let extract_result = if lower_name.ends_with(".tar.gz") || lower_name.ends_with(".tgz") {
        extract_binary_from_tar_gz(archive_path, &staged_bin)
    } else if lower_name.ends_with(".zip") {
        extract_binary_from_zip(archive_path, &staged_bin)
    } else {
        Err(UpdaterError::Install(format!(
            "Unsupported update archive format: {}",
            archive_path.display()
        )))
    };

    if let Err(err) = extract_result {
        let _ = fs::remove_file(&staged_bin);
        return Err(err);
    }

    set_executable_permissions(&staged_bin)?;

    if let Err(err) = atomic_swap_binary(&staged_bin, target_exe) {
        let _ = fs::remove_file(&staged_bin);
        return Err(err);
    }

    Ok(())
}

fn extract_binary_from_tar_gz(archive_path: &Path, out_path: &Path) -> Result<(), UpdaterError> {
    let file = File::open(archive_path)?;
    let gz = GzDecoder::new(file);
    let mut archive = Archive::new(gz);

    let target_names: &[&str] = if cfg!(target_os = "windows") {
        &["termivex.exe", "termivex"]
    } else {
        &["termivex"]
    };

    for entry in archive.entries()? {
        let mut entry = entry?;
        if !entry.header().entry_type().is_file() {
            continue;
        }
        let path = entry.path()?;
        if !is_safe_archive_path(&path) {
            continue;
        }
        let fname = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
        if target_names.iter().any(|t| fname.eq_ignore_ascii_case(t)) {
            let mut out = File::create(out_path)?;
            io::copy(&mut entry, &mut out)?;
            out.sync_all()?;
            return Ok(());
        }
    }

    Err(UpdaterError::Install(
        "Could not find termivex executable inside update tarball".into(),
    ))
}

fn extract_binary_from_zip(archive_path: &Path, out_path: &Path) -> Result<(), UpdaterError> {
    let file = File::open(archive_path)?;
    let mut archive = ZipArchive::new(file)
        .map_err(|e| UpdaterError::Install(format!("Invalid zip archive: {e}")))?;

    let target_names: &[&str] = if cfg!(target_os = "windows") {
        &["termivex.exe"]
    } else {
        &["termivex", "termivex.exe"]
    };

    for i in 0..archive.len() {
        let mut entry = archive
            .by_index(i)
            .map_err(|e| UpdaterError::Install(format!("Failed to read zip entry: {e}")))?;
        if !entry.is_file() {
            continue;
        }
        let Some(enclosed) = entry.enclosed_name() else {
            continue;
        };
        let fname = enclosed.file_name().and_then(|n| n.to_str()).unwrap_or("");
        if target_names.iter().any(|t| fname.eq_ignore_ascii_case(t)) {
            let mut out = File::create(out_path)?;
            io::copy(&mut entry, &mut out)?;
            out.sync_all()?;
            return Ok(());
        }
    }

    Err(UpdaterError::Install(
        "Could not find termivex executable inside update zip".into(),
    ))
}

fn replace_macos_app_bundle(archive_path: &Path, target_bundle: &Path) -> Result<(), UpdaterError> {
    let parent = target_bundle
        .parent()
        .ok_or_else(|| UpdaterError::Install("Cannot determine .app parent directory".into()))?;
    let pid = std::process::id();
    let stage_root = parent.join(format!(".termivex-stage-{pid}"));
    let _ = fs::remove_dir_all(&stage_root);
    fs::create_dir_all(&stage_root)?;

    let extract_res = (|| -> Result<PathBuf, UpdaterError> {
        let file = File::open(archive_path)?;
        let gz = GzDecoder::new(file);
        let mut archive = Archive::new(gz);
        for entry in archive.entries()? {
            let mut entry = entry?;
            let rel = entry.path()?.into_owned();
            if !is_safe_archive_path(&rel) {
                continue;
            }
            let dest = stage_root.join(&rel);
            if let Some(p) = dest.parent() {
                fs::create_dir_all(p)?;
            }
            entry.unpack(&dest)?;
        }
        let staged_app = stage_root.join("Termivex.app");
        if !staged_app.is_dir() {
            return Err(UpdaterError::Install(
                "Termivex.app not found inside macOS update tarball".into(),
            ));
        }
        Ok(staged_app)
    })();

    let staged_app = match extract_res {
        Ok(app) => app,
        Err(e) => {
            let _ = fs::remove_dir_all(&stage_root);
            return Err(e);
        }
    };

    // Best-effort clear quarantine attribute on staged app
    let _ = Command::new("xattr")
        .args(["-cr"])
        .arg(&staged_app)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();

    let backup_bundle = append_suffix(target_bundle, ".old");
    if backup_bundle.exists() {
        let _ = fs::remove_dir_all(&backup_bundle);
    }

    // Move existing bundle aside, move new bundle in, clean up backup
    fs::rename(target_bundle, &backup_bundle)?;
    if let Err(err) = fs::rename(&staged_app, target_bundle) {
        let _ = fs::rename(&backup_bundle, target_bundle);
        let _ = fs::remove_dir_all(&stage_root);
        return Err(UpdaterError::Io(err));
    }

    let _ = fs::remove_dir_all(&backup_bundle);
    let _ = fs::remove_dir_all(&stage_root);
    Ok(())
}

/// Atomically swap `staged_bin` over `target_exe`.
///
/// - On Unix (Linux / macOS): `fs::rename` atomically unlinks the old directory entry while the
///   running process keeps its open inode until exit.
/// - On Windows: a running `.exe` cannot be overwritten directly, but it CAN be renamed in the
///   same directory. We rename `target_exe -> target_exe.old`, then `staged_bin -> target_exe`.
fn atomic_swap_binary(staged_bin: &Path, target_exe: &Path) -> Result<(), UpdaterError> {
    if cfg!(target_os = "windows") {
        let backup = append_suffix(target_exe, ".old");
        if backup.exists() {
            let _ = fs::remove_file(&backup);
        }
        if target_exe.exists() {
            fs::rename(target_exe, &backup)?;
        }
        if let Err(err) = fs::rename(staged_bin, target_exe) {
            if backup.exists() {
                let _ = fs::rename(&backup, target_exe);
            }
            return Err(UpdaterError::Io(err));
        }
        Ok(())
    } else {
        fs::rename(staged_bin, target_exe)?;
        Ok(())
    }
}

fn spawn_relaunch_binary(executable: &Path) -> Result<(), UpdaterError> {
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        // Detach into its own process group and wait 350ms so the old Termivex instance
        // cleanly exits & releases its single-instance IPC socket before the new version opens.
        let mut cmd = Command::new("/bin/sh");
        cmd.args(["-c", "sleep 0.35; exec \"$1\"", "_"])
            .arg(executable)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .process_group(0);
        cmd.spawn()
            .map_err(|e| UpdaterError::Install(format!("Failed to relaunch Termivex: {e}")))?;
        Ok(())
    }
    #[cfg(not(unix))]
    {
        let mut cmd = Command::new(executable);
        cmd.stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        cmd.spawn()
            .map_err(|e| UpdaterError::Install(format!("Failed to relaunch Termivex: {e}")))?;
        Ok(())
    }
}

/// Launch the NSIS installer silently to update the current install directory and relaunch Termivex.
/// Note: NSIS requires `/D=<dir>` to be the final argument and unquoted even when paths contain spaces.
fn spawn_windows_nsis_update(installer: &Path, install_dir: &Path) -> Result<(), UpdaterError> {
    let mut cmd = Command::new(installer);
    cmd.arg("/S").arg("/RELAUNCH");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.raw_arg(format!("/D={}", install_dir.display()));
    }
    #[cfg(not(windows))]
    {
        cmd.arg(format!("/D={}", install_dir.display()));
    }
    cmd.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    cmd.spawn()
        .map_err(|e| UpdaterError::Install(format!("Failed to launch NSIS updater: {e}")))?;
    Ok(())
}

fn spawn_relaunch_macos_bundle(bundle_path: &Path) -> Result<(), UpdaterError> {
    let status = Command::new("open")
        .arg("-n")
        .arg(bundle_path)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
    if status.is_err() {
        let bin = bundle_path.join("Contents/MacOS/termivex");
        spawn_relaunch_binary(&bin)?;
    }
    Ok(())
}

fn set_executable_permissions(path: &Path) -> Result<(), UpdaterError> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut perms = fs::metadata(path)?.permissions();
        perms.set_mode(0o755);
        fs::set_permissions(path, perms)?;
    }
    #[cfg(not(unix))]
    {
        let _ = path;
    }
    Ok(())
}

fn resolved_current_exe() -> Result<PathBuf, UpdaterError> {
    let exe = std::env::current_exe()?;
    Ok(fs::canonicalize(&exe).unwrap_or(exe))
}

fn enclosing_macos_app_bundle(exe: &Path) -> Option<PathBuf> {
    // Expect: .../Termivex.app/Contents/MacOS/termivex
    let macos_dir = exe.parent()?;
    if macos_dir.file_name()?.to_str()? != "MacOS" {
        return None;
    }
    let contents_dir = macos_dir.parent()?;
    if contents_dir.file_name()?.to_str()? != "Contents" {
        return None;
    }
    let bundle_dir = contents_dir.parent()?;
    let name = bundle_dir.file_name()?.to_str()?;
    if name.ends_with(".app") {
        Some(bundle_dir.to_path_buf())
    } else {
        None
    }
}

fn is_dir_writable(dir: &Path) -> bool {
    let probe = dir.join(format!(".termivex-write-probe-{}", std::process::id()));
    match File::create(&probe) {
        Ok(_) => {
            let _ = fs::remove_file(&probe);
            true
        }
        Err(_) => false,
    }
}

fn is_safe_archive_path(path: &Path) -> bool {
    !path.is_absolute()
        && !path.components().any(|c| {
            matches!(
                c,
                Component::ParentDir | Component::RootDir | Component::Prefix(_)
            )
        })
}

fn append_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut os = path.as_os_str().to_os_string();
    os.push(suffix);
    PathBuf::from(os)
}

fn build_manual_command_hint(archive_path: &Path, manager_hint: Option<&str>) -> Option<String> {
    let name = archive_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("")
        .to_lowercase();
    if name.ends_with(".pkg.tar.zst") || manager_hint == Some("pacman") && name.ends_with(".zst") {
        return Some(format!("sudo pacman -U \"{}\"", archive_path.display()));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::Compression;
    use flate2::write::GzEncoder;
    use std::io::Write;
    use tar::Builder;
    use zip::write::SimpleFileOptions;

    #[test]
    fn detects_enclosing_macos_bundle() {
        let p = Path::new("/Applications/Termivex.app/Contents/MacOS/termivex");
        assert_eq!(
            enclosing_macos_app_bundle(p),
            Some(PathBuf::from("/Applications/Termivex.app"))
        );
        assert_eq!(
            enclosing_macos_app_bundle(Path::new("/usr/local/bin/termivex")),
            None
        );
    }

    #[test]
    fn builds_arch_pkexec_pacman_update_args() {
        let args = build_arch_pkexec_args(Path::new("/tmp/termivex-0.4.0-1-x86_64.pkg.tar.zst"));
        assert_eq!(
            args,
            vec![
                "pacman",
                "-U",
                "--noconfirm",
                "/tmp/termivex-0.4.0-1-x86_64.pkg.tar.zst"
            ]
        );
    }

    #[test]
    fn rejects_path_traversal_entries() {
        assert!(!is_safe_archive_path(Path::new("../evil")));
        assert!(!is_safe_archive_path(Path::new("/etc/passwd")));
        assert!(is_safe_archive_path(Path::new(
            "termivex-0.3.1-linux-x86_64/termivex"
        )));
    }

    #[test]
    fn replaces_binary_from_tar_gz() {
        let dir = std::env::temp_dir().join(format!("termivex-upd-tar-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        let target_exe = dir.join("termivex");
        fs::write(&target_exe, b"old-binary-v0.3.0").unwrap();

        let archive_path = dir.join("termivex-0.3.1-linux-x86_64.tar.gz");
        {
            let f = File::create(&archive_path).unwrap();
            let enc = GzEncoder::new(f, Compression::default());
            let mut tar = Builder::new(enc);
            let data = b"new-binary-v0.3.1";
            let mut header = tar::Header::new_gnu();
            header.set_size(data.len() as u64);
            header.set_mode(0o755);
            header.set_cksum();
            tar.append_data(
                &mut header,
                "termivex-0.3.1-linux-x86_64/termivex",
                &data[..],
            )
            .unwrap();
            tar.finish().unwrap();
        }

        replace_binary_from_archive(&archive_path, &target_exe).unwrap();
        assert_eq!(fs::read(&target_exe).unwrap(), b"new-binary-v0.3.1");

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn replaces_binary_from_zip() {
        let dir = std::env::temp_dir().join(format!("termivex-upd-zip-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        let target_exe = dir.join("termivex");
        fs::write(&target_exe, b"old-zip-bin").unwrap();

        let archive_path = dir.join("termivex-0.3.1-windows-x86_64.zip");
        {
            let f = File::create(&archive_path).unwrap();
            let mut zip = zip::ZipWriter::new(f);
            zip.start_file("termivex.exe", SimpleFileOptions::default())
                .unwrap();
            zip.write_all(b"new-zip-bin-v0.3.1").unwrap();
            zip.finish().unwrap();
        }

        replace_binary_from_archive(&archive_path, &target_exe).unwrap();
        assert_eq!(fs::read(&target_exe).unwrap(), b"new-zip-bin-v0.3.1");

        let _ = fs::remove_dir_all(&dir);
    }
}
