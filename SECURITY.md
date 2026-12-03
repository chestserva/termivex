# Security Policy

## Security Model

Termivex is designed to protect SSH credentials and remote sessions by default:

- **Vault encryption at rest**: Passwords and SSH private keys stored in `termivex_vault.sqlite3` are encrypted with `ChaCha20-Poly1305` using a randomly generated per-installation 256-bit key stored in the OS Keyring (falling back to a `0600` / current-user-ACL sibling keyfile when no keyring daemon is available).
- **SSH Host Key Verification**: All native SSH connections verify the server's public key fingerprint against the `known_hosts` table (Trust-On-First-Use) and warn on key changes.
- **Portable Vault Backups (`.tvex`)**: Sealed with `Argon2id` + `ChaCha20-Poly1305` using a user-chosen passphrase and fresh random salt/nonce.
- **Exported Private Keys**: Exported OpenSSH private keys are immediately restricted to current-user-only permissions (`0600` on Unix, owner-only ACL via `icacls` on Windows).
- **Release Integrity**: Official binaries published via GitHub Releases include `SHA256SUMS.txt` verified by `termivex-updater`.

## Reporting a Vulnerability

Please **do not** open a public GitHub issue for security vulnerabilities.

Instead, report security concerns privately via [GitHub Security Advisories](https://github.com/chestserva/termivex/security/advisories/new) on `chestserva/termivex`. Include reproduction steps, affected version, and impact. We will acknowledge reports promptly and coordinate a fix before public disclosure.
