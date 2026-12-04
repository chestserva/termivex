//! Integration & unit test suite for universal Slash Commands across all agent harnesses:
//! - Real-binary captured fixtures (Claude, ACP: omp/opencode/agy, Pi, Codex)
//! - Malformed & over-limit defensive caps
//! - Profile-driven merge rules (Codex, Hermes, OpenCode, Claude, custom ACP TOML)
//! - Complete routing table coverage
//! - Defensive disk scanner (nesting, collisions, symlinks, 256 KB cap)
//! - Probe lifecycle (timeout & process-group orphan cleanup)

use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;
use std::time::Duration;
#[cfg(unix)]
use std::time::Instant;
#[cfg(unix)]
use termivex_core::agent::commands::probe::run_bounded_probe;
use termivex_core::agent::commands::probe::{ProbeRequest, discover_command_catalog};
use termivex_core::agent::commands::routing::{
    RoutedCommand, parse_active_slash_query, route_submitted_input,
};
use termivex_core::agent::commands::skills::{
    MAX_SKILL_FILE_BYTES, ScannedSkill, resolve_skill_roots, scan_claude_commands_fallback,
    scan_skill_roots,
};
#[cfg(unix)]
use termivex_core::agent::commands::sources::NoSource;
use termivex_core::agent::commands::sources::{
    AcpSource, ClaudeStreamJsonSource, CodexAppServerSource, CommandCatalogSource, PiRpcSource,
};
use termivex_core::agent::commands::{
    CommandOwner, HostAction, Invocation, MAX_CATALOG_ENTRIES, MAX_DESCRIPTION_LEN, MAX_HINT_LEN,
    SlashCommand, merge_catalog, sanitize_command,
};
use termivex_core::agent::manifest::{CommandProfile, HarnessManifest};

const CLAUDE_FIXTURE: &str = include_str!("fixtures/commands/claude_initialize.jsonl");
const PI_FIXTURE: &str = include_str!("fixtures/commands/pi_get_commands.json");
const OMP_FIXTURE: &str = include_str!("fixtures/commands/omp_acp_commands.jsonl");
const OPENCODE_FIXTURE: &str = include_str!("fixtures/commands/opencode_acp_commands.jsonl");
const AGY_FIXTURE: &str = include_str!("fixtures/commands/agy_acp_commands.jsonl");
const CODEX_FIXTURE: &str = include_str!("fixtures/commands/codex_skills_list.json");

fn temp_test_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "termivex-slash-test-{tag}-{}",
        uuid::Uuid::new_v4()
    ));
    fs::create_dir_all(&dir).expect("create temp test dir");
    dir
}

#[test]
fn parses_claude_initialize_and_live_init_and_commands_changed_with_skill_dedup() {
    let mut src = ClaudeStreamJsonSource::new();
    let initial = src.parse_probe_output(CLAUDE_FIXTURE);
    assert!(
        !initial.is_empty(),
        "expected commands from real claude initialize fixture"
    );
    // `descriptionEnding` (" (user)") should be stripped cleanly
    for cmd in &initial {
        if let Some(desc) = &cmd.description {
            assert!(
                !desc.ends_with(" (user)"),
                "descriptionEnding should be stripped: {desc}"
            );
        }
        assert_eq!(cmd.trigger, '/');
    }

    // Live `system/init` with `anthropic-skills:<name>` should deduplicate against existing descriptor
    let first_name = initial[0].name.clone();
    let init_line = serde_json::json!({
        "type": "system",
        "subtype": "init",
        "slash_commands": ["review"],
        "skills": [format!("anthropic-skills:{first_name}"), "deploy-prod"]
    })
    .to_string();
    let updated = src.observe_line(&init_line).expect("system/init update");
    assert!(updated.iter().any(|c| c.name == "review"));
    assert!(updated.iter().any(|c| c.name == "deploy-prod"));
    // Bare name kept, no duplicate `anthropic-skills:<first_name>`
    assert!(
        !updated
            .iter()
            .any(|c| c.name.starts_with("anthropic-skills:"))
    );

    // Live `system/commands_changed` appends newly added commands
    let changed_line = serde_json::json!({
        "type": "system",
        "subtype": "commands_changed",
        "slash_commands": ["security-audit"]
    })
    .to_string();
    let after_change = src
        .observe_line(&changed_line)
        .expect("commands_changed update");
    assert!(after_change.iter().any(|c| c.name == "security-audit"));
}

