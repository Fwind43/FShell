//! Finds the folder the shell of a session is in, without typing anything into it.

use anyhow::{bail, Result};

use crate::{exec, session::Session};

/// The shell and this command have the same parent, the server process of the connection.
/// Exits with 0 and no output while another program has the terminal, and with 3 where the
/// answer cannot be found. On one line and without single quotes or exclamation marks, so any login shell takes it.
const SCRIPT: &str = concat!(
    "exec 2>/dev/null; cd /proc || exit 3; ",
    "for d in [0-9]*; do ",
    "read -r s < $d/stat || continue; set -- ${s##*) }; ",
    "[ \"$2\" = \"$PPID\" ] || continue; [ \"$5\" = 0 ] && continue; ",
    "[ \"$6\" = \"$3\" ] || { d=$6; c=; read -r c < $d/comm; ",
    "case $c in sh|bash|zsh|fish|dash|ash|ksh|mksh|csh|tcsh) ;; *) exit 0 ;; esac; }; ",
    "cd -P /proc/$d/cwd || exit 0; p=$(pwd -P); [ -d \"$p\" ] && printf %s \"$p\"; exit 0; ",
    "done; exit 3",
);

/// `None` means the shell is busy. An error means this server cannot tell.
pub async fn find(session: &Session) -> Result<Option<String>> {
    let (code, found) = exec::run(session, SCRIPT).await?;
    if code != Some(0) {
        bail!("The server cannot tell the folder of the shell.");
    }
    Ok(found.starts_with('/').then_some(found))
}

#[cfg(test)]
mod tests {
    use super::SCRIPT;

    #[test]
    fn script_survives_quoting_by_any_login_shell() {
        assert!(!SCRIPT.contains(['\'', '\n', '!']));
    }
}
