use std::path::{Path, PathBuf};

use toml::{Table, Value};

use crate::agents::agent_binary;
use crate::paths::expand_home;
use crate::protocol::{AgentDef, ChatDriver, DEFAULT_PORT, ForgeKind, MachineInfo};

#[derive(Clone, Debug)]
pub struct Maintainer {
    pub model: Option<String>,
    pub pr_auto: bool,
    pub run: Option<String>,
    pub at: Option<String>,
    pub prompt: String,
}

#[derive(Clone, Debug)]
pub struct WikiConfig {
    pub path: Option<String>,
    pub remote: Option<String>,
    pub sync_at: Option<String>,
    pub maintainer: Maintainer,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ForgeAccountConfig {
    pub id: String,
    pub kind: ForgeKind,
    pub host: String,
    pub url: String,
    pub token_file: Option<String>,
    pub token_env: Option<String>,
}

/// Another saturnd the desktop app shows next to this one, from `[machines.<name>]`.
#[derive(Clone, Debug, PartialEq)]
pub struct RemoteMachine {
    pub name: String,
    pub url: String,
    pub token: Option<String>,
    pub token_file: Option<String>,
    pub icon: Option<String>,
}

#[derive(Clone, Debug)]
pub struct ForgeConfig {
    pub clone_dir: String,
    pub accounts: Vec<ForgeAccountConfig>,
}

/// [plugins] in config.toml: which plugins run in the app, and the one theme.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PluginsConfig {
    pub enabled: Vec<String>,
    pub theme: Option<String>,
}

/// [worktrees] in config.toml: when saturnd removes the worktrees it made. Clean ones only; the branch stays unless
/// it has nothing of its own.
#[derive(Clone, Debug, PartialEq)]
pub struct WorktreesConfig {
    pub cleanup: bool,
    /// Days after the last activity in a worktree whose sessions are all archived; 0 waits for the branch to be merged.
    pub idle_days: u32,
}

pub const DEFAULT_IDLE_DAYS: u32 = 7;

#[derive(Clone, Debug)]
pub struct Config {
    pub host: String,
    pub port: u16,
    pub machine: String,
    pub rune_enabled: bool,
    pub shell: String,
    pub editor: String,
    pub agents: Vec<AgentDef>,
    pub disabled_agents: Vec<String>,
    pub wiki: WikiConfig,
    pub settle_run: Option<String>,
    pub forge: ForgeConfig,
    pub machines: Vec<RemoteMachine>,
    pub plugins: PluginsConfig,
    pub worktrees: WorktreesConfig,
}

fn def(
    name: &str,
    run: &str,
    models: &[&str],
    chat: Option<ChatDriver>,
    acp: Option<&str>,
    resume: Option<&str>,
) -> AgentDef {
    AgentDef {
        provider: None,
        name: name.into(),
        run: run.into(),
        models: models.iter().map(|s| s.to_string()).collect(),
        efforts: Default::default(),
        installed: None,
        chat,
        acp: acp.map(Into::into),
        resume: resume.map(Into::into),
        home: None,
    }
}

pub fn default_agents() -> Vec<AgentDef> {
    use ChatDriver::*;
    vec![
        def(
            "claude",
            "claude --model {model} {prompt}",
            &[
                "claude-opus-5-6",
                "claude-opus-5-5",
                "claude-sonnet-5-5",
                "claude-fable-5-2",
                "claude-haiku-5-5",
            ],
            Some(Claude),
            None,
            None,
        ),
        def(
            "codex",
            "codex -m {model} {prompt}",
            &[
                "gpt-6.3-astra",
                "gpt-6.2-sol",
                "gpt-6.2-astra",
                "gpt-6.1-sol",
                "gpt-6.1-terra",
            ],
            Some(Codex),
            None,
            None,
        ),
        def(
            "pi",
            "pi --model {model} {prompt}",
            &[],
            Some(Pi),
            None,
            None,
        ),
        def(
            "antigravity",
            "agy --model {model} -i {prompt}",
            &[
                "gemini-4-neon",
                "gemini-4-carbon",
                "gemini-4-argon",
                "gemini-3.8-flash",
                "claude-opus-5-5",
                "claude-sonnet-5-5",
            ],
            None,
            None,
            None,
        ),
        // vibe's --model only applies to headless runs; the interactive TUI reads active_model, which VIBE_ACTIVE_MODEL overrides.
        def(
            "vibe",
            "env VIBE_ACTIVE_MODEL={model} vibe {prompt}",
            &[
                "mistral-large-4-0-3",
                "mistral-medium-3.5",
                "glm-5-3",
                "zai-glm-5-3-flash",
            ],
            Some(Acp),
            Some("env VIBE_ACTIVE_MODEL={model} vibe-acp"),
            None,
        ),
        def(
            "cursor",
            "cursor-agent --model {model} {prompt}",
            &[],
            None,
            None,
            None,
        ),
        def(
            "gemini",
            "gemini -m {model} -i {prompt}",
            &["gemini-3-pro", "gemini-3-flash"],
            Some(Acp),
            Some("gemini --experimental-acp"),
            None,
        ),
        def(
            "opencode",
            "opencode --model {model} --prompt {prompt}",
            &[],
            Some(Acp),
            Some("opencode acp"),
            Some("opencode --session {ref} --model {model}"),
        ),
    ]
}