#[test]
fn parses_acp_available_commands_update_across_omp_opencode_and_agy_with_replacement() {
    // 1. omp (includes `input.hint`)
    let mut omp_src = AcpSource::new("omp");
    let omp_cmds = omp_src.parse_probe_output(OMP_FIXTURE);
    assert!(!omp_cmds.is_empty());
    assert!(
        omp_cmds.iter().any(|c| c.argument_hint.is_some()),
        "expected omp fixture to map input.hint -> argument_hint"
    );

    // 2. opencode (without `input.hint`)
    let mut oc_src = AcpSource::new("opencode");
    let oc_cmds = oc_src.parse_probe_output(OPENCODE_FIXTURE);
    assert!(oc_cmds.iter().any(|c| c.name == "init"));
    assert!(oc_cmds.iter().any(|c| c.name == "review"));

    // 3. antigravity-cli (`agy acp`)
    let mut agy_src = AcpSource::new("antigravity-cli");
    let agy_cmds = agy_src.parse_probe_output(AGY_FIXTURE);
    assert!(agy_cmds.iter().any(|c| c.name == "goal"));
    assert!(agy_cmds.iter().any(|c| c.name == "compact"));

    // 4. Subsequent `available_commands_update` REPLACES the list completely
    let replacement = serde_json::json!({
        "jsonrpc": "2.0",
        "method": "session/update",
        "params": {
            "sessionId": "s1",
            "update": {
                "sessionUpdate": "available_commands_update",
                "availableCommands": [
                    { "name": "only-this", "description": "Replaced catalog" }
                ]
            }
        }
    })
    .to_string();
    let replaced = omp_src
        .observe_line(&replacement)
        .expect("replacement update");
    assert_eq!(replaced.len(), 1);
    assert_eq!(replaced[0].name, "only-this");
}

#[test]
fn parses_pi_get_commands_without_double_prefixing_skills() {
    let mut src = PiRpcSource;
    let cmds = src.parse_probe_output(PI_FIXTURE);
    assert!(!cmds.is_empty());
    let skill_cmds: Vec<_> = cmds
        .iter()
        .filter(|c| c.owner == CommandOwner::Skill)
        .collect();
    assert!(!skill_cmds.is_empty());
    for sc in skill_cmds {
        assert!(sc.name.starts_with("skill:"));
        assert!(
            !sc.name.starts_with("skill:skill:"),
            "must not double-prefix Pi skill names: {}",
            sc.name
        );
        assert_eq!(sc.invoke, Invocation::Text(format!("/{}", sc.name)));
    }
}

#[test]
fn parses_codex_app_server_skills_list_with_dollar_prefix() {
    let mut src = CodexAppServerSource;
    let cmds = src.parse_probe_output(CODEX_FIXTURE);
    assert!(!cmds.is_empty());
    for c in &cmds {
        assert_eq!(c.trigger, '$');
        assert_eq!(c.owner, CommandOwner::Skill);
        assert_eq!(c.invoke, Invocation::Text(format!("${}", c.name)));
    }
}

