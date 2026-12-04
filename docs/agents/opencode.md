<!-- AUTO-GENERATED from agents/harnesses.toml by `cargo xtask gen-agent-docs`. Do not edit by hand. -->

# OpenCode

- **ID:** `opencode`
- **License:** MIT (Open Source)
- **Account / Billing:** API key(s) for your preferred model provider (Anthropic, OpenAI, Google, local Ollama, etc.)
- **Binaries:** `opencode`
- **Preferred Broker Adapter:** `mcp` (also supports ACP)
- **Homepage:** <https://opencode.ai>
- **Official Docs:** <https://opencode.ai/docs>
- **Verified Against Official Docs:** `2026-12-04` (manifest updated `2026-12-04`)

## Prerequisites

| Requirement | OS | Binary | Min Version | Required | Link |
| --- | --- | --- | --- | --- | --- |
| curl + bash (for quick installer) | linux, macos | `curl` | — | Required | [Install](https://curl.se/download.html) |

## Installation Methods

> Termivex never runs installers silently and never presses Enter on your behalf. Review every command (and preview remote scripts first) before executing.

### Install Script V2 (Recommended) (linux, macos) — *Recommended · Pipes Remote Script*

```bash
curl -fsSL https://opencode.ai/v2/install | bash
```

- **Remote script URL:** <https://opencode.ai/v2/install>
- **Requires:** `curl`, `bash`
- **After install:** Installs to `~/.opencode/bin`. Open a new terminal and verify with `opencode --version`.
- **Update:** `curl -fsSL https://opencode.ai/v2/install | bash`
- **Uninstall:** `rm -rf ~/.opencode`

### Homebrew (V2) (macos, linux)

```bash
brew install anomalyco/tap/opencode-v2
```

- **Requires:** `brew`
- **After install:** Verify with `opencode --version`.
- **Update:** `brew upgrade opencode-v2`
- **Uninstall:** `brew uninstall opencode-v2`

### Arch Linux Pacman (V2) (linux) — *Requires Admin/Elevation*

```bash
sudo pacman -S opencode
```

- **Requires:** `pacman`
- **After install:** Requires administrator privileges (`sudo`).
- **Update:** `sudo pacman -Syu opencode`
- **Uninstall:** `sudo pacman -R opencode`

### npm (V2) (linux, macos, windows)

```bash
npm install -g @opencode/cli@latest
```

- **Requires:** `node`, `npm`
- **After install:** Verify with `opencode --version`.
- **Update:** `npm install -g @opencode/cli@latest`
- **Uninstall:** `npm uninstall -g @opencode/cli`

### Bun (V2) (linux, macos, windows)

```bash
bun install -g --trust @opencode/cli
```

- **Requires:** `bun`
- **After install:** Ensure `~/.bun/bin` is on your PATH.
- **Update:** `bun install -g --trust @opencode/cli`
- **Uninstall:** `bun remove -g @opencode/cli`

### mise (linux, macos)

```bash
mise use -g opencode
```

- **Requires:** `mise`
- **After install:** Ensure mise shims are activated in your shell.
- **Update:** `mise upgrade opencode`
- **Uninstall:** `mise uninstall opencode`

## Authentication & Login

Run `opencode` and configure your provider API key or OAuth inside the TUI.

Environment variables detected (presence only — values are never read):

- `ANTHROPIC_API_KEY`
- `OPENAI_API_KEY`
- `GEMINI_API_KEY`
- `OPENROUTER_API_KEY`

## Legacy Package Warning

Detected OpenCode V1 (`opencode-ai`). V1 and V2 both provide `opencode` and can conflict. Uninstall `opencode-ai` before upgrading to OpenCode V2 (`@opencode/cli`).

## Termivex Integration

- **Adapter:** `mcp`
- **Context files:** `AGENTS.md`
- **MCP config:** `opencode.json` (`json-opencode-mcp`)
- **Skills directory:** `.opencode/skills`

## Troubleshooting

- **Wrong OpenCode version (V1 vs V2 clash)**: Run `which -a opencode` and remove the older V1 package (`npm uninstall -g opencode-ai` or `paru -R opencode-bin`) so only V2 remains.

## Sources

- <https://opencode.ai/docs>
- <https://github.com/anomalyco/opencode>

