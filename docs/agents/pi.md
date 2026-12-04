<!-- AUTO-GENERATED from agents/harnesses.toml by `cargo xtask gen-agent-docs`. Do not edit by hand. -->

# Pi Coding Agent

- **ID:** `pi`
- **License:** MIT (Open Source)
- **Account / Billing:** API key or subscription for your chosen provider (run `/login` inside `pi`)
- **Binaries:** `pi`
- **Preferred Broker Adapter:** `cli`
- **Homepage:** <https://pi.dev>
- **Official Docs:** <https://github.com/earendil-works/pi#readme>
- **Verified Against Official Docs:** `2026-12-04` (manifest updated `2026-12-04`)

## Prerequisites

| Requirement | OS | Binary | Min Version | Required | Link |
| --- | --- | --- | --- | --- | --- |
| Node.js >= 22.19 | linux, macos, windows | `node` | 22.19.0 | Required | [Install](https://nodejs.org/) |
| Git Bash (required on Windows) | windows | `git` | — | Required | [Install](https://git-scm.com/download/win) |

## Installation Methods

> Termivex never runs installers silently and never presses Enter on your behalf. Review every command (and preview remote scripts first) before executing.

### Official Installer (Recommended) (linux, macos) — *Recommended · Pipes Remote Script*

```bash
curl -fsSL https://pi.dev/install.sh | sh
```

- **Remote script URL:** <https://pi.dev/install.sh>
- **Requires:** `curl`
- **After install:** Config lives in `~/.pi/agent`. Launch `pi` and run `/login`.
- **Update:** `curl -fsSL https://pi.dev/install.sh | sh`
- **Uninstall:** `npm uninstall -g @earendil-works/pi-coding-agent`

### PowerShell Installer (Recommended) (windows) — *Recommended · Pipes Remote Script*

```bash
powershell -c "irm https://pi.dev/install.ps1 | iex"
```

- **Remote script URL:** <https://pi.dev/install.ps1>
- **Requires:** `git`
- **After install:** Requires Git Bash on Windows. Launch `pi` and run `/login`.
- **Update:** `powershell -c "irm https://pi.dev/install.ps1 | iex"`
- **Uninstall:** `npm uninstall -g @earendil-works/pi-coding-agent`

### npm (--ignore-scripts, Node 22.19+) (linux, macos, windows)

```bash
npm install -g --ignore-scripts @earendil-works/pi-coding-agent
```

- **Requires:** `node`, `npm`
- **After install:** Pi intentionally omits MCP and integrates cleanly via the `tvx` CLI skill.
- **Update:** `npm install -g --ignore-scripts @earendil-works/pi-coding-agent`
- **Uninstall:** `npm uninstall -g @earendil-works/pi-coding-agent`

### Nix Profile (linux, macos)

```bash
nix profile add github:earendil-works/pi/stable
```

- **Requires:** `nix`
- **After install:** Verify with `pi --version`.
- **Update:** `nix profile upgrade pi`
- **Uninstall:** `nix profile remove pi`

## Authentication & Login

Launch `pi` and run `/login` to connect your provider, or export an API key env var. Pi uses the `tvx` CLI adapter directly (no MCP needed).

Environment variables detected (presence only — values are never read):

- `ANTHROPIC_API_KEY`
- `OPENAI_API_KEY`
- `GEMINI_API_KEY`

## Legacy Package Warning

Legacy package `@mariozechner/pi-coding-agent` detected. Uninstall it (`npm uninstall -g @mariozechner/pi-coding-agent`) and install `@earendil-works/pi-coding-agent` instead.

## Termivex Integration

- **Adapter:** `cli`
- **Context files:** `AGENTS.md`
- **Skills directory:** `.pi/skills`

## Troubleshooting

- **Old @mariozechner/pi-coding-agent package installed**: Run `npm uninstall -g @mariozechner/pi-coding-agent` first, then install `@earendil-works/pi-coding-agent`.

## Sources

- <https://pi.dev>
- <https://github.com/earendil-works/pi>