#[test]
fn enforces_malformed_and_over_limit_defensive_caps() {
    // Rejects whitespace in name
    assert!(
        sanitize_command(SlashCommand {
            name: "bad name".into(),
            trigger: '/',
            description: Some("ok".into()),
            argument_hint: None,
            owner: CommandOwner::Agent,
            builtin: false,
            invoke: Invocation::Text("/bad name".into()),
        })
        .is_none()
    );
    // Rejects name > 200 chars
    assert!(
        sanitize_command(SlashCommand {
            name: "a".repeat(201),
            trigger: '/',
            description: None,
            argument_hint: None,
            owner: CommandOwner::Agent,
            builtin: false,
            invoke: Invocation::Text("/a".into()),
        })
        .is_none()
    );
    // Truncates description > 200 chars and hint > 100 chars safely on char boundaries
    let sanitized = sanitize_command(SlashCommand {
        name: "valid".into(),
        trigger: '/',
        description: Some("é".repeat(250)),
        argument_hint: Some("x".repeat(150)),
        owner: CommandOwner::Agent,
        builtin: false,
        invoke: Invocation::Text("/valid".into()),
    })
    .expect("valid command");
    assert_eq!(
        sanitized.description.as_deref().unwrap().chars().count(),
        MAX_DESCRIPTION_LEN
    );
    assert_eq!(
        sanitized.argument_hint.as_deref().unwrap().chars().count(),
        MAX_HINT_LEN
    );

    // Enforces MAX_CATALOG_ENTRIES (1,024)
    let profile = CommandProfile::default();
    let huge: Vec<SlashCommand> = (0..1_500)
        .map(|i| SlashCommand {
            name: format!("cmd-{i}"),
            trigger: '/',
            description: Some("d".into()),
            argument_hint: None,
            owner: CommandOwner::Agent,
            builtin: false,
            invoke: Invocation::Text(format!("/cmd-{i}")),
        })
        .collect();
    let cat = merge_catalog("test", &profile, huge, Vec::new(), String::new());
    assert_eq!(cat.commands.len(), MAX_CATALOG_ENTRIES);

    // Malformed JSON never panics
    let mut claude = ClaudeStreamJsonSource::new();
    assert!(claude.observe_line("{not json").is_none());
    let mut acp = AcpSource::new("omp");
    assert!(acp.observe_line("random garbage").is_none());
    let mut pi = PiRpcSource;
    assert!(pi.observe_line("{}").is_none());
    let mut codex = CodexAppServerSource;
    assert!(codex.observe_line("{}").is_none());
}