pub const DEFAULT_MAINTAINER_PROMPT: &str = "You maintain the markdown wiki in the current directory. Read index.md and recent changes (git log --since=1.day). Merge duplicate notes, fix broken links, keep index.md up to date and move stale facts to an archive section. Do not delete information you cannot verify is duplicated. Do not commit; Saturn commits and syncs after you finish.";

static EMPTY: std::sync::LazyLock<Table> = std::sync::LazyLock::new(Table::new);

pub fn table<'a>(t: &'a Table, k: &str) -> &'a Table {
    t.get(k).and_then(Value::as_table).unwrap_or(&EMPTY)
}

pub fn str_of(t: &Table, k: &str) -> Option<String> {
    t.get(k)
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .map(Into::into)
}

fn strings(v: &Value) -> Vec<String> {
    v.as_array()
        .map(|a| {
            a.iter()
                .filter_map(|x| x.as_str().map(Into::into))
                .collect()
        })
        .unwrap_or_default()
}

pub fn config_file(dir: &Path) -> PathBuf {
    dir.join("config.toml")
}

pub fn hostname() -> String {
    let mut buf = [0u8; 256];
    // SAFETY: gethostname writes at most buf.len() bytes into buf.
    let r = unsafe { libc::gethostname(buf.as_mut_ptr() as *mut libc::c_char, buf.len()) };
    if r != 0 {
        return "localhost".into();
    }
    let n = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
    String::from_utf8_lossy(&buf[..n]).into_owned()
}

