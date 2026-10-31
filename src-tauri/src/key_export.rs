//! Export / back up Keychain keys as standard OpenSSH files (`name` + `name.pub`), so the
//! user can log in from outside Terminux and never get locked out of key-only servers.

use crate::crypto::export_private_key;
pub use crate::crypto::ExportedKey;
use crate::db::VaultDb;
#[cfg(windows)]
use crate::error::AppError;
use crate::error::AppResult;
use chrono::Local;
use std::collections::HashSet;
use std::path::{Path, PathBuf};

/// A file name for a key label: keeps letters, digits, `-`, `_`, `.`; everything else -> `_`.
pub fn key_file_name(label: &str) -> String {
    let cleaned: String = label
        .trim()
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.') {
                c
            } else {
                '_'
            }
        })
        .collect();
    if cleaned.trim_matches(['_', '.']).is_empty() {
        "key".to_string()
    } else {
        cleaned
    }
}

/// Limit `path` to the current user. Private keys must not inherit a shared folder's ACL
/// (e.g. `D:\backup` readable by all local users): that leaks the key, and Windows OpenSSH
/// rejects such files as "UNPROTECTED PRIVATE KEY FILE".
pub fn restrict_to_current_user(path: &Path, is_dir: bool) -> AppResult<()> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let user = std::env::var("USERNAME")
            .map_err(|_| AppError::Crypto("Could not determine the current Windows user".into()))?;
        let grant = if is_dir {
            format!("{user}:(OI)(CI)F")
        } else {
            format!("{user}:F")
        };
        let out = std::process::Command::new("icacls")
            .arg(path)
            .args(["/inheritance:r", "/grant:r", &grant])
            .creation_flags(0x08000000) // CREATE_NO_WINDOW
            .output()?;
        if !out.status.success() {
            return Err(AppError::Crypto(format!(
                "Could not restrict access to '{}': {}",
                path.display(),
                String::from_utf8_lossy(&out.stdout).trim()
            )));
        }
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = if is_dir { 0o700 } else { 0o600 };
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode))?;
    }
    Ok(())
}

/// Writes the private key to `private_path` (readable by the current user only) and the
/// public key next to it as `<name>.pub`.
pub fn write_key_files(private_path: &Path, exported: &ExportedKey) -> AppResult<PathBuf> {
    let mut public_name = private_path.as_os_str().to_owned();
    public_name.push(".pub");
    let public_path = PathBuf::from(public_name);
    std::fs::write(private_path, &exported.private_key)?;
    if let Err(e) = restrict_to_current_user(private_path, false) {
        // Never leave a private key behind with open permissions
        let _ = std::fs::remove_file(private_path);
        return Err(e);
    }
    std::fs::write(
        &public_path,
        format!("{}\n", exported.public_key.trim_end()),
    )?;
    Ok(public_path)
}

/// Export one Keychain key to `private_path` (+ `.pub`). Returns the public key path.
pub fn export_key_to(
    db: &VaultDb,
    key_id: &str,
    private_path: &Path,
    passphrase: Option<&str>,
) -> AppResult<PathBuf> {
    let stored = db.get_decrypted_ssh_key(key_id)?;
    let exported = export_private_key(
        &stored.private_key_pem,
        stored.passphrase.as_deref(),
        passphrase,
    )?;
    write_key_files(private_path, &exported)
}

