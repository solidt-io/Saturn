use std::collections::BTreeMap;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use regex::Regex;

use crate::argv::split_words;
use crate::protocol::AgentDef;

/// The Codex home whose threads and state this one links to, when only the login is its own. T3 Code calls that a shadow home.
/// Such a home also links to the other's app-server daemon, which runs on the other's login, so it must not be used.
pub fn shared_codex_home(home: &str) -> Option<PathBuf> {
    let own = std::fs::canonicalize(home).ok()?;
    let sessions = std::fs::canonicalize(own.join("sessions")).ok()?;
    let shared = sessions.parent()?;
    (shared != own).then(|| shared.to_path_buf())
}

/// Codex keeps its thread databases next to the login unless told otherwise, and would index every shared thread again.
pub fn codex_env(home: &str) -> BTreeMap<String, String> {
    let mut env = BTreeMap::from([("CODEX_HOME".to_string(), home.to_string())]);
    if let Some(shared) = shared_codex_home(home) {
        env.insert(
            "CODEX_SQLITE_HOME".into(),
            shared.to_string_lossy().into_owned(),
        );
    }
    env
}

static ENV_ARG: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^-[uCS]$|^--(unset|chdir|split-string)$").unwrap());
static ASSIGN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\w+=").unwrap());

pub fn agent_binary(run: &str) -> Option<String> {
    let words = split_words(run).ok()?;
    let mut i = 0;
    if words.first().map(String::as_str) == Some("env") {
        i += 1;
        while words.get(i).is_some_and(|w| w.starts_with('-')) {
            i += if ENV_ARG.is_match(&words[i]) { 2 } else { 1 };
        }
    }
    while words.get(i).is_some_and(|w| ASSIGN.is_match(w)) {
        i += 1;
    }
    words.get(i).cloned()
}

fn executable(file: &Path) -> bool {
    std::fs::metadata(file).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

pub fn on_path(bin: &str, path: Option<&str>) -> bool {
    which(bin, path).is_some()
}

pub fn which(bin: &str, path: Option<&str>) -> Option<PathBuf> {
    if bin.contains('/') {
        let p = Path::new(bin);
        let full = if p.is_absolute() {
            p.to_path_buf()
        } else {
            std::env::current_dir().ok()?.join(p)
        };
        return executable(&full).then_some(full);
    }
    let env = std::env::var("PATH").unwrap_or_default();
    path.unwrap_or(&env)
        .split(':')
        .filter(|d| !d.is_empty())
        .map(|d| Path::new(d).join(bin))
        .find(|f| executable(f))
}

pub fn with_installed(agents: &[AgentDef], path: Option<&str>) -> Vec<AgentDef> {
    agents
        .iter()
        .map(|a| {
            let installed = if a.provider.is_some() {
                // A reviewed executable is an absolute path, not a command template.
                executable(Path::new(&a.run))
            } else {
                agent_binary(&a.run).is_some_and(|b| on_path(&b, path))
            };
            AgentDef {
                installed: Some(installed),
                ..a.clone()
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn binary_skips_env() {
        assert_eq!(
            agent_binary("claude --model {model}").as_deref(),
            Some("claude")
        );
        assert_eq!(
            agent_binary("env -u FOO X=1 codex").as_deref(),
            Some("codex")
        );
        assert_eq!(agent_binary("A=1 B=2 pi").as_deref(), Some("pi"));
        assert_eq!(agent_binary("'unclosed"), None);
    }

    #[test]
    fn a_codex_home_that_links_its_sessions_shares_state() {
        let d = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(d.path()).unwrap();
        let (main, own, linked) = (root.join("main"), root.join("own"), root.join("linked"));
        std::fs::create_dir_all(main.join("sessions")).unwrap();
        std::fs::create_dir_all(own.join("sessions")).unwrap();
        std::fs::create_dir_all(&linked).unwrap();
        std::os::unix::fs::symlink(main.join("sessions"), linked.join("sessions")).unwrap();
        let env = |p: &Path| codex_env(p.to_str().unwrap());
        assert_eq!(env(&own).get("CODEX_SQLITE_HOME"), None);
        assert_eq!(env(&root.join("new")).len(), 1);
        let e = env(&linked);
        assert_eq!(e["CODEX_HOME"], linked.to_string_lossy());
        assert_eq!(e["CODEX_SQLITE_HOME"], main.to_string_lossy());
    }

    #[test]
    fn finds_on_path() {
        assert!(on_path(
            "sh",
            Some("/bin:/usr/bin:/run/current-system/sw/bin")
        ));
        assert!(!on_path("definitely-not-a-binary-xyz", None));
    }

    #[test]
    fn checks_path_for_executables() {
        use std::os::unix::fs::PermissionsExt;
        let d = tempfile::tempdir().unwrap();
        let agent = d.path().join("fake-agent");
        std::fs::write(&agent, "#!/bin/sh\n").unwrap();
        std::fs::set_permissions(&agent, std::fs::Permissions::from_mode(0o755)).unwrap();
        std::fs::write(d.path().join("plain"), "").unwrap();
        let dir = d.path().to_str().unwrap();
        assert!(on_path("fake-agent", Some(dir)));
        assert!(!on_path("plain", Some(dir)));
        assert!(on_path(agent.to_str().unwrap(), Some("")));
        let def = |name: &str, run: &str| AgentDef {
            provider: None,
            name: name.into(),
            run: run.into(),
            models: vec![],
            efforts: Default::default(),
            installed: None,
            chat: None,
            acp: None,
            resume: None,
            home: None,
        };
        let list = with_installed(
            &[
                def("a", "env X={model} fake-agent"),
                def("b", "missing-agent"),
            ],
            Some(dir),
        );
        let got: Vec<(&str, Option<bool>)> = list
            .iter()
            .map(|a| (a.name.as_str(), a.installed))
            .collect();
        assert_eq!(got, [("a", Some(true)), ("b", Some(false))]);
    }
}
