<!-- AUTO-GENERATED from agents/harnesses.toml by `cargo xtask gen-agent-docs`. Do not edit by hand. -->

# omp (Oh My Pi)

- **ID:** `omp`
- **License:** MIT (Open Source)
- **Account / Billing:** API key or subscription for your chosen LLM provider
- **Binaries:** `omp`
- **Preferred Broker Adapter:** `mcp` (also supports ACP)
- **Homepage:** <https://omp.sh>
- **Official Docs:** <https://github.com/can1357/oh-my-pi#readme>
- **Verified Against Official Docs:** `2026-12-04` (manifest updated `2026-12-04`)

## Prerequisites

| Requirement | OS | Binary | Min Version | Required | Link |
| --- | --- | --- | --- | --- | --- |
| curl (for install script) | linux, macos | `curl` | — | Required | [Install](https://curl.se/download.html) |

## Installation Methods

> Termivex never runs installers silently and never presses Enter on your behalf. Review every command (and preview remote scripts first) before executing.

### Install Script (SHA-256 verified, Recommended) (linux, macos) — *Recommended · Pipes Remote Script*

```bash
curl -fsSL https://omp.sh/install | sh
```

- **Remote script URL:** <https://omp.sh/install>
- **Requires:** `curl`
- **After install:** Verify with `omp --version`.
- **Update:** `curl -fsSL https://omp.sh/install | sh`
- **Uninstall:** `rm -f ~/.local/bin/omp`

### PowerShell Installer (Recommended) (windows) — *Recommended · Pipes Remote Script*

```bash
irm https://omp.sh/install.ps1 | iex
```

- **Remote script URL:** <https://omp.sh/install.ps1>
- **After install:** Open a new terminal and verify with `omp --version`.
- **Update:** `irm https://omp.sh/install.ps1 | iex`
- **Uninstall:** `Remove-Item -Force "$env:USERPROFILE\.local\bin\omp.exe"`

### Homebrew (macos, linux)

```bash
brew install can1357/tap/omp
```

- **Requires:** `brew`
- **After install:** Verify with `omp --version`.
- **Update:** `brew upgrade omp`
- **Uninstall:** `brew uninstall omp`

### Bun (Bun >= 1.3.14) (linux, macos, windows)

```bash
bun install -g @oh-my-pi/pi-coding-agent
```

- **Requires:** `bun`
- **After install:** Ensure `~/.bun/bin` is on PATH.
- **Update:** `bun install -g @oh-my-pi/pi-coding-agent`
- **Uninstall:** `bun remove -g @oh-my-pi/pi-coding-agent`

### mise (linux, macos)

```bash
mise use -g github:can1357/oh-my-pi
```

- **Requires:** `mise`
- **After install:** Verify with `omp --version`.
- **Update:** `mise upgrade github:can1357/oh-my-pi`
- **Uninstall:** `mise uninstall github:can1357/oh-my-pi`

## Authentication & Login

Launch `omp` in a terminal tab and sign in or export your provider API key.

Environment variables detected (presence only — values are never read):

- `ANTHROPIC_API_KEY`
- `OPENAI_API_KEY`
- `GEMINI_API_KEY`

## Termivex Integration

- **Adapter:** `mcp`
- **Context files:** `AGENTS.md`
- **MCP config:** `.omp/mcp.json` (`json-mcp-servers`)
- **Skills directory:** `.omp/skills`

## Troubleshooting

- **Bun install fails on older Bun version**: Run `bun upgrade` so Bun is >= 1.3.14, or use the standalone script / Homebrew method.

## Sources

- <https://omp.sh>
- <https://github.com/can1357/oh-my-pi>