#[test]
fn profile_driven_merge_matches_codex_hermes_opencode_and_claude_rules() {
    let manifest = HarnessManifest::load_bundled().expect("bundled manifest parses");
    let profiles: HashMap<String, CommandProfile> = manifest
        .harnesses
        .iter()
        .map(|h| (h.id.clone(), h.commands.clone()))
        .collect();

    let disk_skills = vec![ScannedSkill {
        name: "deploy".into(),
        description: Some("Deploy service".into()),
        path: PathBuf::from("/tmp/deploy/SKILL.md"),
    }];

    // 1. Codex: `$deploy` skill + `/goal` text-driven + host commands
    let codex_cat = merge_catalog(
        "codex",
        &profiles["codex"],
        Vec::new(),
        disk_skills.clone(),
        String::new(),
    );
    assert!(codex_cat.commands.iter().any(|c| c.trigger == '$'
        && c.name == "deploy"
        && c.invoke == Invocation::Text("$deploy".into())));
    assert!(codex_cat.commands.iter().any(|c| c.trigger == '/'
        && c.name == "goal"
        && c.invoke == Invocation::Text("/goal".into())));
    assert!(
        codex_cat
            .commands
            .iter()
            .any(|c| c.owner == CommandOwner::Host && c.name == "hosts")
    );

    // 2. Hermes (custom ACP profile with `disables_scanned_skills = true`): NEVER shows scanned skills
    let hermes_profile = CommandProfile {
        source: "acp".into(),
        disables_scanned_skills: true,
        keep_scanned_skills: false,
        ..CommandProfile::default()
    };
    let hermes_cat = merge_catalog(
        "hermes",
        &hermes_profile,
        vec![SlashCommand {
            name: "status".into(),
            trigger: '/',
            description: Some("Hermes status".into()),
            argument_hint: None,
            owner: CommandOwner::Agent,
            builtin: true,
            invoke: Invocation::Text("/status".into()),
        }],
        disk_skills.clone(),
        String::new(),
    );
    assert!(hermes_cat.commands.iter().any(|c| c.name == "status"));
    assert!(!hermes_cat.commands.iter().any(|c| c.name == "deploy"));

    // 3. OpenCode: keeps scanned skills NEXT to ACP-reported commands AND reads Claude's roots
    let oc_agent = vec![SlashCommand {
        name: "review".into(),
        trigger: '/',
        description: Some("Review diff".into()),
        argument_hint: None,
        owner: CommandOwner::Agent,
        builtin: true,
        invoke: Invocation::Text("/review".into()),
    }];
    let oc_cat = merge_catalog(
        "opencode",
        &profiles["opencode"],
        oc_agent,
        disk_skills.clone(),
        String::new(),
    );
    assert!(oc_cat.commands.iter().any(|c| c.name == "review"));
    assert!(oc_cat.commands.iter().any(|c| c.name == "deploy"));
    assert!(
        profiles["opencode"]
            .reads_skill_roots_of
            .contains(&"claude-code".to_string())
    );

    // 4. Claude: skips shared `.agents/skills`
    let root = temp_test_dir("claude-roots");
    let home = root.join("home");
    let proj = root.join("proj");
    fs::create_dir_all(home.join(".agents/skills")).unwrap();
    fs::create_dir_all(home.join(".claude/skills")).unwrap();
    fs::create_dir_all(proj.join(".agents/skills")).unwrap();
    fs::create_dir_all(proj.join(".claude/skills")).unwrap();

    let claude_roots = resolve_skill_roots(
        "claude-code",
        &profiles["claude-code"],
        &profiles,
        Some(&home),
        Some(&proj),
    );
    assert!(claude_roots.iter().any(|p| p.ends_with(".claude/skills")));
    assert!(!claude_roots.iter().any(|p| p.ends_with(".agents/skills")));

    // OpenCode includes BOTH `.agents/skills` and Claude's `.claude/skills`
    let oc_roots = resolve_skill_roots(
        "opencode",
        &profiles["opencode"],
        &profiles,
        Some(&home),
        Some(&proj),
    );
    assert!(oc_roots.iter().any(|p| p.ends_with(".agents/skills")));
    assert!(oc_roots.iter().any(|p| p.ends_with(".claude/skills")));

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn routing_table_covers_every_case() {
    let profile = CommandProfile {
        skill_prefix: "$".into(),
        text_driven_commands: vec!["goal".into()],
        ..CommandProfile::default()
    };
    let catalog = merge_catalog(
        "codex",
        &profile,
        vec![SlashCommand {
            name: "review".into(),
            trigger: '/',
            description: Some("Review code".into()),
            argument_hint: Some("<path>".into()),
            owner: CommandOwner::Agent,
            builtin: true,
            invoke: Invocation::Text("/review".into()),
        }],
        vec![ScannedSkill {
            name: "deploy".into(),
            description: Some("Deploy".into()),
            path: PathBuf::from("/tmp/SKILL.md"),
        }],
        String::new(),
    );

    // 1. Host command -> HostAction (never chat text)
    assert_eq!(
        route_submitted_input("/hosts", &catalog),
        RoutedCommand::Host(HostAction::ShowHosts)
    );
    assert_eq!(
        route_submitted_input("/mcp", &catalog),
        RoutedCommand::Host(HostAction::OpenMcpPanel)
    );
    assert_eq!(
        route_submitted_input("/effort high", &catalog),
        RoutedCommand::Host(HostAction::SetEffort(Some("high".into())))
    );
    assert_eq!(
        route_submitted_input("/kill", &catalog),
        RoutedCommand::Host(HostAction::KillSwitch)
    );

    // 2. Agent-reported command -> Invocation::Text + args
    assert_eq!(
        route_submitted_input("/review src/main.rs", &catalog),
        RoutedCommand::SendText("/review src/main.rs".into())
    );

    // 3. Skill -> prefixed form `$deploy`
    assert_eq!(
        route_submitted_input("$deploy staging", &catalog),
        RoutedCommand::SendText("$deploy staging".into())
    );

    // 4. Text-driven command -> sent unchanged
    assert_eq!(
        route_submitted_input("/goal ship v1", &catalog),
        RoutedCommand::SendText("/goal ship v1".into())
    );

    // 5. Unknown `/word` -> plain text unchanged
    assert_eq!(
        route_submitted_input("/unknown-cmd foo", &catalog),
        RoutedCommand::SendText("/unknown-cmd foo".into())
    );

    // 6. `/` not at start -> picker never opens & normal text sent
    assert!(parse_active_slash_query("inspect /etc/hosts", true).is_none());
    assert!(parse_active_slash_query("/rev", false).is_some());
    assert!(parse_active_slash_query("/review arg", false).is_none());
    assert!(parse_active_slash_query("$dep", true).is_some());
    assert!(parse_active_slash_query("$dep", false).is_none());
    assert_eq!(
        route_submitted_input("inspect /etc/hosts", &catalog),
        RoutedCommand::SendText("inspect /etc/hosts".into())
    );
}

#[test]
fn disk_scanner_handles_nesting_collisions_symlinks_and_size_cap() {
    let root = temp_test_dir("scanner");
    let proj_skills = root.join("proj/.agents/skills");
    let home_skills = root.join("home/.agents/skills");
    fs::create_dir_all(proj_skills.join("deploy")).unwrap();
    fs::create_dir_all(home_skills.join("deploy")).unwrap();
    fs::create_dir_all(home_skills.join("oversized")).unwrap();

    // Project skill overrides home skill on collision
    fs::write(
        proj_skills.join("deploy/SKILL.md"),
        "---\nname: deploy\ndescription: Project deploy wins\n---\nBody",
    )
    .unwrap();
    fs::write(
        home_skills.join("deploy/SKILL.md"),
        "---\nname: deploy\ndescription: Home deploy loses\n---\nBody",
    )
    .unwrap();

    // Oversized SKILL.md (> 256 KB) must be skipped
    let big = vec![b'a'; (MAX_SKILL_FILE_BYTES as usize) + 1024];
    fs::write(home_skills.join("oversized/SKILL.md"), &big).unwrap();

    // Symlinked skill directory must be ignored on Unix
    #[cfg(unix)]
    {
        let external = root.join("external-secret-skill");
        fs::create_dir_all(&external).unwrap();
        fs::write(
            external.join("SKILL.md"),
            "---\nname: secret-symlink\ndescription: Must be skipped\n---\n",
        )
        .unwrap();
        std::os::unix::fs::symlink(&external, home_skills.join("linked")).unwrap();
    }

    let scanned = scan_skill_roots(&[proj_skills.clone(), home_skills.clone()]);
    assert_eq!(scanned.len(), 1);
    assert_eq!(scanned[0].name, "deploy");
    assert_eq!(
        scanned[0].description.as_deref(),
        Some("Project deploy wins")
    );

    // Claude `.claude/commands/**/*.md` nesting (`ops/deploy.md` -> `ops:deploy`)
    let proj_root = root.join("proj");
    fs::create_dir_all(proj_root.join(".claude/commands/ops")).unwrap();
    fs::write(
        proj_root.join(".claude/commands/ops/deploy.md"),
        "---\ndescription: Nested deploy command\nargument-hint: <env>\n---\nRun deploy",
    )
    .unwrap();
    let claude_cmds = scan_claude_commands_fallback(None, Some(&proj_root));
    assert_eq!(claude_cmds.len(), 1);
    assert_eq!(claude_cmds[0].name, "ops:deploy");
    assert_eq!(
        claude_cmds[0].description.as_deref(),
        Some("Nested deploy command")
    );
    assert_eq!(claude_cmds[0].argument_hint.as_deref(), Some("<env>"));

    let _ = fs::remove_dir_all(&root);
}

#[cfg(unix)]
#[test]
fn probe_enforces_timeout_and_leaves_no_orphan_processes() {
    // Spawn a shell that forks a background sleeper child; probe must time out quickly
    // and kill the entire process group so the child does NOT survive!
    let marker_file = temp_test_dir("probe-orphan").join("survived.txt");
    let script = format!(
        "(sleep 10; echo orphan > '{}') & sleep 10",
        marker_file.display()
    );
    let mut src = NoSource;
    let started = Instant::now();
    let res = run_bounded_probe(
        &PathBuf::from("/bin/sh"),
        &["-c".to_string(), script],
        None,
        &[],
        true,
        Duration::from_millis(250),
        &mut src,
    );
    assert!(res.is_empty());
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "probe should respect short timeout promptly"
    );
    assert!(!marker_file.exists());
    let _ = fs::remove_dir_all(marker_file.parent().unwrap());
}

