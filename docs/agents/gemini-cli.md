<!-- AUTO-GENERATED from agents/harnesses.toml by `cargo xtask gen-agent-docs`. Do not edit by hand. -->

# Gemini CLI

- **ID:** `gemini-cli`
- **License:** Apache-2.0 (Open Source)
- **Account / Billing:** Google account (free tier available) or Gemini API key (`GEMINI_API_KEY`)
- **Binaries:** `gemini`
- **Preferred Broker Adapter:** `mcp`
- **Homepage:** <https://geminicli.com>
- **Official Docs:** <https://geminicli.com/docs/get-started/installation>
- **Verified Against Official Docs:** `2026-12-04` (manifest updated `2026-12-04`)

## Prerequisites

| Requirement | OS | Binary | Min Version | Required | Link |
| --- | --- | --- | --- | --- | --- |
| Node.js >= 20 | linux, macos, windows | `node` | 20.0.0 | Required | [Install](https://nodejs.org/) |

## Installation Methods

> Termivex never runs installers silently and never presses Enter on your behalf. Review every command (and preview remote scripts first) before executing.

### npm Global Install (Recommended) (linux, macos, windows) — *Recommended*

```bash
npm install -g @google/gemini-cli
```

- **Requires:** `node`, `npm`
- **After install:** Note: Homebrew's `gemini-cli` formula is deprecated; use npm instead. Run `gemini` to sign in.
- **Update:** `npm install -g @google/gemini-cli@latest`
- **Uninstall:** `npm uninstall -g @google/gemini-cli`

### Run without installing (npx) (linux, macos, windows)

```bash
npx @google/gemini-cli
```

- **Requires:** `node`, `npm`
- **After install:** Runs ephemerally without global install.

## Authentication & Login

Run `gemini` to sign in with your Google account, or set `GEMINI_API_KEY`.

Environment variables detected (presence only — values are never read):

- `GEMINI_API_KEY`
- `GOOGLE_API_KEY`

## Termivex Integration

- **Adapter:** `mcp`
- **Context files:** `GEMINI.md`
- **MCP config:** `.gemini/settings.json` (`json-mcp-servers`)
- **Skills directory:** `.gemini/skills`

## Troubleshooting

- **Node version too old (< 20)**: Install Node.js 20+ via https://nodejs.org or `mise use -g node@22`.
- **Homebrew gemini-cli deprecation warning**: Uninstall the deprecated brew formula (`brew uninstall gemini-cli`) and install via `npm install -g @google/gemini-cli`.

## Sources

- <https://geminicli.com/docs/get-started/installation>
- <https://github.com/google-gemini/gemini-cli>

