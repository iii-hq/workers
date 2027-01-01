//! An emulator as a process of this machine: its ports, its log, its end.

use std::net::TcpListener;
use std::path::Path;
use std::time::Duration;

/// Console ports of our emulators. Below them (5554 to 5584) is where Android
/// Studio's are, and where everybody's adb server looks for more.
pub const PORTS: std::ops::RangeInclusive<u16> = 5586..=5680;

pub fn open_log(path: &Path) -> Result<std::fs::File, String> {
    path.parent()
        .map_or(Ok(()), std::fs::create_dir_all)
        .and_then(|()| std::fs::File::create(path))
        .map_err(|e| format!("emulator log: {e}"))
}

/// A console port nobody listens on; the emulator takes the one after it too.
pub fn free_port(used: &[u16]) -> Option<u16> {
    PORTS.step_by(2).find(|port| {
        // 5601 is where Android Wear's tools connect.
        *port != 5600
            && !used.contains(port)
            && [*port, port + 1]
                .iter()
                .all(|p| TcpListener::bind(("127.0.0.1", *p)).is_ok())
    })
}

pub fn signal(pid: u32, signal: i32) -> bool {
    // SAFETY: plain kill(2).
    unsafe { libc::kill(pid as i32, signal) == 0 }
}

pub fn is_alive(pid: u32) -> bool {
    pid > 1 && signal(pid, 0)
}

pub async fn gone_within(pid: u32, limit: Duration) -> bool {
    let began = tokio::time::Instant::now();
    while is_alive(pid) {
        if began.elapsed() > limit {
            return false;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    true
}

/// Why an emulator ended before Android came up, from what it wrote.
pub fn why(log: &str) -> String {
    let has = |words: &str| log.contains(words);
    if has("same AVD") {
        return "it runs already, started by another program such as Android Studio; close it there"
            .into();
    }
    if has("Not enough space") || has("Not enough disk space") {
        return "there is not enough room on the disk to start it".into();
    }
    if has("/dev/kvm") || has("requires hardware acceleration") {
        return "this machine does not let the emulator use its processor directly. On Linux: \
                sudo usermod -aG kvm $USER, then sign in again"
            .into();
    }
    let last = log
        .lines()
        .map(str::trim)
        .rfind(|l| ["FATAL", "ERROR", "PANIC"].iter().any(|w| l.starts_with(w)));
    match last {
        Some(line) => format!("the emulator ended: {line}"),
        None => "the emulator ended before Android came up; its log is in data_dir/logs".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn why_a_start_failed_is_told_in_words() {
        let already = "FATAL        | Running multiple emulators with the same AVD is an experimental feature.\n";
        assert!(why(already).contains("runs already"));
        let full = "ERROR        | Not enough space to create userdata partition.\n";
        assert!(why(full).contains("room on the disk"));
        let kvm = "ERROR        | x86_64 emulation currently requires hardware acceleration!\n";
        assert!(why(kvm).contains("kvm"));
        let other = "INFO         | hello\nPANIC: Broken AVD system path.\nINFO | bye\n";
        assert_eq!(
            why(other),
            "the emulator ended: PANIC: Broken AVD system path."
        );
        assert!(why("").contains("log"));
    }

    #[test]
    fn ports_are_ours_and_free() {
        let first = free_port(&[]).unwrap();
        assert!(PORTS.contains(&first) && first.is_multiple_of(2));
        let listening = TcpListener::bind(("127.0.0.1", first + 1)).unwrap();
        let second = free_port(&[]).unwrap();
        assert_ne!(first, second, "its second port is taken");
        drop(listening);
        assert_ne!(free_port(&[first]), Some(first));
    }
}