pub fn parse_config(raw: &Table) -> Config {
    let daemon = table(raw, "daemon");
    let editor = table(raw, "editor");
    let wiki = table(raw, "wiki");
    let sync = table(wiki, "sync");
    let maint = table(wiki, "maintainer");
    let settle = table(raw, "settle");
    let forge = table(raw, "forge");

    let mut agents = default_agents();
    for (name, v) in table(raw, "agents") {
        let Some(t) = v.as_table() else { continue };
        let idx = agents.iter().position(|a| &a.name == name);
        let home = str_of(t, "home").map(|h| expand_home(&h));
        // Another Codex login needs nothing but its home; the rest is as for codex.
        let codex = home.is_some()
            && t.get("chat")
                .is_none_or(|c| c.as_str().is_none_or(|c| c == "codex"));
        let d = idx
            .or_else(|| {
                codex
                    .then(|| agents.iter().position(|a| a.name == "codex"))
                    .flatten()
            })
            .map(|i| agents[i].clone());
        let Some(run) = str_of(t, "run").or_else(|| d.as_ref().map(|d| d.run.clone())) else {
            continue;
        };
        let models = match t.get("models") {
            Some(v) if v.is_array() => strings(v),
            _ => d.as_ref().map(|d| d.models.clone()).unwrap_or_default(),
        };
        let chat = match t.get("chat") {
            Some(Value::String(s)) if ChatDriver::parse(s).is_some_and(|d| d != ChatDriver::Provider) => ChatDriver::parse(s),
            Some(Value::Boolean(false)) => None,
            _ => d.as_ref().and_then(|d| d.chat),
        };
        let acp = str_of(t, "acp")
            .or_else(|| d.as_ref().and_then(|d| d.acp.clone()))
            .or_else(|| {
                (chat == Some(ChatDriver::Acp))
                    .then(|| format!("{} acp", agent_binary(&run).unwrap_or_else(|| name.clone())))
            });
        let resume = str_of(t, "resume").or_else(|| d.as_ref().and_then(|d| d.resume.clone()));
        let is_acp = chat == Some(ChatDriver::Acp);
        let a = AgentDef {
            provider: None,
            name: name.clone(),
            run,
            models,
            efforts: Default::default(),
            installed: None,
            chat,
            acp: if is_acp { acp } else { None },
            resume: if is_acp { resume } else { None },
            home: home.filter(|_| !matches!(chat, Some(ChatDriver::Claude | ChatDriver::Acp))),
        };
        match idx {
            Some(i) => agents[i] = a,
            None => agents.push(a),
        }
    }
    let disabled = raw.get("disabled_agents").map(strings).unwrap_or_default();

    Config {
        host: str_of(daemon, "host").unwrap_or_else(|| "127.0.0.1".into()),
        port: daemon
            .get("port")
            .and_then(Value::as_integer)
            .and_then(|p| u16::try_from(p).ok())
            .unwrap_or(DEFAULT_PORT),
        machine: str_of(daemon, "name").unwrap_or_else(hostname),
        rune_enabled: table(raw, "rune").get("enabled").and_then(Value::as_bool) == Some(true),
        shell: str_of(daemon, "shell")
            .or_else(|| std::env::var("SHELL").ok().filter(|s| !s.is_empty()))
            .unwrap_or_else(|| "/bin/sh".into()),
        editor: str_of(editor, "command").unwrap_or_else(|| "nvim +{line} {file}".into()),
        agents: agents
            .into_iter()
            .filter(|a| !disabled.contains(&a.name))
            .collect(),
        disabled_agents: disabled,
        wiki: WikiConfig {
            path: str_of(wiki, "path").map(|p| expand_home(&p)),
            remote: str_of(sync, "remote"),
            sync_at: str_of(sync, "at"),
            maintainer: Maintainer {
                model: str_of(maint, "model"),
                pr_auto: maint
                    .get("pr_auto")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
                run: str_of(maint, "run"),
                at: str_of(maint, "at"),
                prompt: str_of(maint, "prompt").unwrap_or_else(|| DEFAULT_MAINTAINER_PROMPT.into()),
            },
        },
        settle_run: str_of(settle, "run"),
        forge: ForgeConfig {
            clone_dir: expand_home(&str_of(forge, "clone_dir").unwrap_or_else(|| "~/dev".into())),
            accounts: forge_accounts(forge),
        },
        machines: machines(table(raw, "machines")),
        plugins: PluginsConfig {
            enabled: table(raw, "plugins")
                .get("enabled")
                .map(strings)
                .unwrap_or_default(),
            theme: str_of(table(raw, "plugins"), "theme"),
        },
        worktrees: WorktreesConfig {
            cleanup: table(raw, "worktrees")
                .get("cleanup")
                .and_then(Value::as_bool)
                .unwrap_or(true),
            idle_days: table(raw, "worktrees")
                .get("idle_days")
                .and_then(Value::as_integer)
                .and_then(|d| u32::try_from(d).ok())
                .unwrap_or(DEFAULT_IDLE_DAYS),
        },
    }
}

fn machines(t: &Table) -> Vec<RemoteMachine> {
    t.iter()
        .filter_map(|(name, v)| {
            let m = v.as_table()?;
            Some(RemoteMachine {
                name: name.clone(),
                url: str_of(m, "url")?,
                token: str_of(m, "token"),
                token_file: str_of(m, "token_file").map(|f| expand_home(&f)),
                icon: str_of(m, "icon"),
            })
        })
        .collect()
}

fn host_of(url: &str) -> String {
    url::Url::parse(url)
        .ok()
        .and_then(|u| {
            u.host_str().map(|h| match u.port() {
                Some(p) => format!("{h}:{p}"),
                None => h.to_string(),
            })
        })
        .unwrap_or_else(|| url.into())
}

