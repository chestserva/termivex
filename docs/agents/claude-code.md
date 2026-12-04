<!-- AUTO-GENERATED from agents/harnesses.toml by `cargo xtask gen-agent-docs`. Do not edit by hand. -->

# Claude Code

- **ID:** `claude-code`
- **License:** Proprietary (Proprietary / Source-available)
- **Account / Billing:** Paid Claude plan (Pro/Max/Team/Enterprise), Anthropic Console API key, or Bedrock/Vertex
- **Binaries:** `claude`
- **Preferred Broker Adapter:** `mcp`
- **Homepage:** <https://code.claude.com>
- **Official Docs:** <https://code.claude.com/docs/en/setup>
- **Verified Against Official Docs:** `2026-12-04` (manifest updated `2026-12-04`)

## Prerequisites

| Requirement | OS | Binary | Min Version | Required | Link |
| --- | --- | --- | --- | --- | --- |
| curl (for native installer) | linux, macos | `curl` | — | Required | [Install](https://curl.se/download.html) |
| Git for Windows (optional, enables Bash tool) | windows | `git` | — | Optional | [Install](https://git-scm.com/download/win) |

## Installation Methods

> Termivex never runs installers silently and never presses Enter on your behalf. Review every command (and preview remote scripts first) before executing.

### Native Installer (Recommended) (linux, macos) — *Recommended · Pipes Remote Script*

```bash
curl -fsSL https://claude.ai/install.sh | bash
```

- **Remote script URL:** <https://claude.ai/install.sh>
- **Requires:** `curl`, `bash`
- **After install:** Ensure ~/.local/bin is on your PATH, then open a new terminal and run `claude`.
- **Update:** `claude update`
- **Uninstall:** `rm -rf ~/.local/bin/claude ~/.local/share/claude`

### Homebrew Cask (macos)

```bash
brew install --cask claude-code
```

- **Requires:** `brew`
- **After install:** Homebrew builds do not auto-update; run `brew upgrade --cask claude-code` periodically.
- **Update:** `brew upgrade --cask claude-code`
- **Uninstall:** `brew uninstall --cask claude-code`

### Native PowerShell Installer (Recommended) (windows) — *Recommended · Pipes Remote Script*

```bash
irm https://claude.ai/install.ps1 | iex
```

- **Remote script URL:** <https://claude.ai/install.ps1>
- **After install:** Restart terminal so %USERPROFILE%\.local\bin is on PATH.
- **Update:** `claude update`
- **Uninstall:** `Remove-Item -Recurse -Force "$env:USERPROFILE\.local\bin\claude.exe", "$env:USERPROFILE\.local\share\claude"`

### WinGet (windows)

```bash
winget install Anthropic.ClaudeCode
```

- **Requires:** `winget`
- **After install:** Open a new terminal and verify with `claude --version`.
- **Update:** `winget upgrade Anthropic.ClaudeCode`
- **Uninstall:** `winget uninstall Anthropic.ClaudeCode`

### npm (Node 22+) (linux, macos, windows)

```bash
npm install -g @anthropic-ai/claude-code@latest
```

- **Requires:** `node`, `npm`
- **After install:** Never use `sudo npm`. Configure a user-owned npm global prefix if you hit EACCES.
- **Update:** `npm install -g @anthropic-ai/claude-code@latest`
- **Uninstall:** `npm uninstall -g @anthropic-ai/claude-code`

## Authentication & Login

Run `claude` in a terminal tab and follow the browser sign-in flow (or export ANTHROPIC_API_KEY).

Environment variables detected (presence only — values are never read):

- `ANTHROPIC_API_KEY`
- `CLAUDE_CODE_USE_BEDROCK`
- `CLAUDE_CODE_USE_VERTEX`

## Termivex Integration

- **Adapter:** `mcp`
- **Context files:** `CLAUDE.md`
- **MCP config:** `.mcp.json` (`json-mcp-servers`)
- **Skills directory:** `.claude/skills`

## Troubleshooting

- **claude: command not found after native install**: Add `~/.local/bin` to your shell profile (~/.bashrc or ~/.zshrc): `export PATH="$HOME/.local/bin:$PATH"`.
- **npm EACCES permission error**: Never run `sudo npm`. Set a user prefix: `npm config set prefix ~/.npm-global` and add `~/.npm-global/bin` to PATH.

## Sources

- <https://code.claude.com/docs/en/setup>

