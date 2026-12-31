//! Reads the sessions of a MobaXterm export (`.mxtsessions`, or the same sections of its `.ini`).

use serde::Serialize;

use crate::ssh::Jump;
use crate::profiles::Profile;
use crate::serial::{FlowKind, ParityKind, SerialOptions};

/// What an import did, for the user to check.
#[derive(Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Report {
    pub added: usize,
    /// Already saved, from an earlier import for example.
    pub existing: usize,
    /// Sessions of a kind that FShell does not have.
    pub skipped: Vec<Remark>,
    /// Imported, but without something that they used.
    pub incomplete: Vec<Remark>,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct Remark {
    pub name: String,
    pub about: &'static str,
}

/// Session ids are `prefix` and a number. `home` replaces the folders that MobaXterm abbreviates.
pub fn parse(text: &str, prefix: &str, home: &str) -> (Vec<Profile>, Report) {
    let mut found = Vec::new();
    let mut report = Report::default();
    let mut inside = false;
    let mut group = String::new();
    for line in text.trim_start_matches('\u{feff}').lines().map(str::trim) {
        if let Some(section) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            inside = section == "Bookmarks" || section.starts_with("Bookmarks_");
            group.clear();
        } else if !inside {
            continue;
        } else if let Some(folder) = line.strip_prefix("SubRep=") {
            let parts = folder.split('\\').map(str::trim).filter(|p| !p.is_empty());
            group = unescape(&parts.collect::<Vec<_>>().join(" / "));
        } else if let Some((name, value)) = split(line) {
            let id = format!("{prefix}-{}", found.len());
            found.extend(session(id, name, &group, value, home, &mut report));
        }
    }
    (found, report)
}

/// `name=#icon#fields#...`. The name may hold a `=` of its own.
fn split(line: &str) -> Option<(String, &str)> {
    line.match_indices('=').find_map(|(at, _)| {
        let (_, fields) = line[at + 1..].trim_start().strip_prefix('#')?.split_once('#')?;
        let fields = fields.split('#').next().unwrap_or_default();
        Some((unescape(line[..at].trim()), fields))
    })
}

