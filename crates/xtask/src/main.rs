//! Workspace automation tasks (`cargo xtask ...`).
//!
//! Supported subcommands:
//! - `gen-agent-docs [--check]`: generates `docs/agents/<id>.md` and updates the
//!   `<!-- AGENTS_TABLE_START -->` ... `<!-- AGENTS_TABLE_END -->` table in `README.md`
//!   directly from `agents/harnesses.toml`.

use anyhow::{Context, Result, bail};
use std::fs;
use std::path::{Path, PathBuf};
use termivex_core::agent::manifest::{HarnessManifest, HarnessSpec};

const TABLE_START: &str = "<!-- AGENTS_TABLE_START -->";
const TABLE_END: &str = "<!-- AGENTS_TABLE_END -->";

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("gen-agent-docs") => {
            let check_only = args.iter().any(|a| a == "--check");
            gen_agent_docs(check_only)
        }
        Some("-h") | Some("--help") | None => {
            print_usage();
            Ok(())
        }
        Some(other) => {
            print_usage();
            bail!("Unknown xtask subcommand: {other}");
        }
    }
}

fn print_usage() {
    eprintln!("Usage: cargo xtask <command>");
    eprintln!();
    eprintln!("Commands:");
    eprintln!(
        "  gen-agent-docs [--check]   Generate docs/agents/<id>.md and README table from agents/harnesses.toml"
    );
}

fn workspace_root() -> PathBuf {
    // CARGO_MANIFEST_DIR is `<root>/crates/xtask`
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    manifest_dir
        .parent()
        .and_then(Path::parent)
        .map(Path::to_path_buf)
        .unwrap_or(manifest_dir)
}

fn gen_agent_docs(check_only: bool) -> Result<()> {
    let root = workspace_root();
    let manifest_path = root.join("agents/harnesses.toml");
    let raw = fs::read_to_string(&manifest_path)
        .with_context(|| format!("Failed to read {}", manifest_path.display()))?;
    let manifest = HarnessManifest::parse_toml(&raw)
        .map_err(|e| anyhow::anyhow!("Failed to parse agents/harnesses.toml: {e}"))?;

    let docs_dir = root.join("docs/agents");
    if !check_only {
        fs::create_dir_all(&docs_dir)
            .with_context(|| format!("Failed to create {}", docs_dir.display()))?;
    }

    let mut stale_files: Vec<String> = Vec::new();

    for harness in &manifest.harnesses {
        let out_path = docs_dir.join(format!("{}.md", harness.id));
        let rendered = render_harness_doc(harness, &manifest.updated_at);
        write_or_check(&out_path, &rendered, check_only, &mut stale_files)?;
    }

    let readme_path = root.join("README.md");
    let readme_orig = fs::read_to_string(&readme_path)
        .with_context(|| format!("Failed to read {}", readme_path.display()))?;
    let readme_updated = replace_agents_table(&readme_orig, &manifest)?;
    write_or_check(&readme_path, &readme_updated, check_only, &mut stale_files)?;

    if check_only && !stale_files.is_empty() {
        bail!(
            "Generated agent docs are out of date ({}). Run `cargo xtask gen-agent-docs`.",
            stale_files.join(", ")
        );
    }

    if check_only {
        println!(
            "Agent docs are up to date ({} harnesses verified).",
            manifest.harnesses.len()
        );
    } else {
        println!(
            "Generated {} agent guide(s) in docs/agents/ and updated README.md.",
            manifest.harnesses.len()
        );
    }

    Ok(())
}

fn write_or_check(
    path: &Path,
    expected: &str,
    check_only: bool,
    stale_files: &mut Vec<String>,
) -> Result<()> {
    let current = fs::read_to_string(path).ok();
    if current.as_deref() == Some(expected) {
        return Ok(());
    }
    if check_only {
        stale_files.push(path.display().to_string());
    } else {
        fs::write(path, expected).with_context(|| format!("Failed to write {}", path.display()))?;
    }
    Ok(())
}

