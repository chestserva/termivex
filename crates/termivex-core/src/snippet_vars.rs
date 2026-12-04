//! Pure template variable parser & renderer for Command Snippets (`{{var}}` and `{{var:default}}`).

use std::collections::{HashMap, HashSet};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SnippetVariable {
    pub name: String,
    pub default_value: Option<String>,
}

/// Extract unique `{{name}}` and `{{name:default}}` placeholders in first-seen order.
pub fn extract_snippet_variables(template: &str) -> Vec<SnippetVariable> {
    let mut vars = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    let bytes = template.as_bytes();
    let mut i = 0;

    while i + 3 < bytes.len() {
        if bytes[i] == b'{'
            && bytes[i + 1] == b'{'
            && let Some(rel_end) = template[i + 2..].find("}}")
        {
            let inner = template[i + 2..i + 2 + rel_end].trim();
            if let Some((raw_name, raw_default)) = inner.split_once(':') {
                let name = raw_name.trim();
                if is_valid_var_name(name) && seen.insert(name.to_string()) {
                    vars.push(SnippetVariable {
                        name: name.to_string(),
                        default_value: Some(raw_default.trim().to_string()),
                    });
                }
            } else if is_valid_var_name(inner) && seen.insert(inner.to_string()) {
                vars.push(SnippetVariable {
                    name: inner.to_string(),
                    default_value: None,
                });
            }
            i = i + 2 + rel_end + 2;
            continue;
        }
        i += 1;
    }

    vars
}

/// Render `template`, replacing every valid `{{name}}` / `{{name:default}}` with the
/// caller-supplied value (falling back to the inline default, or leaving unchanged if absent).
pub fn render_snippet_template(template: &str, values: &HashMap<String, String>) -> String {
    let mut out = String::with_capacity(template.len());
    let mut i = 0;
    let bytes = template.as_bytes();

    while i < bytes.len() {
        if i + 3 < bytes.len()
            && bytes[i] == b'{'
            && bytes[i + 1] == b'{'
            && let Some(rel_end) = template[i + 2..].find("}}")
        {
            let inner = template[i + 2..i + 2 + rel_end].trim();
            let (name, default_val) = match inner.split_once(':') {
                Some((n, d)) => (n.trim(), Some(d.trim())),
                None => (inner, None),
            };
            if is_valid_var_name(name) {
                if let Some(v) = values.get(name) {
                    out.push_str(v);
                } else if let Some(d) = default_val {
                    out.push_str(d);
                }
                i = i + 2 + rel_end + 2;
                continue;
            }
        }
        let ch = template[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }

    out
}

fn is_valid_var_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_deduplicated_variables_with_defaults_in_order() {
        let cmd = "git checkout {{branch:main}} && git pull origin {{branch}} && systemctl restart {{service}}";
        let vars = extract_snippet_variables(cmd);
        assert_eq!(
            vars,
            vec![
                SnippetVariable {
                    name: "branch".into(),
                    default_value: Some("main".into()),
                },
                SnippetVariable {
                    name: "service".into(),
                    default_value: None,
                },
            ]
        );
    }

    #[test]
    fn renders_values_and_falls_back_to_inline_defaults() {
        let cmd =
            "docker compose -f {{file:docker-compose.yml}} pull {{service}} && echo {{service}}";
        let mut vals = HashMap::new();
        vals.insert("service".into(), "api".into());
        assert_eq!(
            render_snippet_template(cmd, &vals),
            "docker compose -f docker-compose.yml pull api && echo api"
        );

        vals.insert("file".into(), "prod.yml".into());
        assert_eq!(
            render_snippet_template(cmd, &vals),
            "docker compose -f prod.yml pull api && echo api"
        );
    }

    #[test]
    fn ignores_malformed_or_go_template_braces() {
        // Docker Go template like `{{json .}}` has a space -> must NOT be treated as a snippet variable!
        let cmd = "docker ps --format '{{json .}}' | grep {{filter}}";
        let vars = extract_snippet_variables(cmd);
        assert_eq!(vars.len(), 1);
        assert_eq!(vars[0].name, "filter");

        let mut vals = HashMap::new();
        vals.insert("filter".into(), "nginx".into());
        assert_eq!(
            render_snippet_template(cmd, &vals),
            "docker ps --format '{{json .}}' | grep nginx"
        );
    }
}