fn session(
    id: String,
    name: String,
    group: &str,
    fields: &str,
    home: &str,
    report: &mut Report,
) -> Option<Profile> {
    let fields: Vec<String> = fields.split('%').map(|f| unescape(f.trim())).collect();
    let field = |at: usize| fields.get(at).map(String::as_str).unwrap_or_default();
    let mut profile = Profile {
        id,
        name,
        group: group.into(),
        host: String::new(),
        port: 0,
        user: String::new(),
        key_path: None,
        x11: false,
        has_password: false,
        has_passphrase: false,
        serial: None,
        telnet: false,
        rdp: false,
        vnc: false,
        forwards: Vec::new(),
        jumps: Vec::new(),
    };
    let unsupported = match field(0) {
        // An SFTP session is an SSH one here, where the files sit next to the terminal.
        "0" | "7" if !field(1).is_empty() => {
            profile.host = field(1).into();
            profile.port = field(2).parse().unwrap_or(22);
            let (user, saved_login) = login(field(3));
            profile.user = user;
            // The host may be written as `user@host`.
            if let Some((user, host)) = field(1).split_once('@') {
                let same = profile.user.is_empty() || profile.user == user;
                if same && !user.is_empty() && !host.is_empty() && !host.contains('@') {
                    profile.user = user.into();
                    profile.host = host.into();
                }
            }
            let ssh = field(0) == "0";
            let (key, proxy) = if ssh { (14, 19) } else { (9, 10) };
            profile.x11 = ssh && field(5) == "-1";
            profile.key_path = Some(expand(field(key), home)).filter(|p| !p.is_empty());
            if ssh {
                profile.jumps = gateways([8, 9, 10, 15].map(field), home);
            }
            for (used, about) in [
                (!matches!(field(proxy), "" | "0"), "proxy"),
                (ssh && !field(7).is_empty(), "command"),
                (!ssh && !field(6).is_empty(), "start folder"),
                (saved_login, "saved login"),
            ] {
                if used {
                    let name = profile.name.clone();
                    report.incomplete.push(Remark { name, about });
                }
            }
            return Some(profile);
        }
        "8" => match fields.iter().skip(1).find_map(|f| port(f)) {
            Some(path) => {
                // Speeds are stored with one of these added, or plain by old versions.
                let baud = match field(2).parse().unwrap_or(0u32) {
                    n if n > 100_000_000 => n - 100_000_000,
                    n if n >= 1_000_000 => n - 1_000_000,
                    n => n,
                };
                let data_bits = match field(3) {
                    "0" => Some(5),
                    "1" => Some(6),
                    "2" => Some(7),
                    "3" | "" => Some(8),
                    _ => None,
                };
                let stop_bits = match field(4) {
                    "0" | "" => Some(1),
                    "1" => Some(2),
                    _ => None,
                };
                let parity = match field(5) {
                    "0" | "" => Some(ParityKind::None),
                    "1" => Some(ParityKind::Odd),
                    "2" => Some(ParityKind::Even),
                    _ => None,
                };
                let flow = match field(6) {
                    "0" | "" => Some(FlowKind::None),
                    "1" => Some(FlowKind::Software),
                    "2" => Some(FlowKind::Hardware),
                    _ => None,
                };
                if data_bits.is_none() || stop_bits.is_none() || parity.is_none() || flow.is_none() {
                    let name = profile.name.clone();
                    report.incomplete.push(Remark { name, about: "line settings" });
                }
                profile.serial = Some(SerialOptions {
                    path: path.into(),
                    baud: if (50..=10_000_000).contains(&baud) { baud } else { 9600 },
                    data_bits: data_bits.unwrap_or(8),
                    stop_bits: stop_bits.unwrap_or(1),
                    parity: parity.unwrap_or_default(),
                    flow: flow.unwrap_or_default(),
                });
                return Some(profile);
            }
            None => "serial",
        },
        "4" if !field(1).is_empty() => {
            profile.rdp = true;
            profile.host = field(1).into();
            profile.port = field(2).parse().unwrap_or(3389);
            let (user, saved_login) = login(field(3));
            profile.user = user;
            profile.jumps = gateways([13, 14, 15, 18].map(field), home);
            for (used, about) in
                [(!field(20).is_empty(), "gateway"), (saved_login, "saved login")]
            {
                if used {
                    let name = profile.name.clone();
                    report.incomplete.push(Remark { name, about });
                }
            }
            return Some(profile);
        }
        "1" if !field(1).is_empty() => {
            profile.telnet = true;
            profile.host = field(1).into();
            profile.port = field(2).parse().unwrap_or(23);
            // A plain session may hold the default port of a gateway that it does not use.
            let filled = |at: usize| field(at).bytes().any(|b| b != b'|' && !b.is_ascii_digit());
            for (used, about) in [
                (filled(4) || filled(6), "command"),
                ((7..=9).any(filled), "gateway"),
                (!matches!(field(11), "" | "0"), "proxy"),
                (!login(field(3)).0.is_empty(), "user name"),
            ] {
                if used {
                    let name = profile.name.clone();
                    report.incomplete.push(Remark { name, about });
                }
            }
            return Some(profile);
        }
        "5" if !field(1).is_empty() => {
            profile.vnc = true;
            profile.host = field(1).into();
            profile.port = field(2).parse().unwrap_or(5900);
            profile.jumps = gateways([5, 6, 7, 8].map(field), home);
            for (used, about) in [
                (field(4) == "-1", "view only"),
                (!matches!(field(13), "" | "0"), "proxy"),
            ] {
                if used {
                    let name = profile.name.clone();
                    report.incomplete.push(Remark { name, about });
                }
            }
            return Some(profile);
        }
        "1" => "Telnet",
        "2" => "Rlogin",
        "3" => "XDMCP",
        "4" => "RDP",
        "5" => "VNC",
        "6" => "FTP",
        "12" => "Mosh",
        "14" => "WSL",
        _ => "other",
    };
    let name = profile.name;
    report.skipped.push(Remark { name, about: unsupported });
    None
}

/// The user name, and whether it is only the name of a login that MobaXterm keeps, as in `[name]`.
fn login(field: &str) -> (String, bool) {
    match field.strip_prefix('[').and_then(|f| f.strip_suffix(']')) {
        Some(name) => (name.into(), !name.is_empty()),
        None if field.eq_ignore_ascii_case("<default>") => (String::new(), false),
        None => (field.into(), false),
    }
}

