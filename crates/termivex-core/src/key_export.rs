//! Export / back up Keychain keys as standard OpenSSH files (`name` + `name.pub`), so the
//! user can log in from outside Termivex and never get locked out of key-only servers.

pub use crate::crypto::ExportedKey;
use crate::crypto::export_private_key;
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

/// Limit `path` to the current user (`0600`/`0700` on Unix, owner-only ACL on Windows).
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

/// Write every Keychain key into a new `termivex-keys-<timestamp>` folder inside `dir`.
pub fn backup_all_keys(
    db: &VaultDb,
    dir: &Path,
    passphrase: Option<&str>,
) -> AppResult<(PathBuf, usize)> {
    let stamp = Local::now().format("%Y%m%d-%H%M%S");
    let mut folder = dir.join(format!("termivex-keys-{stamp}"));
    let mut n = 2;
    while folder.exists() {
        folder = dir.join(format!("termivex-keys-{stamp}-{n}"));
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
        let dir = std::env::temp_dir().join(format!("termivex-keys-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn key_file_names_are_safe() {
        assert_eq!(key_file_name("prod"), "prod");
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
            public_key: "ssh-ed25519 AAAA dev".into(),
        };
        let private = dir.join("dev");
        let public = write_key_files(&private, &exported).unwrap();
        assert_eq!(public, dir.join("dev.pub"));
        assert_eq!(
            std::fs::read_to_string(&private).unwrap(),
            exported.private_key
        );
        assert_eq!(
            std::fs::read_to_string(&public).unwrap(),
            "ssh-ed25519 AAAA dev\n"
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn backup_writes_every_key_into_a_new_folder() {
        let dir = temp_dir();
        let db = VaultDb::open_for_tests(dir.join("vault.sqlite3")).unwrap();
        db.create_generated_ssh_key("alpha".into(), "ed25519".into(), "a".into())
            .unwrap();
        db.create_generated_ssh_key("alpha".into(), "ed25519".into(), "b".into())
            .unwrap();
        db.create_generated_ssh_key("beta".into(), "ed25519".into(), "c".into())
            .unwrap();

        let out = dir.join("backups");
        std::fs::create_dir_all(&out).unwrap();
        let (folder, count) = backup_all_keys(&db, &out, Some("pw")).unwrap();
        assert_eq!(count, 3);
        assert!(folder.starts_with(&out));
        assert!(
            folder
                .file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("termivex-keys-")
        );
        let mut names: Vec<String> = std::fs::read_dir(&folder)
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().to_string())
            .collect();
        names.sort();
        assert_eq!(
            names,
            vec![
                "alpha",
                "alpha-2",
                "alpha-2.pub",
                "alpha.pub",
                "beta",
                "beta.pub"
            ]
        );
        let pem = std::fs::read_to_string(folder.join("beta")).unwrap();
        assert!(russh::keys::decode_secret_key(&pem, None).is_err());
        assert!(russh::keys::decode_secret_key(&pem, Some("pw")).is_ok());
        let _ = std::fs::remove_dir_all(dir);
    }
}
