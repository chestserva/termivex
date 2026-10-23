//! Is a local tab currently running a nested `ssh` / `wsl`? Then its folder isn't local
//! any more and the Files panel must switch off (spec: "Nested sessions disable Files").

/// Lower-cased exe names of every process below `root_pid` (children, grandchildren, ...).
#[cfg(windows)]
pub fn descendant_names(root_pid: u32) -> Vec<String> {
    use std::collections::HashMap;
    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
        TH32CS_SNAPPROCESS,
    };

    // pid -> (parent pid, exe name), from one consistent snapshot
    let mut procs: HashMap<u32, (u32, String)> = HashMap::new();
    unsafe {
        let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snapshot == INVALID_HANDLE_VALUE {
            return Vec::new();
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

#[cfg(not(windows))]
pub fn descendant_names(_root_pid: u32) -> Vec<String> {
    Vec::new()
}

/// `Some("ssh")` / `Some("wsl")` when that program runs anywhere under the tab's shell.
pub fn nested_program(root_pid: u32) -> Option<String> {
    let names = descendant_names(root_pid);
    if names.iter().any(|n| n == "ssh.exe") {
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

        assert!(names.iter().any(|n| n == "ping.exe"), "descendants: {names:?}");
        assert_eq!(nested, None);
    }
}
