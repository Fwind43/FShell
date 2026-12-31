//! Reads the sessions of a MobaXterm export (`.mxtsessions`, or the same sections of its `.ini`).

use serde::Serialize;

use crate::profiles::Profile;
use crate::serial::SerialOptions;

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
        forwards: Vec::new(),
    };
    let unsupported = match field(0) {
        // An SFTP session is an SSH one here, where the files sit next to the terminal.
        "0" | "7" if !field(1).is_empty() => {
            profile.host = field(1).into();
            profile.port = field(2).parse().unwrap_or(22);
            profile.user = match field(3) {
                "<default>" => String::new(),
                user => user.into(),
            };
            let ssh = field(0) == "0";
            let (key, proxy) = if ssh { (14, 19) } else { (9, 10) };
            profile.x11 = ssh && field(5) == "-1";
            profile.key_path = Some(expand(field(key), home)).filter(|p| !p.is_empty());
            for (used, about) in [
                (ssh && !field(8).is_empty(), "gateway"),
                (!matches!(field(proxy), "" | "0"), "proxy"),
                (ssh && !field(7).is_empty(), "command"),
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
                // Speeds typed by hand are stored with this much added.
                let baud = field(2).parse().unwrap_or(0u32);
                let baud = if baud > 100_000_000 { baud - 100_000_000 } else { baud };
                profile.serial = Some(SerialOptions {
                    path: path.into(),
                    baud: if (50..=10_000_000).contains(&baud) { baud } else { 9600 },
                    data_bits: 8,
                    stop_bits: 1,
                    parity: Default::default(),
                    flow: Default::default(),
                });
                return Some(profile);
            }
            None => "serial",
        },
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
            "desk=#91#4%h%3389%u%#f\n",
        ));
        assert_eq!(all.len(), 1);
        let about: Vec<_> = report.incomplete.iter().map(|r| r.about).collect();
        assert_eq!(about, ["gateway", "proxy", "command"]);
        assert_eq!(report.skipped, [Remark { name: "desk".into(), about: "RDP" }]);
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
    fn other_text_holds_no_sessions() {
        assert_eq!(read("hello = #world#\n[Other]\nx=#1#0%h%22%u\n").0, []);
    }
}
