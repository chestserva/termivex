# Feature Plan: Snippet Variables + Multi-Host Run

- **Roadmap item:** Phase 3, Feature 10 — Snippet variables + multi-host run
- **Working branch:** `feat/ssh-client-import`
- **Status:** Approved — implementing as part of Phase 3

---

## 1. Goal

Let command snippets contain `{{variable}}` (and optional `{{variable:default}}`) placeholders that prompt the user for values before executing, and allow executing any snippet across **multiple SSH hosts** at once — either showing per-host command results (`exit code`, `stdout`, `stderr`) in a clean results view or launching them in split panes!

---

## 2. Design

- **Core (`crates/termivex-core/src/snippet_vars.rs`):**
  - `extract_snippet_variables(template: &str) -> Vec<SnippetVariable>` extracts unique variables in first-seen order, supporting both `{{branch}}` and `{{branch:main}}` default syntax.
  - `render_snippet_template(template: &str, values: &HashMap<String, String>) -> String` substitutes all occurrences cleanly.
  - Unit tests covering multiple variables, repeated placeholders, defaults, missing values, and unclosed braces.
- **UI (`crates/termivex-app/src/views/snippets.rs`, `modals.rs`):**
  - Running a snippet with `{{var}}` opens `ActiveModal::SnippetRun` prompting for each variable with live rendered command preview.
  - Multi-host target selector inside `SnippetRun` (and direct **`Multi-Host`** button on every snippet card) lets users pick any combination of saved Vault SSH hosts and run the rendered command concurrently via authenticated SSH exec channels, displaying per-host exit status & scrollable stdout/stderr output — or opening all selected hosts side-by-side in split panes!
- **Dependencies / Schema:** Zero new crates, zero DB schema changes.
