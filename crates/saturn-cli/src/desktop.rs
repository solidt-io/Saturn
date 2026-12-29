//! Select a desktop without opening an RPC connection or changing daemon
//! settings. An installed Rune build can coexist with the shipping launcher.
use crate::cli::Ctx;
use anyhow::{Context, Result, bail, ensure};
use std::env;
use std::fs::{self, OpenOptions};
use std::io::{ErrorKind, Write};
use std::os::unix::{
    fs::{OpenOptionsExt, PermissionsExt},
    process::CommandExt,
};
use std::path::{Path, PathBuf};
use std::process::Command;

const HELP: &str = "saturn desktop [--rune | --legacy]
saturn desktop --set-default rune|legacy
saturn desktop --status
saturn desktop --check    Inspect local classic plugins and keys without starting either client
saturn desktop --rune [--live | --sample] [--bundled | --ui FILE | --profile NAME] [--window-id NAME]

Rune opens an existing daemon connection by default. Use --sample for an isolated
session. The client preference affects 'saturn desktop' only. --legacy opens the
shipping client, and --bundled bypasses a broken personal desktop layout.";

#[derive(Clone, Copy, PartialEq, Eq)]
enum Client {
    Legacy,
    Rune,
}

impl Client {
    fn parse(name: &str) -> Result<Self> {
        match name {
            "legacy" => Ok(Self::Legacy),
            "rune" => Ok(Self::Rune),
            _ => bail!("expected a desktop client named rune or legacy"),
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Rune => "rune",
            Self::Legacy => "legacy",
        }
    }

    fn preference(path: &Path) -> Result<Self> {
        match fs::read_to_string(path) {
            Ok(raw) => Self::parse(raw.trim()).context(
                "invalid desktop preference, use saturn desktop --set-default legacy to reset it",
            ),
            Err(error) if error.kind() == ErrorKind::NotFound => Ok(Self::Legacy),
            Err(error) => Err(error.into()),
        }
    }

    fn store(self, path: &Path) -> Result<()> {
        let config = path
            .parent()
            .context("missing Saturn configuration directory")?;
        fs::create_dir_all(config)?;
        let tmp = config.join(format!(".desktop-client.{}.tmp", std::process::id()));
        let mut file = OpenOptions::new()
            .create_new(true)
            .write(true)
            .mode(0o600)
            .open(&tmp)?;
        let result = (|| {
            writeln!(file, "{}", self.name())?;
            file.sync_all()?;
            fs::rename(&tmp, path)
        })();
        if result.is_err() {
            let _ = fs::remove_file(tmp);
        }
        result.context("cannot save the desktop preference")
    }

    fn executable(self, ctx: &Ctx) -> Option<PathBuf> {
        fn installed(path: &Path) -> bool {
            fs::metadata(path).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
        }
        let name = match self {
            Self::Rune => "saturn-rune",
            Self::Legacy => "saturn-desktop",
        };
        let adjacent = env::current_exe()
            .ok()
            .and_then(|path| path.parent().map(|dir| dir.join(name)))
            .filter(|p| installed(p));
        let on_path = || {
            env::split_paths(&env::var_os("PATH")?)
                .filter(|p| p.is_absolute())
                .map(|p| p.join(name))
                .find(|p| installed(p))
        };
        if self == Self::Legacy {
            // Installed wrappers set SATURN_UI and select AppImage or WebKit.
            return on_path().or(adjacent);
        }
        adjacent
            .or_else(|| {
                let path = ctx.paths.data.join("native/current/bin").join(name);
                installed(&path).then_some(path)
            })
            .or_else(on_path)
    }
}

fn name_ok(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 80
        && value.as_bytes()[0].is_ascii_alphanumeric()
        && !value.contains("..")
        && value
            .bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || b"._-".contains(&c))
}

fn options(args: Vec<String>) -> Result<(Option<Client>, Vec<String>)> {
    let mut args = args.into_iter();
    let mut selected = None;
    let mut flags = vec![];
    let mut mode = None;
    let mut layout = false;
    while let Some(flag) = args.next() {
        match flag.as_str() {
            "--rune" | "--legacy" if selected.is_none() => {
                selected = Some(Client::parse(&flag[2..])?)
            }
            "--live" | "--sample" if mode.is_none() => mode = Some(flag),
            "--profile" | "--window-id"
                if !flags.contains(&flag) && (flag != "--profile" || !layout) =>
            {
                let name = args
                    .next()
                    .filter(|v| name_ok(v) && (flag != "--profile" || v != "startup"))
                    .with_context(|| format!("{flag} needs a lowercase name"))?;
                layout |= flag == "--profile";
                flags.extend([flag, name]);
            }
            "--bundled" if !layout => {
                layout = true;
                flags.push(flag);
            }
            "--ui" if !layout => {
                layout = true;
                let path = args
                    .next()
                    .filter(|v| !v.starts_with("--") && !v.is_empty())
                    .context("--ui needs a file name")?;
                flags.extend([flag, path]);
            }
            _ => bail!("{HELP}"),
        }
    }
    if !flags.is_empty() || mode.is_some() {
        ensure!(
            selected != Some(Client::Legacy),
            "Rune options cannot be used with --legacy"
        );
        selected = Some(Client::Rune);
    }
    if selected != Some(Client::Legacy) {
        flags.insert(0, mode.unwrap_or_else(|| "--live".into()));
    }
    Ok((selected, flags))
}

