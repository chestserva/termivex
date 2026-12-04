<!-- AUTO-GENERATED from agents/harnesses.toml by `cargo xtask gen-agent-docs`. Do not edit by hand. -->

# OpenAI Codex CLI

- **ID:** `codex`
- **License:** Apache-2.0 (Open Source)
- **Account / Billing:** ChatGPT Plus/Pro/Business/Enterprise plan or OpenAI API key
- **Binaries:** `codex`
- **Preferred Broker Adapter:** `mcp`
- **Homepage:** <https://github.com/openai/codex>
- **Official Docs:** <https://github.com/openai/codex#readme>
- **Verified Against Official Docs:** `2026-12-04` (manifest updated `2026-12-04`)

## Prerequisites

| Requirement | OS | Binary | Min Version | Required | Link |
| --- | --- | --- | --- | --- | --- |
| curl (for standalone installer) | linux, macos | `curl` | — | Required | [Install](https://curl.se/download.html) |

## Installation Methods

> Termivex never runs installers silently and never presses Enter on your behalf. Review every command (and preview remote scripts first) before executing.

### Standalone Installer (Recommended) (linux, macos) — *Recommended · Pipes Remote Script*

```bash
curl -fsSL https://chatgpt.com/codex/install.sh | sh
```

- **Remote script URL:** <https://chatgpt.com/codex/install.sh>
- **Requires:** `curl`
- **After install:** Verify with `codex --version` and run `codex` to authenticate.
- **Update:** `curl -fsSL https://chatgpt.com/codex/install.sh | sh`
- **Uninstall:** `rm -f ~/.local/bin/codex`

### Homebrew Cask (macos, linux)

```bash
brew install --cask codex
```

- **Requires:** `brew`
- **After install:** Run `codex` to sign in.
- **Update:** `brew upgrade --cask codex`
- **Uninstall:** `brew uninstall --cask codex`

### PowerShell Standalone Installer (Recommended) (windows) — *Recommended · Pipes Remote Script*

```bash
powershell -ExecutionPolicy ByPass -c "irm https://chatgpt.com/codex/install.ps1 | iex"
```

- **Remote script URL:** <https://chatgpt.com/codex/install.ps1>
- **After install:** Open a new terminal and verify with `codex --version`.
- **Update:** `powershell -ExecutionPolicy ByPass -c "irm https://chatgpt.com/codex/install.ps1 | iex"`
- **Uninstall:** `Remove-Item -Force "$env:USERPROFILE\.local\bin\codex.exe"`

### npm (linux, macos, windows)

```bash
npm install -g @openai/codex@latest
```

- **Requires:** `node`, `npm`
- **After install:** Never use `sudo npm`. Verify with `codex --version`.
- **Update:** `npm install -g @openai/codex@latest`
- **Uninstall:** `npm uninstall -g @openai/codex`

## Authentication & Login

Run `codex` to sign in with ChatGPT, or set `OPENAI_API_KEY` in your shell environment.

Environment variables detected (presence only — values are never read):

- `OPENAI_API_KEY`

## Termivex Integration

- **Adapter:** `mcp`
- **Context files:** `AGENTS.md`
- **MCP config:** `~/.codex/config.toml` (`toml-mcp-servers`)
- **Skills directory:** `.codex/skills`

## Troubleshooting

- **PowerShell ExecutionPolicy blocks script**: Use the exact PowerShell command with `-ExecutionPolicy ByPass` or install via `npm install -g @openai/codex`.

## Sources

- <https://github.com/openai/codex>