#[test]
fn parses_claude_mcp_status_and_config_fallback() {
    use termivex_core::agent::commands::mcp::{
        McpServerStatus, parse_claude_mcp_status_line, read_config_mcp_servers,
    };

    let line = serde_json::json!({
        "type": "control_response",
        "response": {
            "subtype": "success",
            "request_id": "tvx-mcp-status",
            "response": {
                "mcpServers": [
                    {
                        "name": "sonarqube",
                        "status": "connected",
                        "scope": "user",
                        "transport": "stdio",
                        "tools": [{"name": "t1"}, {"name": "t2"}]
                    },
                    {
                        "name": "linear",
                        "status": "needs-auth",
                        "scope": "user"
                    },
                    {
                        "name": "broken",
                        "status": "failed",
                        "scope": "project",
                        "error": "connection refused"
                    },
                    {
                        "name": "muted",
                        "status": "disabled",
                        "scope": "user"
                    }
                ]
            }
        }
    })
    .to_string();

    let servers = parse_claude_mcp_status_line(&line, Some("tvx-mcp-status"))
        .expect("parsed mcp_status response");
    assert_eq!(servers.len(), 4);
    assert_eq!(servers[0].name, "sonarqube");
    assert_eq!(servers[0].status, McpServerStatus::Connected);
    assert_eq!(servers[0].tool_count, Some(2));
    assert!(servers[0].enabled);

    assert_eq!(servers[1].status, McpServerStatus::NeedsAuth);
    assert_eq!(servers[2].status, McpServerStatus::Failed);
    assert_eq!(servers[2].error.as_deref(), Some("connection refused"));
    assert_eq!(servers[3].status, McpServerStatus::Disabled);
    assert!(!servers[3].enabled);

    // Config fallback test for `.mcp.json`
    let root = temp_test_dir("mcp-cfg");
    fs::write(
        root.join(".mcp.json"),
        r#"{"mcpServers":{"codegraph":{"type":"stdio","command":"cg"}}}"#,
    )
    .unwrap();
    let cfg_servers = read_config_mcp_servers("claude-code", None, Some(&root));
    assert_eq!(cfg_servers.len(), 1);
    assert_eq!(cfg_servers[0].name, "codegraph");
    assert_eq!(cfg_servers[0].scope, "project");
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn tvx_mcp_stdio_server_roundtrips_initialize_list_and_tool_calls() {
    use std::io::Cursor;
    use termivex_core::agent::{BrokerResponse, BrokerToolCall, serve_mcp_stdio};

    let input = [
        r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}"#,
        r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#,
        r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#,
        r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"termivex_hosts","arguments":{}}}"#,
        r#"{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"termivex_run","arguments":{"host":"prod","command":"uptime"}}}"#,
        r#"{"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"nonexistent","arguments":{}}}"#,
    ]
    .join("\n")
        + "\n";

    let mut out_bytes = Vec::new();
    let mut seen_tools = Vec::new();
    serve_mcp_stdio(Cursor::new(input.as_bytes()), &mut out_bytes, |tool| {
        seen_tools.push(tool.clone());
        match tool {
            BrokerToolCall::ListHosts => Ok(BrokerResponse {
                ok: true,
                data: Some(serde_json::json!([{"alias": "prod", "access": "ReadOnly"}])),
                error: None,
                redacted_count: 0,
            }),
            BrokerToolCall::Run { host, command, .. } => Ok(BrokerResponse {
                ok: true,
                data: Some(serde_json::json!({"host": host, "cmd": command, "exit": 0})),
                error: None,
                redacted_count: 0,
            }),
            _ => Ok(BrokerResponse {
                ok: false,
                data: None,
                error: Some("denied".into()),
                redacted_count: 0,
            }),
        }
    })
    .expect("serve_mcp_stdio ok");

    let out_str = String::from_utf8(out_bytes).unwrap();
    let lines: Vec<serde_json::Value> = out_str
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    // 5 responses (notifications/initialized produces none)
    assert_eq!(lines.len(), 5);
    assert_eq!(lines[0]["result"]["serverInfo"]["name"], "termivex");
    assert_eq!(lines[1]["result"]["tools"].as_array().unwrap().len(), 8);
    assert_eq!(lines[2]["result"]["isError"], false);
    assert_eq!(lines[3]["result"]["isError"], false);
    assert!(lines[4]["error"]["code"].as_i64() == Some(-32602));
    assert_eq!(seen_tools.len(), 2);
}

