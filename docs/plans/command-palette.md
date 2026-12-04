# Feature Plan: Command Palette (`Ctrl/Cmd+K`)

- **Roadmap item:** Phase 3, Feature 9 — Command palette
- **Working branch:** `feat/ssh-client-import`
- **Status:** Approved — implementing as part of Phase 3

---

## 1. Goal

Provide an instant keyboard-driven fuzzy Command Palette (`Ctrl+K` on Linux/Windows, `Cmd+K` on macOS) to search and jump across **open tabs**, **saved Vault SSH hosts**, **`~/.ssh/config` hosts**, **command snippets**, **local projects**, and **app actions** with `Up`/`Down`/`Enter`/`Esc` keyboard navigation.

---

## 2. Design

- **Core (`crates/termivex-core/src/fuzzy.rs`):** Zero-dependency subsequence fuzzy matcher & scorer rewarding prefix matches, word-boundary matches, consecutive character runs, and exact substring hits, with unit tests.
- **UI (`crates/termivex-app/src/views/command_palette.rs`):** Floating modal triggered by `Ctrl+K` / `Cmd+K` anywhere in the app (intercepted in `intercept_keystrokes`), showing categorized results with icons, keyboard navigation (`Up`/`Down`/`Enter`/`Esc`), and instant execution.
- **Dependencies / Schema:** Zero new crates, zero DB schema changes.
