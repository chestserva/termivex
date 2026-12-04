<!-- AUTO-GENERATED from agents/harnesses.toml by `cargo xtask gen-agent-docs`. Do not edit by hand. -->

# Antigravity CLI

- **ID:** `antigravity-cli`
- **License:** Proprietary (Proprietary / Source-available)
- **Account / Billing:** Google account sign-in via browser (stored in system keyring)
- **Binaries:** `agy`, `antigravity`
- **Preferred Broker Adapter:** `mcp` (also supports ACP)
- **Homepage:** <https://antigravity.google/product/antigravity-cli>
- **Official Docs:** <https://antigravity.google/docs/cli/overview>
- **Verified Against Official Docs:** `2026-12-04` (manifest updated `2026-12-04`)

## Prerequisites

| Requirement | OS | Binary | Min Version | Required | Link |
| --- | --- | --- | --- | --- | --- |
| curl (for native installer) | linux, macos | `curl` | — | Required | [Install](https://curl.se/download.html) |

## Installation Methods

> Termivex never runs installers silently and never presses Enter on your behalf. Review every command (and preview remote scripts first) before executing.

### Official Installer (Recommended) (linux, macos) — *Recommended · Pipes Remote Script*

```bash
curl -fsSL https://antigravity.google/cli/install.sh | bash
```

- **Remote script URL:** <https://antigravity.google/cli/install.sh>
- **Requires:** `curl`, `bash`
- **After install:** Ensure `~/.local/bin` is on your PATH, then run `agy` to sign in with Google.
- **Update:** `agy update`
- **Uninstall:** `rm -rf ~/.local/bin/agy ~/.gemini/antigravity-cli`

### PowerShell Installer (Recommended) (windows) — *Recommended · Pipes Remote Script*

```bash
irm https://antigravity.google/cli/install.ps1 | iex
```

- **Remote script URL:** <https://antigravity.google/cli/install.ps1>
- **After install:** Restart your terminal so `%USERPROFILE%\.local\bin` is on PATH, then run `agy`.
- **Update:** `agy update`
- **Uninstall:** `Remove-Item -Recurse -Force "$env:USERPROFILE\.local\bin\agy.exe", "$env:USERPROFILE\.gemini\antigravity-cli"`

### Command Prompt (CMD) (windows) — *Pipes Remote Script*

```bash
curl -fsSL https://antigravity.google/cli/install.cmd -o install.cmd && install.cmd && del install.cmd
```

- **Remote script URL:** <https://antigravity.google/cli/install.cmd>
- **Requires:** `curl`
- **After install:** Run `agy --version` in a new terminal to verify.
- **Update:** `agy update`
- **Uninstall:** `Remove-Item -Recurse -Force "$env:USERPROFILE\.local\bin\agy.exe", "$env:USERPROFILE\.gemini\antigravity-cli"`

## Authentication & Login

Run `agy` in a terminal to sign in with your Google account via browser (credentials are stored in your system keyring).

Environment variables detected (presence only — values are never read):

- `GEMINI_API_KEY`
- `GOOGLE_API_KEY`

## Termivex Integration

- **Adapter:** `mcp`
- **Context files:** `AGENTS.md`, `GEMINI.md`
- **MCP config:** `.gemini/antigravity-cli/mcp.json` (`json-mcp-servers`)
- **Skills directory:** `.agents/skills`

## Troubleshooting

- **agy: command not found after install**: Add `~/.local/bin` (and `~/.gemini/antigravity-cli/bin`) to your shell PATH or run `agy install`.
- **Browser sign-in did not open on headless Linux**: Run `agy` inside an interactive terminal tab to copy the sign-in URL and complete Google OAuth.

## Sources

- <https://antigravity.google/product/antigravity-cli>
- <https://github.com/google-antigravity/antigravity-cli>