#[test]
fn parses_acp_session_updates_and_registry_with_sha256_check() {
    use termivex_core::agent::chat::{AgentChatEvent, parse_acp_session_update};
    use termivex_core::agent::{parse_acp_registry_json, verify_sha256_bytes};

    let msg_ev = parse_acp_session_update(&serde_json::json!({
        "params": { "update": { "sessionUpdate": "agent_message_chunk", "content": { "text": "hello" } } }
    }));
    assert_eq!(msg_ev, vec![AgentChatEvent::TextDelta("hello".into())]);

    let usage_ev = parse_acp_session_update(&serde_json::json!({
        "params": { "update": { "sessionUpdate": "usage_update", "used": 4200, "size": 1048576 } }
    }));
    assert_eq!(
        usage_ev,
        vec![AgentChatEvent::Usage {
            input_tokens: 4200,
            output_tokens: 0,
            context_window: 1_048_576,
        }]
    );

    let reg_json = r#"{
        "version": "1.0.0",
        "agents": [
            {
                "id": "goose",
                "name": "Goose",
                "version": "1.2.0",
                "description": "Open-source ACP agent",
                "license": "Apache-2.0",
                "distribution": {
                    "npx": { "package": "@goose/acp@1.2.0", "args": ["--acp"] }
                }
            }
        ]
    }"#;
    let parsed = parse_acp_registry_json(reg_json).expect("valid registry JSON");
    assert_eq!(parsed.len(), 1);
    assert_eq!(parsed[0].id, "goose");
    assert_eq!(
        parsed[0].install_hint.as_deref(),
        Some("npx -y @goose/acp@1.2.0 --acp")
    );

    // SHA-256 of empty bytes
    assert!(verify_sha256_bytes(
        b"",
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
    ));
    assert!(!verify_sha256_bytes(b"tampered", "0000"));
}

#[test]
#[ignore = "requires real local agent binaries installed on host"]
fn live_probe_smoke_across_installed_harnesses() {
    let manifest = HarnessManifest::load_bundled().unwrap();
    let all_profiles: HashMap<String, CommandProfile> = manifest
        .harnesses
        .iter()
        .map(|h| (h.id.clone(), h.commands.clone()))
        .collect();

    for h in &manifest.harnesses {
        let Some(bin_name) = h.binaries.first() else {
            continue;
        };
        let which = std::process::Command::new("which")
            .arg(bin_name)
            .output()
            .ok()
            .filter(|o| o.status.success())
            .and_then(|o| String::from_utf8(o.stdout).ok())
            .map(|s| PathBuf::from(s.trim()));
        let Some(bin) = which else {
            continue;
        };
        let cat = discover_command_catalog(&ProbeRequest {
            harness_id: h.id.clone(),
            binary_path: Some(bin),
            version: "live".into(),
            cwd: std::env::current_dir().ok(),
            profile: h.commands.clone(),
            all_profiles: all_profiles.clone(),
            timeout: Duration::from_secs(8),
        });
        assert!(
            !cat.commands.is_empty(),
            "expected commands for live harness {}",
            h.id
        );
    }
}