/// The port in a field like `COM3  (USB Serial Port (COM3))`.
fn port(field: &str) -> Option<&str> {
    let word = field.split_whitespace().next()?;
    let number = word.strip_prefix("COM").unwrap_or_default();
    let com = !number.is_empty() && number.bytes().all(|b| b.is_ascii_digit());
    (com || word.starts_with("/dev/")).then_some(word)
}

fn unescape(text: &str) -> String {
    text.replace("__PTVIRG__", ";")
        .replace("__DIEZE__", "#")
        .replace("__PIPE__", "|")
        .replace("__PERCENT__", "%")
        .replace("__DBLQUO__", "\"")
}

fn expand(path: &str, home: &str) -> String {
    let drive = home.get(..1).filter(|d| *d != "/").unwrap_or("C");
    path.replace("_CurrentDrive_", drive)
        .replace("_ProfileDir_", home)
        .replace("_DesktopDir_", &format!("{home}\\Desktop"))
        .replace("_DocumentsDir_", &format!("{home}\\Documents"))
}

/// Several gateways are kept as parallel lists of hosts, ports, users and keys.
fn gateways(lists: [&str; 4], home: &str) -> Vec<Jump> {
    let lists = lists.map(|list| list.replace("__PIPE__", "|"));
    let [hosts, ports, users, keys] = lists.each_ref().map(|list| list.split('|'));
    let rest = |list: std::str::Split<'_, char>| -> Vec<String> {
        list.map(|item| item.trim().to_owned()).collect()
    };
    let (ports, users, keys) = (rest(ports), rest(users), rest(keys));
    let at = |list: &[String], n: usize| list.get(n).cloned().unwrap_or_default();
    let named = hosts.map(str::trim).enumerate().filter(|(_, host)| !host.is_empty());
    named
        .map(|(n, host)| Jump {
            host: host.into(),
            port: at(&ports, n).parse().unwrap_or(22),
            user: Some(at(&users, n)).filter(|user| user != "<default>").unwrap_or_default(),
            key_path: Some(expand(&at(&keys, n), home)).filter(|path| !path.is_empty()),
            has_password: false,
            has_passphrase: false,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOME: &str = r"C:\Users\me";

    fn read(lines: &str) -> (Vec<Profile>, Report) {
        parse(lines, "x", HOME)
    }

    #[test]
    fn folders_and_ssh_fields_are_kept() {
        let (all, report) = read(concat!(
            "[Bookmarks]\r\nSubRep=\r\nImgNum=42\r\n",
            "web=#109#0%10.0.0.1%2222%root%%-1%-1%%%%%0%0%0%_ProfileDir_\\.ssh\\id%%-1%0%0%0%#MobaFont%10#0# #-1\r\n",
            "[Bookmarks_1]\r\nSubRep=Prod\\DB\r\nImgNum=41\r\n",
            "a=b __DIEZE__1= #109#0%db.local%22%<default>%%0%-1%%%%%0%0%0%%%-1%0%0%0%#MobaFont%10#0# #-1\r\n",
            "[Passwords]\r\nssh22:root@10.0.0.1=#1#0%no%22%no\r\n",
        ));
        assert_eq!(report, Report::default());
        assert_eq!(all.len(), 2);
        assert_eq!((all[0].name.as_str(), all[0].group.as_str()), ("web", ""));
        assert_eq!((all[0].host.as_str(), all[0].port), ("10.0.0.1", 2222));
        assert_eq!((all[0].user.as_str(), all[0].x11), ("root", true));
        assert_eq!(all[0].key_path.as_deref(), Some(r"C:\Users\me\.ssh\id"));
        assert_eq!((all[1].name.as_str(), all[1].group.as_str()), ("a=b #1", "Prod / DB"));
        assert_eq!((all[1].user.as_str(), all[1].x11), ("", false));
        assert_eq!(all[1].key_path, None);
        assert_ne!(all[0].id, all[1].id);
    }

    #[test]
    fn what_cannot_be_kept_is_reported() {
        let (all, report) = read(concat!(
            "[Bookmarks]\n",
            "far=#109#0%h%22%u%%-1%-1%ls__PTVIRG__pwd%jump%22%me%0%0%0%%%-1%0%0%2%p%1080%#f\n",
            "desk=#91#4%%3389%u%#f\n",
        ));
        assert_eq!(all.len(), 1);
        let about: Vec<_> = report.incomplete.iter().map(|r| r.about).collect();
        assert_eq!(about, ["proxy", "command"]);
        assert_eq!(report.skipped, [Remark { name: "desk".into(), about: "RDP" }]);
    }

    #[test]
    fn remote_desktops_are_read() {
        let (all, report) = read(concat!(
            "[Bookmarks]\n",
            "desk=#91#4%h%3390%DOM\\u%0%0%0%0%-1%0%0%-1%0%gw%2222%me%0%0%C:\\k%0%%#f\n",
            "far=#91#4%h%%<default>%0%0%0%0%-1%0%0%-1%0%%%%0%0%%0%rdgw%#f\n",
        ));
        assert!(all.iter().all(|p| p.rdp && !p.telnet && p.serial.is_none()));
        assert_eq!((all[0].host.as_str(), all[0].port), ("h", 3390));
        assert_eq!(all[0].user, "DOM\\u");
        let jump = &all[0].jumps[0];
        assert_eq!((jump.host.as_str(), jump.port, jump.user.as_str()), ("gw", 2222, "me"));
        assert_eq!(jump.key_path.as_deref(), Some("C:\\k"));
        assert_eq!((all[1].port, all[1].user.as_str()), (3389, ""));
        assert!(all[1].jumps.is_empty());
        assert_eq!(report.incomplete, [Remark { name: "far".into(), about: "gateway" }]);
        assert!(report.skipped.is_empty());
    }

    #[test]
    fn vnc_sessions_are_read() {
        let (all, report) = read(concat!(
            "[Bookmarks]\n",
            "desk=#128#5%h%5901%-1%0%gw%2222%me%C:\\k%0%0%-1%%0%%#f\n",
            "far=#128#5%h%%-1%-1%%%%%0%0%-1%%2%p%1080#f\n",
            "empty=#128#5%%5900%#f\n",
        ));
        assert_eq!(all.len(), 2);
        assert!(all.iter().all(|p| p.vnc && !p.rdp && !p.telnet && p.user.is_empty()));
        assert_eq!((all[0].host.as_str(), all[0].port, all[1].port), ("h", 5901, 5900));
        let jump = &all[0].jumps[0];
        assert_eq!((jump.host.as_str(), jump.port, jump.user.as_str()), ("gw", 2222, "me"));
        assert_eq!(jump.key_path.as_deref(), Some("C:\\k"));
        assert!(all[1].jumps.is_empty());
        let about: Vec<_> = report.incomplete.iter().map(|r| (r.name.as_str(), r.about)).collect();
        assert_eq!(about, [("far", "view only"), ("far", "proxy")]);
        assert_eq!(report.skipped, [Remark { name: "empty".into(), about: "VNC" }]);
    }

    #[test]
    fn telnet_sessions_are_read() {
        let (all, report) = read(concat!(
            "[Bookmarks]\n",
            "switch= #98#1%10.0.0.9%%%%2%%%%%0%0%%1080%%%0%-1%0#f\n",
            "far= #98#1%far%2323%ops%%2%%gate%22%me%0%1%p%1080%%%0%-1%0#f\n",
            "empty= #98#1%%23%%%2%%%%%0%0%%1080%%%0%-1%0#f\n",
        ));
        assert_eq!(all.len(), 2);
        assert!(all.iter().all(|p| p.telnet && p.serial.is_none()));
        assert_eq!((all[0].host.as_str(), all[0].port), ("10.0.0.9", 23));
        assert_eq!((all[1].host.as_str(), all[1].port), ("far", 2323));
        let about: Vec<_> = report.incomplete.iter().map(|r| (r.name.as_str(), r.about)).collect();
        assert_eq!(about, [("far", "gateway"), ("far", "proxy"), ("far", "user name")]);
        assert_eq!(report.skipped, [Remark { name: "empty".into(), about: "Telnet" }]);
    }

    #[test]
    fn serial_and_sftp_sessions_are_read() {
        let (all, report) = read(concat!(
            "[Bookmarks]\n",
            "box=#131#8%-2%100115200%3%0%0%1%2%COM3  (USB Serial Port (COM3))%#f\n",
            "files=#140#7%h%22%u%-1%-1%#f\n",
            "lost=#131#8%-2%9600%#f\n",
        ));
        assert_eq!(all.len(), 2);
        let serial = all[0].serial.as_ref().unwrap();
        assert_eq!((serial.path.as_str(), serial.baud), ("COM3", 115200));
        assert_eq!((all[1].host.as_str(), all[1].x11), ("h", false));
        assert_eq!(report.skipped[0].about, "serial");
    }

    #[test]
    fn serial_line_settings_are_kept() {
        let (all, report) = read(concat!(
            "[Bookmarks]\n",
            "a=#131#8%-2%1009600%3%0%0%0%2%COM1 (Communications Port (COM1))#f\n",
            "b=#131#8%-2%1115200%3%0%0%1%2%COM3#f\n",
            "c=#131#8%-2%1019200%2%0%2%2%2%COM3#f\n",
            "d=#131#8%-2%1001200%3%1%1%1%2%COM10#f\n",
            "e=#131#8%0%1921600%3%0%3%1%2%COM1#f\n",
            "f=#131#8%-1%1009600%3%0%0%1%2%Choose at session start#f\n",
        ));
        let kept: Vec<_> = all
            .iter()
            .filter_map(|p| p.serial.as_ref())
            .map(|s| (s.path.as_str(), s.baud, s.data_bits, s.stop_bits, s.parity, s.flow))
            .collect();
        assert_eq!(kept, [
            ("COM1", 9600, 8, 1, ParityKind::None, FlowKind::None),
            ("COM3", 115200, 8, 1, ParityKind::None, FlowKind::Software),
            ("COM3", 19200, 7, 1, ParityKind::Even, FlowKind::Hardware),
            ("COM10", 1200, 8, 2, ParityKind::Odd, FlowKind::Software),
            ("COM1", 921600, 8, 1, ParityKind::None, FlowKind::Software),
        ]);
        assert_eq!(report.incomplete, [Remark { name: "e".into(), about: "line settings" }]);
        assert_eq!(report.skipped, [Remark { name: "f".into(), about: "serial" }]);
    }

    #[test]
    fn a_default_gateway_port_is_no_gateway() {
        let (all, report) = read("[Bookmarks]\ntn= #98#1%192.0.2.20%23%%%0%%22%%%0#f\n");
        assert_eq!((all.len(), report), (1, Report::default()));
    }

    #[test]
    fn users_are_found_in_every_form() {
        let (all, report) = read(concat!(
            "[Bookmarks]\n",
            "a=#109#0%root@h%22%%#f\n",
            "b=#109#0%root@h%22%<default>%#f\n",
            "c=#109#0%root@h%22%other%#f\n",
            "d=#109#0%h%22%[admin]%#f\n",
            "e=#91#4%h%3389%[boss]%#f\n",
            "f=#140#7%h%22%ops%-1%0%/srv%0%0%%0#f\n",
        ));
        let who: Vec<_> = all.iter().map(|p| (p.user.as_str(), p.host.as_str())).collect();
        assert_eq!(who, [
            ("root", "h"),
            ("root", "h"),
            ("other", "root@h"),
            ("admin", "h"),
            ("boss", "h"),
            ("ops", "h"),
        ]);
        let about: Vec<_> = report.incomplete.iter().map(|r| (r.name.as_str(), r.about)).collect();
        assert_eq!(about, [("d", "saved login"), ("e", "saved login"), ("f", "start folder")]);
    }

    #[test]
    fn other_text_holds_no_sessions() {
        assert_eq!(read("hello = #world#\n[Other]\nx=#1#0%h%22%u\n").0, []);
    }

    #[test]
    fn gateways_become_jump_hosts() {
        let (all, report) = read(concat!(
            "[Bookmarks]\n",
            "one=#109#0%h%22%u%%-1%-1%%gate%2222%me%0%0%0%%C:\\k\\gate.pem%-1%0%0%0%%1080%#f\n",
            "two=#109#0%h%22%u%%-1%-1%%a__PIPE__b%22__PIPE__2200%x__PIPE__%0%0%0%%%-1%0%0%0%%1080%#f\n",
        ));
        assert!(report.incomplete.is_empty());
        let way = |n: usize| all[n].jumps.iter().map(Jump::place).collect::<Vec<_>>();
        assert_eq!(way(0), ["me@gate:2222"]);
        assert_eq!(all[0].jumps[0].key_path.as_deref(), Some("C:\\k\\gate.pem"));
        assert_eq!(way(1), ["x@a:22", "@b:2200"]);
    }
}
