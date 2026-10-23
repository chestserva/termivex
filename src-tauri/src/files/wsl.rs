//! WSL tabs: files are reached from Windows through `\\wsl.localhost\<distro>\...`, and the
//! tab's folder is found by scanning `/proc` for the `TERMINUX_SESSION` tag set at spawn.

use super::files_err;
use crate::error::{AppError, AppResult};

const UNC_PREFIXES: [&str; 2] = [r"\\wsl.localhost\", r"\\wsl$\"];

#[derive(Debug, Clone)]
pub struct WslCwd {
    pub distro: String,
    pub cwd: String,
    pub home: String,
}

pub fn linux_to_unc(distro: &str, linux_path: &str) -> String {
    let rest = linux_path.trim_start_matches('/').replace('/', "\\");
    format!(r"\\wsl.localhost\{distro}\{rest}")
}

pub fn unc_to_linux(unc: &str) -> Option<(String, String)> {
    let rest = UNC_PREFIXES.iter().find_map(|p| {
        unc.get(..p.len())
            .filter(|head| head.eq_ignore_ascii_case(p))
            .map(|_| &unc[p.len()..])
    })?;
    let (distro, path) = rest.split_once('\\').unwrap_or((rest, ""));
    if distro.is_empty() {
        return None;
    }
    let linux = format!("/{}", path.trim_end_matches('\\').replace('\\', "/"));
    Some((distro.to_string(), linux))
}

/// Find the tagged tab shell inside the default distro and report its folder.
/// Picks the lowest-PID tagged process whose parent isn't tagged (the tab's shell;
/// programs it started inherit the tag but have a tagged parent).
pub fn wsl_cwd(session_tag: &str) -> AppResult<WslCwd> {
    if session_tag.is_empty()
        || !session_tag
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-')
    {
        return Err(AppError::InvalidInput(format!(
            "Invalid WSL session tag: {session_tag}"
        )));
    }
    let script = format!(
        r#"TAG='TERMINUX_SESSION={session_tag}'
tagged=""
for d in /proc/[0-9]*; do
  if tr '\0' '\n' < "$d/environ" 2>/dev/null | grep -qx "$TAG"; then tagged="$tagged ${{d#/proc/}}"; fi
done
best=""
for pid in $tagged; do
  ppid=$(sed 's/.*) //' "/proc/$pid/stat" 2>/dev/null | cut -d' ' -f2)
  case " $tagged " in *" $ppid "*) continue;; esac
  if [ -z "$best" ] || [ "$pid" -lt "$best" ]; then best=$pid; fi
done
echo "$WSL_DISTRO_NAME"
if [ -n "$best" ]; then readlink "/proc/$best/cwd"; else echo; fi
echo "$HOME""#
    );

    let mut cmd = std::process::Command::new("wsl.exe");
    cmd.args(["-e", "sh", "-c", &script]);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000); // CREATE_NO_WINDOW
    }
    let output = cmd
        .output()
        .map_err(|e| files_err("WSL", format!("Could not run wsl.exe: {e}")))?;
    let stdout = String::from_utf8_lossy(&output.stdout);
    let mut lines = stdout.lines().map(str::trim);
    let distro = lines.next().unwrap_or_default().to_string();
    let cwd = lines.next().unwrap_or_default().to_string();
    let home = lines.next().unwrap_or_default().to_string();
    if distro.is_empty() {
        return Err(files_err("WSL", "Could not read the WSL distro name"));
    }
    Ok(WslCwd {
        distro,
        cwd: if cwd.is_empty() { home.clone() } else { cwd },
        home,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn linux_to_unc_and_back() {
        let unc = linux_to_unc("Ubuntu-24.04", "/home/dev/my app");
        assert_eq!(unc, r"\\wsl.localhost\Ubuntu-24.04\home\dev\my app");
        assert_eq!(
            unc_to_linux(&unc),
            Some(("Ubuntu-24.04".to_string(), "/home/dev/my app".to_string()))
        );

        let root = linux_to_unc("Ubuntu-24.04", "/");
        assert_eq!(root, r"\\wsl.localhost\Ubuntu-24.04\");
        assert_eq!(
            unc_to_linux(&root),
            Some(("Ubuntu-24.04".to_string(), "/".to_string()))
        );
        assert_eq!(unc_to_linux(r"C:\Users"), None);
    }

    #[test]
    #[ignore = "needs WSL installed"]
    fn finds_tagged_shell_cwd() {
        let tag = format!("probe-{}", uuid::Uuid::new_v4());
        let mut child = std::process::Command::new("wsl.exe")
            .args(["--cd", "/usr", "--", "sh", "-c", "sleep 8"])
            .env("TERMINUX_SESSION", &tag)
            .env("WSLENV", "TERMINUX_SESSION")
            .spawn()
            .expect("spawn wsl.exe");
        std::thread::sleep(std::time::Duration::from_secs(2));

        let result = wsl_cwd(&tag);
        let _ = child.kill();
        let found = result.expect("wsl_cwd");
        assert_eq!(found.cwd, "/usr");
        assert!(!found.distro.is_empty());
        assert!(found.home.starts_with('/'));
    }
}