fn render_harness_doc(h: &HarnessSpec, manifest_updated: &str) -> String {
    let mut out = String::new();
    out.push_str("<!-- AUTO-GENERATED from agents/harnesses.toml by `cargo xtask gen-agent-docs`. Do not edit by hand. -->\n\n");
    out.push_str(&format!("# {}\n\n", h.name));

    let oss = if h.open_source {
        "Open Source"
    } else {
        "Proprietary / Source-available"
    };
    out.push_str(&format!(
        "- **ID:** `{}`\n- **License:** {} ({})\n- **Account / Billing:** {}\n- **Binaries:** {}\n- **Preferred Broker Adapter:** `{}`{}\n- **Homepage:** <{}>\n- **Official Docs:** <{}>\n- **Verified Against Official Docs:** `{}` (manifest updated `{}`)\n\n",
        h.id,
        h.license,
        oss,
        h.account,
        h.binaries
            .iter()
            .map(|b| format!("`{b}`"))
            .collect::<Vec<_>>()
            .join(", "),
        h.adapter_preference,
        if h.supports_acp { " (also supports ACP)" } else { "" },
        h.homepage,
        h.docs,
        h.verified_at,
        manifest_updated,
    ));

    if h.unverified {
        out.push_str(
            "> **Note:** This harness entry is marked `unverified` in `agents/harnesses.toml`. Always double-check commands against official docs before running.\n\n",
        );
    }

    out.push_str("## Prerequisites\n\n");
    if h.prerequisites.is_empty() {
        out.push_str("No extra runtime prerequisites listed.\n\n");
    } else {
        out.push_str("| Requirement | OS | Binary | Min Version | Required | Link |\n");
        out.push_str("| --- | --- | --- | --- | --- | --- |\n");
        for p in &h.prerequisites {
            let min = p.min_version.as_deref().unwrap_or("—");
            let req = if p.optional { "Optional" } else { "Required" };
            out.push_str(&format!(
                "| {} | {} | `{}` | {} | {} | [Install]({}) |\n",
                p.label,
                p.os.join(", "),
                p.check_bin,
                min,
                req,
                p.install_url
            ));
        }
        out.push('\n');
    }

    out.push_str("## Installation Methods\n\n");
    out.push_str(
        "> Termivex never runs installers silently and never presses Enter on your behalf. Review every command (and preview remote scripts first) before executing.\n\n",
    );

    for m in &h.install_methods {
        let mut badges = Vec::new();
        if m.recommended {
            badges.push("Recommended");
        }
        if m.requires_admin {
            badges.push("Requires Admin/Elevation");
        }
        if m.pipes_remote_script {
            badges.push("Pipes Remote Script");
        }
        if m.unverified {
            badges.push("Unverified");
        }
        let badge_str = if badges.is_empty() {
            String::new()
        } else {
            format!(" — *{}*", badges.join(" · "))
        };

        out.push_str(&format!(
            "### {} ({}){}\n\n",
            m.label,
            m.os.join(", "),
            badge_str
        ));
        out.push_str("```bash\n");
        out.push_str(&m.command);
        out.push_str("\n```\n\n");

        if let Some(script) = &m.script_url {
            out.push_str(&format!("- **Remote script URL:** <{script}>\n"));
        }
        if !m.needs.is_empty() {
            out.push_str(&format!(
                "- **Requires:** {}\n",
                m.needs
                    .iter()
                    .map(|n| format!("`{n}`"))
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
        }
        if let Some(post) = &m.post_install {
            out.push_str(&format!("- **After install:** {post}\n"));
        }
        if let Some(upd) = &m.update_command {
            out.push_str(&format!("- **Update:** `{upd}`\n"));
        }
        if let Some(uninst) = &m.uninstall_command {
            out.push_str(&format!("- **Uninstall:** `{uninst}`\n"));
        }
        out.push('\n');
    }

    out.push_str("## Authentication & Login\n\n");
    out.push_str(&format!("{}\n\n", h.login_steps));
    if !h.auth_env_vars.is_empty() {
        out.push_str("Environment variables detected (presence only — values are never read):\n\n");
        for v in &h.auth_env_vars {
            out.push_str(&format!("- `{v}`\n"));
        }
        out.push('\n');
    }

    if let Some(hint) = &h.legacy_conflict_hint {
        out.push_str("## Legacy Package Warning\n\n");
        out.push_str(&format!("{hint}\n\n"));
    }

    out.push_str("## Termivex Integration\n\n");
    out.push_str(&format!("- **Adapter:** `{}`\n", h.adapter_preference));
    if !h.context_files.is_empty() {
        out.push_str(&format!(
            "- **Context files:** {}\n",
            h.context_files
                .iter()
                .map(|c| format!("`{c}`"))
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    if let Some(mcp_path) = &h.mcp_config_path {
        let fmt = h.mcp_config_format.as_deref().unwrap_or("json");
        out.push_str(&format!("- **MCP config:** `{mcp_path}` (`{fmt}`)\n"));
    }
    if let Some(skills) = &h.skills_dir {
        out.push_str(&format!("- **Skills directory:** `{skills}`\n"));
    }
    out.push('\n');

    if !h.troubleshooting.is_empty() {
        out.push_str("## Troubleshooting\n\n");
        for t in &h.troubleshooting {
            out.push_str(&format!("- **{}**: {}\n", t.symptom, t.fix));
        }
        out.push('\n');
    }

    if !h.sources.is_empty() {
        out.push_str("## Sources\n\n");
        for s in &h.sources {
            out.push_str(&format!("- <{s}>\n"));
        }
        out.push('\n');
    }

    out
}

fn replace_agents_table(readme: &str, manifest: &HarnessManifest) -> Result<String> {
    let start_idx = readme
        .find(TABLE_START)
        .context("README.md is missing `<!-- AGENTS_TABLE_START -->` marker")?;
    let end_idx = readme
        .find(TABLE_END)
        .context("README.md is missing `<!-- AGENTS_TABLE_END -->` marker")?;
    if end_idx < start_idx {
        bail!("README.md has `<!-- AGENTS_TABLE_END -->` before `<!-- AGENTS_TABLE_START -->`");
    }

    let mut table = String::new();
    table.push_str(TABLE_START);
    table.push('\n');
    table.push_str("| Agent Harness | License | Adapter | Recommended Install | Guide |\n");
    table.push_str("| --- | --- | --- | --- | --- |\n");
    for h in &manifest.harnesses {
        let rec = h
            .install_methods
            .iter()
            .find(|m| m.recommended)
            .or_else(|| h.install_methods.first())
            .map(|m| m.label.as_str())
            .unwrap_or("Official installer");
        let adapter = if h.supports_acp {
            format!("`{}` / `acp`", h.adapter_preference)
        } else {
            format!("`{}`", h.adapter_preference)
        };
        table.push_str(&format!(
            "| [{}]({}) | {} | {} | {} | [docs/agents/{}.md](docs/agents/{}.md) |\n",
            h.name, h.homepage, h.license, adapter, rec, h.id, h.id
        ));
    }
    table.push_str(TABLE_END);

    let mut result = String::with_capacity(readme.len() + table.len());
    result.push_str(&readme[..start_idx]);
    result.push_str(&table);
    result.push_str(&readme[end_idx + TABLE_END.len()..]);
    Ok(result)
}
