//! Is a local tab currently running a nested `ssh` / `wsl`? Then its folder isn't local
//! any more and the Files panel must switch off (spec: "Nested sessions disable Files").

use std::collections::HashMap;

/// pid -> (parent pid, lower-cased exe name), from one consistent snapshot.
#[cfg(windows)]
fn process_table() -> HashMap<u32, (u32, String)> {
    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
        TH32CS_SNAPPROCESS,
    };

    let mut procs: HashMap<u32, (u32, String)> = HashMap::new();
    unsafe {
        let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snapshot == INVALID_HANDLE_VALUE {
            return procs;
        }
        let mut entry: PROCESSENTRY32W = std::mem::zeroed();
        entry.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
        if Process32FirstW(snapshot, &mut entry) != 0 {
            loop {
                let len = entry
                    .szExeFile
                    .iter()
                    .position(|&c| c == 0)
                    .unwrap_or(entry.szExeFile.len());
                let name = String::from_utf16_lossy(&entry.szExeFile[..len]).to_lowercase();
                procs.insert(entry.th32ProcessID, (entry.th32ParentProcessID, name));
                if Process32NextW(snapshot, &mut entry) == 0 {
                    break;
                }
            }
        }
        CloseHandle(snapshot);
    }
    procs
}

#[cfg(not(windows))]
fn process_table() -> HashMap<u32, (u32, String)> {
    let mut procs = HashMap::new();
    let Ok(entries) = std::fs::read_dir("/proc") else {
        return procs;
    };
    for entry in entries.flatten() {
        let Some(pid) = entry.file_name().to_str().and_then(|n| n.parse::<u32>().ok()) else {
            continue;
        };
        let Ok(stat) = std::fs::read_to_string(entry.path().join("stat")) else {
            continue;
        };
        // "pid (comm) state ppid ...": comm may contain spaces, so split around the parens
        let (Some(open), Some(close)) = (stat.find('('), stat.rfind(')')) else {
            continue;
        };
        let ppid = stat[close + 1..]
            .split_whitespace()
            .nth(1)
            .and_then(|p| p.parse::<u32>().ok());
        if let Some(ppid) = ppid {
            procs.insert(pid, (ppid, stat[open + 1..close].to_lowercase()));
        }
    }
    procs
}

/// The folder a process is in. On Linux a shell's `cd` changes this, so tabs need no prompt hook.
#[cfg(target_os = "linux")]
pub fn process_cwd(pid: u32) -> Option<String> {
    std::fs::read_link(format!("/proc/{pid}/cwd"))
        .ok()
        .map(|p| p.to_string_lossy().to_string())
}

#[cfg(not(target_os = "linux"))]
pub fn process_cwd(_pid: u32) -> Option<String> {
    None
}

/// Exe names of the processes started directly by `parent_pid`.
pub fn child_names(parent_pid: u32) -> Vec<String> {
    process_table()
        .into_iter()
        // pid != parent guards against the System Idle Process (0 -> 0) loop
        .filter(|(pid, (ppid, _))| *ppid == parent_pid && *pid != parent_pid)
        .map(|(_, (_, name))| name)
        .collect()
}

/// Exe names of every process below `root_pid` (children, grandchildren, ...).
pub fn descendant_names(root_pid: u32) -> Vec<String> {
    let procs = process_table();
    let mut names = Vec::new();
    let mut frontier = vec![root_pid];
    while let Some(parent) = frontier.pop() {
        for (&pid, (ppid, name)) in &procs {
            // pid != parent guards against the System Idle Process (0 -> 0) loop
            if *ppid == parent && pid != parent && pid != root_pid {
                names.push(name.clone());
                frontier.push(pid);
            }
        }
    }
    names
}

/// `Some("ssh")` / `Some("wsl")` when the user typed that program into the tab's shell,
/// i.e. it runs as a *direct* child. Tools that use ssh internally (git push/fetch over
/// SSH: git.exe -> ssh.exe) are grandchildren and don't count.
pub fn nested_program(shell_pid: u32) -> Option<String> {
    let names = child_names(shell_pid);
    if names.iter().any(|n| n == "ssh.exe" || n == "ssh") {
        Some("ssh".to_string())
    } else if names.iter().any(|n| n == "wsl.exe") {
        Some("wsl".to_string())
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The folder lookup and child listing behind Files on Linux.
    #[cfg(target_os = "linux")]
    #[test]
    fn linux_reads_children_and_folder_from_proc() {
        let mut child = std::process::Command::new("sh")
            .args(["-c", "sleep 3; true"])
            .current_dir("/usr")
            .spawn()
            .expect("spawn sh");
        std::thread::sleep(std::time::Duration::from_millis(300));
        let names = child_names(child.id());
        let cwd = process_cwd(child.id());
        let nested = nested_program(child.id());
        let _ = child.kill();
        assert!(names.iter().any(|n| n == "sleep"), "children: {names:?}");
        assert_eq!(cwd.as_deref(), Some("/usr"));
        assert_eq!(nested, None);
    }

    /// Final review #10: typing `ssh` makes ssh.exe a direct child of the shell (nested);
    /// `git push` runs ssh.exe as a grandchild (git -> ssh) and must not disable Files.
    #[cfg(windows)]
    #[test]
    fn only_a_direct_ssh_child_counts_as_nested() {
        let ssh = "ssh.exe -o BatchMode=yes -o ConnectTimeout=8 user@192.0.2.1";
        let mut typed = std::process::Command::new("cmd.exe")
            .args(["/c", ssh])
            .spawn()
            .expect("spawn typed ssh");
        let mut via_tool = std::process::Command::new("cmd.exe")
            .args(["/c", &format!("cmd.exe /c {ssh}")])
            .spawn()
            .expect("spawn ssh via another program");
        std::thread::sleep(std::time::Duration::from_millis(1200));

        let typed_nested = nested_program(typed.id());
        let tool_nested = nested_program(via_tool.id());
        let tool_children = child_names(via_tool.id());
        let _ = typed.kill();
        let _ = via_tool.kill();
        // the inner processes outlive cmd /c; clean them up by name is not safe, they exit on timeout

        assert_eq!(typed_nested.as_deref(), Some("ssh"));
        assert_eq!(
            tool_nested, None,
            "grandchild ssh (like git push) is not nested"
        );
        assert_eq!(tool_children, vec!["cmd.exe".to_string()]);
    }

    #[cfg(windows)]
    #[test]
    fn detects_child_program() {
        let mut child = std::process::Command::new("cmd.exe")
            .args(["/c", "ping -n 4 127.0.0.1 >nul"])
            .spawn()
            .expect("spawn cmd.exe");
        std::thread::sleep(std::time::Duration::from_millis(700));

        let names = descendant_names(child.id());
        let nested = nested_program(child.id());
        let _ = child.kill();

        assert!(
            names.iter().any(|n| n == "ping.exe"),
            "descendants: {names:?}"
        );
        assert_eq!(nested, None);
    }
}
