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
        r#"TAG='TERMIVEX_SESSION={session_tag}'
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
        cmd.creation_flags(0x08000000);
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
        assert_eq!(unc_to_linux(r"C:\Users"), None);
    }
}
