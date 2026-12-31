//! Reads how busy the server of a session is, without installing anything on it.

use anyhow::Result;
use serde::Serialize;

use crate::{exec, session::Session};

/// Exits with 3 where there is no Linux style /proc.
const SCRIPT: &str = concat!(
    "exec 2>/dev/null; LC_ALL=C; export LC_ALL; ",
    "[ -r /proc/stat ] && [ -r /proc/uptime ] && [ -r /proc/meminfo ] || exit 3; ",
    "read -r a b < /proc/uptime; echo \"up $a\"; ",
    "read -r a < /proc/stat; echo \"$a\"; ",
    "while read -r a b c; do case $a in ",
    "MemTotal:|MemFree:|MemAvailable:|Buffers:|Cached:) echo \"$a $b\" ;; esac; done < /proc/meminfo; ",
    "while read -r a; do case $a in *:*) echo \"net $a\" ;; esac; done < /proc/net/dev; ",
    "df -kP / | while read -r a; do echo \"disk $a\"; done; exit 0",
);

/// Counters since the server started. The page compares two of them. Sizes are in bytes.
#[derive(Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Load {
    uptime: f64,
    cpu_busy: u64,
    cpu_total: u64,
    memory_used: u64,
    memory_total: u64,
    received: u64,
    sent: u64,
    disk_used: u64,
    disk_total: u64,
}

/// `None` means this server cannot tell, so there is no use in asking again.
pub async fn read(session: &Session) -> Result<Option<Load>> {
    let (code, text) = exec::run(session, SCRIPT).await?;
    Ok(if code == Some(0) { parse(&text) } else { None })
}

/// Traffic of these also passes a real interface, or never leaves the server.
fn is_virtual(interface: &str) -> bool {
    interface == "lo"
        || ["veth", "docker", "br-", "virbr"]
            .iter()
            .any(|start| interface.starts_with(start))
}

fn numbers(text: &str) -> Vec<u64> {
    text.split_whitespace().map_while(|n| n.parse().ok()).collect()
}

fn parse(text: &str) -> Option<Load> {
    let mut load = Load::default();
    let (mut available, mut spare) = (None, 0);
    for line in text.lines() {
        let Some((key, rest)) = line.split_once(' ') else { continue };
        match key {
            "up" => load.uptime = rest.trim().parse().ok()?,
            "cpu" => {
                // user nice system idle iowait irq softirq steal. Guest time is part of user.
                let times = numbers(rest);
                load.cpu_total = times.iter().take(8).sum();
                load.cpu_busy = load.cpu_total - times.iter().skip(3).take(2).sum::<u64>();
            }
            "net" => {
                let Some((interface, counts)) = rest.rsplit_once(':') else { continue };
                let counts = numbers(counts);
                if !is_virtual(interface.trim()) && counts.len() > 8 {
                    load.received += counts[0];
                    load.sent += counts[8];
                }
            }
            "disk" => {
                // From the right, since the name of the device may hold spaces.
                let parts: Vec<&str> = rest.split_whitespace().rev().collect();
                if let [_, _, free, used, ..] = parts[..] {
                    if let (Ok(free), Ok(used)) = (free.parse::<u64>(), used.parse::<u64>()) {
                        load.disk_used = used * 1024;
                        load.disk_total = (used + free) * 1024;
                    }
                }
            }
            _ => {
                let Some(size) = numbers(rest).first().map(|kb| kb * 1024) else { continue };
                match key {
                    "MemTotal:" => load.memory_total = size,
                    "MemAvailable:" => available = Some(size),
                    // Kernels before 3.14 do not work out what is available.
                    "MemFree:" | "Buffers:" | "Cached:" => spare += size,
                    _ => {}
                }
            }
        }
    }
    load.memory_used = load.memory_total.saturating_sub(available.unwrap_or(spare));
    (load.cpu_total > 0 && load.memory_total > 0).then_some(load)
}

#[cfg(test)]
mod tests {
    use super::*;

    const ANSWER: &str = "up 100.50\ncpu  10 20 30 400 50 6 7 8 9 9\nMemTotal: 1000\nMemFree: 100\n\
        MemAvailable: 600\nBuffers: 50\nCached: 200\nnet lo: 5 0 0 0 0 0 0 0 5 0 0 0 0 0 0 0\n\
        net eth0:1000 1 0 0 0 0 0 0 2000 1 0 0 0 0 0 0\nnet veth12: 7 0 0 0 0 0 0 0 7 0 0 0 0 0 0 0\n\
        disk Filesystem 1024-blocks Used Available Capacity Mounted on\n\
        disk /dev/my disk 1000 300 600 34% /\n";

    #[test]
    fn script_survives_quoting_by_any_login_shell() {
        assert!(!SCRIPT.contains(['\'', '\n', '!']));
    }

    #[test]
    fn reads_an_answer() {
        let expected = Load {
            uptime: 100.5,
            cpu_busy: 81,
            cpu_total: 531,
            memory_used: 400 * 1024,
            memory_total: 1000 * 1024,
            received: 1000,
            sent: 2000,
            disk_used: 300 * 1024,
            disk_total: 900 * 1024,
        };
        assert_eq!(parse(ANSWER), Some(expected));
    }

    #[test]
    fn old_kernels_do_not_tell_what_is_available() {
        let old = ANSWER.replace("MemAvailable: 600\n", "");
        assert_eq!(parse(&old).unwrap().memory_used, 650 * 1024);
    }

    #[test]
    fn nonsense_is_no_answer() {
        assert_eq!(parse(""), None);
        assert_eq!(parse("Welcome to the router\n"), None);
    }
}