fn forge_accounts(forge: &Table) -> Vec<ForgeAccountConfig> {
    let mut out = Vec::new();
    let gh = table(forge, "github");
    if gh.get("enabled").and_then(Value::as_bool) != Some(false) {
        let host = str_of(gh, "host").unwrap_or_else(|| "github.com".into());
        out.push(ForgeAccountConfig {
            id: "github".into(),
            kind: ForgeKind::Github,
            url: format!("https://{host}"),
            host,
            token_file: None,
            token_env: None,
        });
    }
    for (id, v) in forge {
        let Some(t) = v.as_table() else { continue };
        if id == "github" || t.get("enabled").and_then(Value::as_bool) == Some(false) {
            continue;
        }
        let kind = if t.get("kind").and_then(Value::as_str) == Some("github") {
            ForgeKind::Github
        } else {
            ForgeKind::Forgejo
        };
        let url = str_of(t, "url")
            .unwrap_or_else(|| {
                if kind == ForgeKind::Github {
                    format!(
                        "https://{}",
                        str_of(t, "host").unwrap_or_else(|| "github.com".into())
                    )
                } else {
                    String::new()
                }
            })
            .trim_end_matches('/')
            .to_string();
        if url.is_empty() {
            continue;
        }
        out.push(ForgeAccountConfig {
            id: id.clone(),
            kind,
            host: str_of(t, "host").unwrap_or_else(|| host_of(&url)),
            url,
            token_file: str_of(t, "token_file").map(|f| expand_home(&f)),
            token_env: str_of(t, "token_env"),
        });
    }
    out
}

pub fn read_raw(dir: &Path) -> anyhow::Result<Table> {
    let f = config_file(dir);
    if !f.exists() {
        return Ok(Table::new());
    }
    Ok(std::fs::read_to_string(&f)?.parse::<Table>()?)
}

pub fn load_config(dir: &Path) -> anyhow::Result<Config> {
    Ok(parse_config(&read_raw(dir)?))
}

/// Reads each machine's token, from the config or its token file, so a client can connect to it.
pub fn resolve_machines(list: &[RemoteMachine]) -> Vec<MachineInfo> {
    list.iter()
        .map(|m| {
            let file = m.token_file.as_ref().map(|f| {
                std::fs::read_to_string(f)
                    .map(|t| t.trim().to_string())
                    .map_err(|e| format!("could not read {f}: {e}"))
            });
            let (token, error) = match (&m.token, file) {
                (Some(t), _) => (Some(t.clone()), None),
                (None, Some(Ok(t))) => (Some(t), None),
                (None, Some(Err(e))) => (None, Some(e)),
                (None, None) => (None, None),
            };
            MachineInfo {
                name: m.name.clone(),
                url: m.url.clone(),
                token,
                icon: m.icon.clone(),
                error,
            }
        })
        .collect()
}

pub fn write_raw(dir: &Path, raw: &Table) -> anyhow::Result<()> {
    std::fs::create_dir_all(dir)?;
    std::fs::write(config_file(dir), toml::to_string(raw)? + "\n")?;
    Ok(())
}

pub fn update_config(dir: &Path, patch: impl FnOnce(&mut Table)) -> anyhow::Result<Config> {
    let mut raw = read_raw(dir)?;
    patch(&mut raw);
    write_raw(dir, &raw)?;
    Ok(parse_config(&raw))
}

/// `[app]` in config.toml holds the desktop app's own settings. The daemon keeps them without reading them, so the app
/// owns their names and defaults, and they travel with the config file.
pub fn app_settings(raw: &Table) -> serde_json::Value {
    serde_json::to_value(table(raw, "app")).unwrap_or_default()
}

/// Applies a patch to `[app]`, where null removes a key, and says whether anything changed.
pub fn patch_app(
    raw: &mut Table,
    patch: serde_json::Map<String, serde_json::Value>,
) -> anyhow::Result<bool> {
    let mut changed = false;
    for (k, v) in patch {
        anyhow::ensure!(
            !k.is_empty() && k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'),
            "bad setting name {k:?}"
        );
        let t = sub_table(raw, &["app"]);
        if v.is_null() {
            changed |= t.remove(&k).is_some();
            continue;
        }
        let v = Value::try_from(v).map_err(|e| anyhow::anyhow!("setting {k}: {e}"))?;
        if t.get(&k) != Some(&v) {
            t.insert(k, v);
            changed = true;
        }
    }
    Ok(changed)
}

