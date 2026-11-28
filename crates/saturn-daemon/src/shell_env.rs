//! saturnd is often started by a desktop launcher, systemd or launchd, none of which read the user's shell rc
//! files, so tools installed by bun, nvm, mise, Homebrew and friends are missing from its PATH. At startup it
//! asks the user's own shell, interactive and login like a terminal, for its environment, and every terminal,
//! chat and setup step it starts inherits that.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::Duration;

use saturn_base::argv::quote;
use saturn_base::env::is_marker;

pub const PRINT_FLAG: &str = "--print-env";
const MARK: &str = "\u{1e}saturn-env\u{1e}";
const PROBE: &str = "SATURN_ENV_PROBE";
const TIMEOUT: Duration = Duration::from_secs(10);
const SKIP: &[&str] = &["PWD", "OLDPWD", "SHLVL", "_", "TERM", "COLUMNS", "LINES"];

/// Per-user install dirs that installers put on PATH only from an rc file, if at all.
const USER_DIRS: &[&str] = &[
    ".local/bin",
    ".bun/bin",
    ".cargo/bin",
    ".deno/bin",
    ".volta/bin",
    "go/bin",
    ".local/share/mise/shims",
    ".asdf/shims",
    ".nix-profile/bin",
];
const SYSTEM_DIRS: &[&str] = &["/opt/homebrew/bin", "/usr/local/bin"];

/// What `saturnd --print-env` writes: the environment as JSON between markers, so rc-file chatter around it is ignored.
pub fn print_env() {
    let env: BTreeMap<String, String> = std::env::vars_os()
        .map(|(k, v)| {
            (
                k.to_string_lossy().into_owned(),
                v.to_string_lossy().into_owned(),
            )
        })
        .collect();
    print!(
        "{MARK}{}{MARK}",
        serde_json::to_string(&env).unwrap_or_default()
    );
}

/// Launchers such as systemd leave SHELL unset; the login shell from the user database is what a terminal would run.
/// Must run before any other thread exists, as must [`adopt`], since both change the process environment.
pub fn default_shell() {
    if std::env::var_os("SHELL").is_some_and(|s| !s.is_empty()) {
        return;
    }
    // SAFETY: getpwuid returns a pointer into static storage, read here before any other thread exists.
    let shell = unsafe {
        let pw = libc::getpwuid(libc::getuid());
        if pw.is_null() || (*pw).pw_shell.is_null() {
            return;
        }
        std::ffi::CStr::from_ptr((*pw).pw_shell)
            .to_string_lossy()
            .into_owned()
    };
    if !shell.is_empty() {
        // SAFETY: see above.
        unsafe { std::env::set_var("SHELL", shell) };
    }
}

pub fn adopt(shell: &str) {
    if std::env::var_os(PROBE).is_some() {
        return;
    }
    let found = probe(shell).unwrap_or_default();
    let current: BTreeMap<String, String> = std::env::vars().collect();
    let home = saturn_base::paths::home();
    for (k, v) in merged(&current, &found, &extra_dirs(&home)) {
        // SAFETY: called first thing in main, before the runtime or any other thread starts.
        unsafe { std::env::set_var(k, v) };
    }
}

fn probe(shell: &str) -> Option<BTreeMap<String, String>> {
    let exe = std::env::current_exe().ok()?;
    let line = format!("{} {PRINT_FLAG}", quote(&exe.to_string_lossy()));
    let mut child = Command::new(shell)
        .args(["-i", "-l", "-c", &line])
        .env(PROBE, "1")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let mut out = child.stdout.take()?;
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = out.read_to_end(&mut buf);
        let _ = tx.send(buf);
    });
    let buf = rx.recv_timeout(TIMEOUT).ok();
    let _ = child.kill();
    let _ = child.wait();
    parse(&String::from_utf8_lossy(&buf?))
}

fn parse(out: &str) -> Option<BTreeMap<String, String>> {
    let mut parts = out.split(MARK);
    parts.next()?;
    serde_json::from_str(parts.next()?).ok()
}

fn extra_dirs(home: &Path) -> Vec<PathBuf> {
    USER_DIRS
        .iter()
        .map(|d| home.join(d))
        .chain(SYSTEM_DIRS.iter().map(PathBuf::from))
        .filter(|d| d.is_dir())
        .collect()
}

/// The shell's PATH comes first, as in a terminal; what saturnd already had and the extra dirs follow.
/// Other variables only fill gaps, so what saturnd was started with is never overridden.
fn merged(
    current: &BTreeMap<String, String>,
    shell: &BTreeMap<String, String>,
    extra: &[PathBuf],
) -> BTreeMap<String, OsString> {
    let mut out: BTreeMap<String, OsString> = shell
        .iter()
        .filter(|(k, _)| {
            !current.contains_key(*k)
                && !SKIP.contains(&k.as_str())
                && !k.starts_with("SATURN_")
                && !is_marker(k)
        })
        .map(|(k, v)| (k.clone(), v.into()))
        .collect();
    let mut dirs: Vec<PathBuf> = Vec::new();
    let all = [shell.get("PATH"), current.get("PATH")];
    for d in all
        .into_iter()
        .flatten()
        .flat_map(std::env::split_paths)
        .chain(extra.iter().cloned())
    {
        if !d.as_os_str().is_empty() && !dirs.contains(&d) {
            dirs.push(d);
        }
    }
    if let Ok(path) = std::env::join_paths(dirs) {
        out.insert("PATH".into(), path);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn map(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    #[test]
    fn reads_the_env_between_the_markers() {
        let out = format!("motd\n{MARK}{{\"A\":\"1\"}}{MARK}bye");
        assert_eq!(parse(&out), Some(map(&[("A", "1")])));
        assert_eq!(parse("no markers"), None);
    }

    #[test]
    fn shell_path_leads_and_existing_vars_are_kept() {
        let current = map(&[("PATH", "/usr/bin:/a"), ("HOME", "/h")]);
        let shell = map(&[
            ("PATH", "/nvm/bin:/usr/bin"),
            ("HOME", "/other"),
            ("NVM_DIR", "/nvm"),
            ("PWD", "/x"),
            ("SATURN_TOKEN", "t"),
            ("CLAUDECODE", "1"),
        ]);
        let got = merged(&current, &shell, &[PathBuf::from("/h/.bun/bin")]);
        assert_eq!(
            got.get("PATH"),
            Some(&OsString::from("/nvm/bin:/usr/bin:/a:/h/.bun/bin"))
        );
        assert_eq!(got.get("NVM_DIR"), Some(&OsString::from("/nvm")));
        for k in ["HOME", "PWD", "SATURN_TOKEN", "CLAUDECODE"] {
            assert!(!got.contains_key(k), "{k}");
        }
    }

    #[test]
    fn without_a_shell_the_extra_dirs_still_join_path() {
        let got = merged(
            &map(&[("PATH", "/usr/bin")]),
            &BTreeMap::new(),
            &[PathBuf::from("/h/.cargo/bin"), PathBuf::from("/usr/bin")],
        );
        assert_eq!(
            got.get("PATH"),
            Some(&OsString::from("/usr/bin:/h/.cargo/bin"))
        );
    }

    #[test]
    fn extra_dirs_are_only_those_that_exist() {
        let home = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(home.path().join(".bun/bin")).unwrap();
        let got = extra_dirs(home.path());
        assert!(got.contains(&home.path().join(".bun/bin")));
        assert!(!got.contains(&home.path().join(".cargo/bin")));
    }
}