/// Write every Keychain key into a new `terminux-keys-<timestamp>` folder inside `dir`
/// (never overwriting an earlier backup). Returns the folder and how many keys it holds.
pub fn backup_all_keys(
    db: &VaultDb,
    dir: &Path,
    passphrase: Option<&str>,
) -> AppResult<(PathBuf, usize)> {
    let stamp = Local::now().format("%Y%m%d-%H%M%S");
    let mut folder = dir.join(format!("terminux-keys-{stamp}"));
    let mut n = 2;
    while folder.exists() {
        folder = dir.join(format!("terminux-keys-{stamp}-{n}"));
        n += 1;
    }
    std::fs::create_dir_all(&folder)?;
    restrict_to_current_user(&folder, true)?;

    let keys = db.list_ssh_keys()?;
    let mut used: HashSet<String> = HashSet::new();
    for key in &keys {
        let base = key_file_name(&key.label);
        let mut name = base.clone();
        let mut i = 2;
        while !used.insert(name.to_lowercase()) {
            name = format!("{base}-{i}");
            i += 1;
        }
        export_key_to(db, &key.id, &folder.join(&name), passphrase)?;
    }
    Ok((folder, keys.len()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::VaultDb;
    use uuid::Uuid;

    fn temp_dir() -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("terminux-keys-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// The exported files must open in real OpenSSH, with and without a passphrase —
    /// including Windows' own OpenSSH, which rejects private keys other users can read.
    /// The folder is deliberately shared with BUILTIN\Users, like many non-system drives.
    #[test]
    #[ignore = "needs ssh-keygen on PATH"]
    fn exported_keys_open_in_openssh() {
        let dir = temp_dir();
        #[cfg(windows)]
        std::process::Command::new("icacls")
            .arg(&dir)
            .args(["/grant", "*S-1-5-32-545:(OI)(CI)R"])
            .output()
            .unwrap();
        let mut tools = vec!["ssh-keygen".to_string()];
        let windows_openssh = r"C:\Windows\System32\OpenSSH\ssh-keygen.exe";
        if std::path::Path::new(windows_openssh).exists() {
            tools.push(windows_openssh.to_string());
        }
        let pair = crate::crypto::generate_ssh_keypair("ed25519", "adam@terminux").unwrap();
        for (name, pass) in [("plain", None), ("protected", Some("s3cret pass"))] {
            let exported = export_private_key(&pair.private_key_pem, None, pass).unwrap();
            let path = dir.join(name);
            write_key_files(&path, &exported).unwrap();
            for tool in &tools {
                let out = std::process::Command::new(tool)
                    .args(["-y", "-P", pass.unwrap_or(""), "-f"])
                    .arg(&path)
                    .output()
                    .expect("run ssh-keygen");
                let derived = String::from_utf8_lossy(&out.stdout);
                assert!(
                    out.status.success(),
                    "{tool} / {name}: {}",
                    String::from_utf8_lossy(&out.stderr)
                );
                assert_eq!(
                    derived.split_whitespace().nth(1),
                    pair.public_key.split_whitespace().nth(1),
                    "{tool} / {name}: derives the same public key"
                );
            }
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    /// Security review: a private key saved into a folder that other users can read
    /// (e.g. D:\backup) must still end up readable by the current user only — otherwise
    /// it leaks, and Windows OpenSSH refuses it as "UNPROTECTED PRIVATE KEY FILE".
    #[cfg(windows)]
    #[test]
    fn private_key_files_are_private_even_in_shared_folders() {
        let dir = temp_dir();
        // Make the folder readable by every local user, like many non-system drives
        let granted = std::process::Command::new("icacls")
            .arg(&dir)
            .args(["/grant", "*S-1-5-32-545:(OI)(CI)R"]) // BUILTIN\Users
            .output()
            .unwrap();
        assert!(granted.status.success());

        let exported = ExportedKey {
            private_key: "-----BEGIN OPENSSH PRIVATE KEY-----\nabc\n-----END OPENSSH PRIVATE KEY-----\n".into(),
            public_key: "ssh-ed25519 AAAA adam".into(),
        };
        let private = dir.join("adam");
        write_key_files(&private, &exported).unwrap();

        let acl = String::from_utf8_lossy(
            &std::process::Command::new("icacls").arg(&private).output().unwrap().stdout,
        )
        .to_string();
        let user = std::env::var("USERNAME").unwrap();
        assert!(!acl.contains("BUILTIN\\Users"), "other users can read the key:\n{acl}");
        assert!(acl.contains(&user), "owner lost access:\n{acl}");
        assert_eq!(std::fs::read_to_string(&private).unwrap(), exported.private_key);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn key_file_names_are_safe() {
        assert_eq!(key_file_name("adam"), "adam");
        assert_eq!(key_file_name("prod server/root"), "prod_server_root");
        assert_eq!(key_file_name("  "), "key");
        assert_eq!(key_file_name("id_ed25519.work"), "id_ed25519.work");
    }

    #[test]
    fn writes_private_and_public_files_side_by_side() {
        let dir = temp_dir();
        let exported = ExportedKey {
            private_key:
                "-----BEGIN OPENSSH PRIVATE KEY-----\nabc\n-----END OPENSSH PRIVATE KEY-----\n"
                    .into(),
            public_key: "ssh-ed25519 AAAA adam".into(),
        };
        let private = dir.join("adam");
        let public = write_key_files(&private, &exported).unwrap();
        assert_eq!(public, dir.join("adam.pub"));
        assert_eq!(
            std::fs::read_to_string(&private).unwrap(),
            exported.private_key
        );
        assert_eq!(
            std::fs::read_to_string(&public).unwrap(),
            "ssh-ed25519 AAAA adam\n"
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn backup_writes_every_key_into_a_new_folder() {
        let dir = temp_dir();
        let db = VaultDb::open(dir.join("vault.sqlite3")).unwrap();
        db.create_generated_ssh_key("adam".into(), "ed25519".into(), "a".into())
            .unwrap();
        db.create_generated_ssh_key("adam".into(), "ed25519".into(), "b".into())
            .unwrap();
        db.create_generated_ssh_key("akiko".into(), "ed25519".into(), "c".into())
            .unwrap();

        let out = dir.join("backups");
        std::fs::create_dir_all(&out).unwrap();
        let (folder, count) = backup_all_keys(&db, &out, Some("pw")).unwrap();
        assert_eq!(count, 3);
        assert!(folder.starts_with(&out));
        assert!(folder
            .file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with("terminux-keys-"));
        let mut names: Vec<String> = std::fs::read_dir(&folder)
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().to_string())
            .collect();
        names.sort();
        assert_eq!(
            names,
            vec![
                "adam",
                "adam-2",
                "adam-2.pub",
                "adam.pub",
                "akiko",
                "akiko.pub"
            ]
        );
        // every private key is passphrase-protected with the chosen passphrase
        let pem = std::fs::read_to_string(folder.join("akiko")).unwrap();
        assert!(russh::keys::decode_secret_key(&pem, None).is_err());
        assert!(russh::keys::decode_secret_key(&pem, Some("pw")).is_ok());
        let _ = std::fs::remove_dir_all(dir);
    }
}