pub fn sub_table<'a>(raw: &'a mut Table, keys: &[&str]) -> &'a mut Table {
    let mut t = raw;
    for k in keys {
        if !t.get(*k).is_some_and(Value::is_table) {
            t.insert((*k).into(), Value::Table(Table::new()));
        }
        t = t.get_mut(*k).and_then(Value::as_table_mut).unwrap();
    }
    t
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn machine_tokens_come_from_the_config_or_a_file() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("odin.token");
        std::fs::write(&file, "secret\n").unwrap();
        let m = |token: Option<&str>, token_file: Option<String>| RemoteMachine {
            name: "odin".into(),
            url: "ws://odin:7318".into(),
            token: token.map(Into::into),
            token_file,
            icon: None,
        };
        let got = resolve_machines(&[
            m(Some("inline"), None),
            m(None, Some(file.display().to_string())),
            m(None, Some(dir.path().join("missing").display().to_string())),
        ]);
        assert_eq!(got[0].token.as_deref(), Some("inline"));
        assert_eq!(got[1].token.as_deref(), Some("secret"));
        assert_eq!(got[2].token, None);
        assert!(
            got[2]
                .error
                .as_deref()
                .unwrap()
                .starts_with("could not read")
        );
    }

    #[test]
    fn app_settings_round_trip_and_report_changes() {
        let mut raw: Table = "port = 1\n".parse().unwrap();
        let patch = |v: serde_json::Value| v.as_object().unwrap().clone();
        let p =
            patch(serde_json::json!({"send_key": "mod-enter", "machine_icons": {"odin": "🛰️"}}));
        assert!(patch_app(&mut raw, p.clone()).unwrap());
        assert!(!patch_app(&mut raw, p).unwrap());
        let got = app_settings(&raw);
        assert_eq!(got["send_key"], "mod-enter");
        assert_eq!(got["machine_icons"]["odin"], "🛰️");
        assert!(patch_app(&mut raw, patch(serde_json::json!({"send_key": null}))).unwrap());
        assert!(app_settings(&raw).get("send_key").is_none());
        assert!(patch_app(&mut raw, patch(serde_json::json!({"a b": 1}))).is_err());
        assert_eq!(raw["port"].as_integer(), Some(1));
    }

    fn parse(s: &str) -> Config {
        parse_config(&s.parse::<Table>().unwrap())
    }

    #[test]
    fn defaults() {
        let c = parse("");
        assert_eq!(c.host, "127.0.0.1");
        assert_eq!(c.port, DEFAULT_PORT);
        assert_eq!(c.agents.len(), 8);
        assert_eq!(c.forge.accounts.len(), 1);
        assert_eq!(c.editor, "nvim +{line} {file}");
    }

    #[test]
    fn worktree_cleanup_is_on_unless_turned_off() {
        let on = WorktreesConfig {
            cleanup: true,
            idle_days: DEFAULT_IDLE_DAYS,
        };
        assert_eq!(parse("").worktrees, on);
        assert_eq!(
            parse("[worktrees]\ncleanup = false\nidle_days = 0\n").worktrees,
            WorktreesConfig {
                cleanup: false,
                idle_days: 0
            }
        );
        assert_eq!(parse("[worktrees]\nidle_days = -3\n").worktrees, on);
    }

    #[test]
    fn machines_need_a_url() {
        let c = parse(
            "[machines.odin]\nurl = \"ws://odin:7318\"\ntoken_file = \"/t/odin\"\nicon = \"🛰️\"\n[machines.broken]\ntoken = \"x\"\n",
        );
        assert_eq!(
            c.machines,
            vec![RemoteMachine {
                name: "odin".into(),
                url: "ws://odin:7318".into(),
                token: None,
                token_file: Some("/t/odin".into()),
                icon: Some("🛰️".into()),
            }]
        );
    }

    #[test]
    fn agents_merge() {
        let c = parse(
            "disabled_agents = [\"pi\"]\n[agents.claude]\nchat = false\n[agents.mine]\nrun = \"mine {prompt}\"\nchat = \"acp\"\n",
        );
        let claude = c.agents.iter().find(|a| a.name == "claude").unwrap();
        assert_eq!(claude.chat, None);
        assert_eq!(claude.run, "claude --model {model} {prompt}");
        assert!(!c.agents.iter().any(|a| a.name == "pi"));
        let mine = c.agents.iter().find(|a| a.name == "mine").unwrap();
        assert_eq!(mine.acp.as_deref(), Some("mine acp"));
    }

    #[test]
    fn forge_accounts_parse() {
        let c = parse(
            "[forge.github]\nenabled = false\n[forge.heimdall]\nurl = \"https://git.example.com/\"\ntoken_env = \"T\"\n",
        );
        assert_eq!(c.forge.accounts.len(), 1);
        let a = &c.forge.accounts[0];
        assert_eq!(
            (a.id.as_str(), a.kind, a.host.as_str(), a.url.as_str()),
            (
                "heimdall",
                ForgeKind::Forgejo,
                "git.example.com",
                "https://git.example.com"
            )
        );
    }

    #[test]
    fn update_writes() {
        let d = tempfile::tempdir().unwrap();
        let c = update_config(d.path(), |r| {
            sub_table(r, &["wiki"]).insert("path".into(), Value::String("/tmp/w".into()));
        })
        .unwrap();
        assert_eq!(c.wiki.path.as_deref(), Some("/tmp/w"));
        assert_eq!(
            load_config(d.path()).unwrap().wiki.path.as_deref(),
            Some("/tmp/w")
        );
    }

    #[test]
    fn merges_daemon_and_wiki_settings() {
        let c = parse(
            "[daemon]\nport = 9000\nname = \"box\"\n[wiki]\npath = \"/w\"\n[wiki.sync]\nremote = \"git@x:y.git\"\nat = \"03:30\"\n[wiki.maintainer]\nrun = \"claude -p {prompt}\"\nat = \"03:00\"\n",
        );
        assert_eq!((c.port, c.machine.as_str()), (9000, "box"));
        assert_eq!(c.wiki.path.as_deref(), Some("/w"));
        assert_eq!(c.wiki.remote.as_deref(), Some("git@x:y.git"));
        assert_eq!(c.wiki.sync_at.as_deref(), Some("03:30"));
        assert_eq!(c.wiki.maintainer.run.as_deref(), Some("claude -p {prompt}"));
        assert_eq!(c.wiki.maintainer.at.as_deref(), Some("03:00"));
        assert!(c.wiki.maintainer.prompt.len() > 20);
        assert_eq!(parse("").wiki.path, None);
    }

    #[test]
    fn knows_which_agents_can_chat_and_gives_acp_agents_their_commands() {
        let c = parse(
            "[agents.gemini]\nchat = false\n[agents.mine]\nrun = \"mycodex {prompt}\"\nchat = \"codex\"\n",
        );
        let agent = |n: &str| c.agents.iter().find(|a| a.name == n).unwrap();
        assert_eq!(agent("codex").chat, Some(ChatDriver::Codex));
        assert_eq!(agent("mine").chat, Some(ChatDriver::Codex));
        let agy = agent("antigravity");
        assert_eq!((agy.chat, agy.acp.as_deref()), (None, None));
        assert_eq!(
            (agent("opencode").chat, agent("opencode").acp.as_deref()),
            (Some(ChatDriver::Acp), Some("opencode acp"))
        );
        assert_eq!(
            (agent("gemini").chat, agent("gemini").acp.as_deref()),
            (None, None)
        );
        assert_eq!(agent("mine").acp, None);
        let other =
            parse("[agents.other]\nrun = \"other --model {model} {prompt}\"\nchat = \"acp\"\n");
        let other = other.agents.iter().find(|a| a.name == "other").unwrap();
        assert_eq!(
            (other.acp.as_deref(), other.resume.as_deref()),
            (Some("other acp"), None)
        );
    }

    #[test]
    fn a_home_makes_another_codex_login() {
        let c = parse(
            "[agents.codex-work]\nhome = \"/h/work\"\n[agents.tui]\nhome = \"/h/tui\"\nchat = false\n[agents.claude]\nhome = \"/h/c\"\n",
        );
        let agent = |n: &str| c.agents.iter().find(|a| a.name == n).unwrap();
        let (codex, work) = (agent("codex"), agent("codex-work"));
        assert_eq!(work.home.as_deref(), Some("/h/work"));
        assert_eq!(
            (&work.run, &work.models, work.chat),
            (&codex.run, &codex.models, codex.chat)
        );
        assert_eq!(codex.home, None);
        assert_eq!(
            (agent("tui").chat, agent("tui").home.as_deref()),
            (None, Some("/h/tui"))
        );
        assert_eq!(agent("claude").home, None);
        assert_eq!(agent("claude").run, "claude --model {model} {prompt}");
    }

    #[test]
    fn configures_forges() {
        let c = parse(
            "[forge]\nclone_dir = \"/src\"\n[forge.github]\nenabled = false\n[forge.home]\nkind = \"forgejo\"\nurl = \"https://code.example/\"\ntoken_file = \"/t\"\n[forge.bad]\nkind = \"forgejo\"\n",
        );
        assert_eq!(c.forge.clone_dir, "/src");
        let ids: Vec<&str> = c.forge.accounts.iter().map(|a| a.id.as_str()).collect();
        assert_eq!(ids, ["home"]);
        let a = &c.forge.accounts[0];
        assert_eq!(
            (a.token_file.as_deref(), a.token_env.as_deref()),
            (Some("/t"), None)
        );
        assert_eq!(parse("").forge.accounts[0].id, "github");
    }
}