pub fn run(args: Vec<String>, ctx: &Ctx, out: &mut (dyn Write + Send)) -> Result<i32> {
    let path = ctx.paths.config.join("desktop-client");
    match args.as_slice() {
        [op] if matches!(op.as_str(), "--help" | "-h" | "help") => {
            writeln!(out, "{HELP}")?;
            return Ok(0);
        }
        [op] if op == "--check" => {
            let report = saturn_tools::plugins::migration::report(&ctx.paths.config)?;
            writeln!(out, "{}", serde_json::to_string_pretty(&report)?)?;
            return Ok(0);
        }
        [op, name] if op == "--set-default" => {
            let client = Client::parse(name)?;
            if client == Client::Rune {
                match saturn_tools::plugins::migration::report(&ctx.paths.config) {
                    Ok(report) if report["classicOnly"] != 0 || report["review"] != 0 => {
                        eprintln!("saturn: {} local plugins require the classic desktop. {} settings need review. Run 'saturn desktop --check' for details. Original files are preserved.", report["classicOnly"], report["review"]);
                    }
                    Err(_) => eprintln!("saturn: could not check local plugins and keys. Run 'saturn desktop --check' for details."),
                    _ => {}
                }
            }
            client.store(&path)?;
            writeln!(out, "{}", client.name())?;
            return Ok(0);
        }
        [op] if op == "--status" => {
            writeln!(
                out,
                "{}",
                serde_json::json!({
                    "default":Client::preference(&path)?.name(),
                    "rune":Client::Rune.executable(ctx),
                    "legacy":Client::Legacy.executable(ctx)
                })
            )?;
            return Ok(0);
        }
        _ => {}
    }
    let (selected, flags) = options(args)?;
    let mut client = match selected {
        Some(client) => client,
        None => Client::preference(&path)?,
    };
    let mut executable = client.executable(ctx);
    if client == Client::Rune && selected.is_none() && executable.is_none() {
        eprintln!("saturn: the selected Rune client is unavailable, trying saturn-desktop");
        client = Client::Legacy;
        executable = client.executable(ctx);
    }
    let executable = executable.with_context(|| match client {
        Client::Legacy => "saturn-desktop is unavailable. Install the shipping client or use saturn desktop --rune.",
        Client::Rune => "saturn-rune is unavailable. Install the native package or use saturn desktop --legacy.",
    })?;
    let mut command = Command::new(&executable);
    if client == Client::Rune {
        command.args(flags);
    }
    let error = command.exec();
    bail!("could not launch {}: {error}", executable.display())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn check_is_offline_and_client_switching_preserves_the_original_profile() -> Result<()> {
        let home = tempfile::tempdir()?;
        let root = home.path();
        let ctx = Ctx {
            paths: saturn_base::paths::Paths {
                config: root.join("config"),
                state: root.join("state"),
                data: root.join("data"),
            },
            url: Some("ws://127.0.0.1:1".into()),
            token: Some("neverPrinted".into()),
            session: None,
            cwd: "/".into(),
        };
        let config = &ctx.paths.config;
        fs::create_dir(config)?;
        let file = config.join("config.toml");
        let text = "[plugins]\nenabled=['hello']\n";
        fs::write(&file, text)?;
        let plugin = saturn_tools::plugins::create(config,"hello",saturn_base::protocol::PluginKind::Plugin)?;
        let script = fs::read(plugin.join("main.js"))?;
        let run_local = |cmd: &str| -> Result<String> {
            let mut out = Vec::new();
            assert_eq!(run(cmd.split_whitespace().map(str::to_owned).collect(), &ctx, &mut out)?, 0);
            Ok(String::from_utf8(out)?)
        };
        let before = run_local("--check")?;
        assert!(!before.contains("neverPrinted"));
        let report: serde_json::Value = serde_json::from_str(&before)?;
        assert_eq!(report["classicOnly"], 1);
        assert_eq!(report["plugins"][0]["hints"][0]["api"], "command");
        assert!(!config.join("desktop-client").exists());
        for client in ["rune", "legacy"] {
            assert_eq!(run_local(&format!("--set-default {client}"))?.trim(), client);
            assert_eq!(run_local("--check")?, before);
            assert_eq!(fs::read_to_string(&file)?, text);
            assert_eq!(fs::read(plugin.join("main.js"))?, script);
        }
        Ok(())
    }

    #[test]
    fn rejects_conflicts_before_launching() {
        for args in [
            vec!["--rune", "--legacy"],
            vec!["--legacy", "--live"],
            vec!["--sample", "--live"],
            vec!["--bundled", "--ui", "x"],
            vec!["--window-id", "../work"],
            vec!["--profile", "Upper"],
            vec!["--profile", "startup"],
            vec!["--profile", "a", "--ui", "file.rn"],
            vec!["--bundled", "--profile", "minimal"],
            vec!["--profile", "a", "--profile", "b"],
            vec!["--ui", "--sample"],
            vec!["--unknown"],
            vec!["--window-id"],
            vec!["--profile"],
        ] {
            assert!(options(args.into_iter().map(str::to_owned).collect()).is_err());
        }
    }
}
