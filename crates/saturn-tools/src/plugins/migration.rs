//! Read-only aids for moving classic plugins. The CLI works before a daemon
//! or graphical client has been installed. Suggestions are fixed strings,
//! never executable or user-provided text.
use super::{BUILTIN, CSS, JS, MANIFEST, PluginKind, manifest, valid_id};
use anyhow::{Context, Result, ensure};
use regex::Regex;
use rustix::{
    fd::OwnedFd,
    fs::{CWD, Mode, OFlags, openat},
    io::Errno,
};
use serde_json::{Value, json};
use std::{
    collections::BTreeSet,
    fs::File,
    io::Read,
    os::fd::AsFd,
    path::Path,
    sync::LazyLock,
};

pub struct Hint {
    pub api: &'static str,
    pub target: &'static str,
}

pub const HINTS: &[Hint] = &[
    Hint {api:"css", target:"Theme tokens and ui::style"},
    Hint {api:"layout", target:"Personal ui.rn with slots and rows"},
    Hint {api:"slot", target:"ui::provide and ui::native"},
    Hint {api:"view", target:"ui::panel with ui.views"},
    Hint {api:"pane", target:"A package panel in Add pane"},
    Hint {api:"command", target:"saturn::command and the command palette"},
    Hint {api:"effect", target:"Live selectors in ui::read and ui::when"},
    Hint {api:"on", target:"Named Rune hooks or a client event subscription"},
    Hint {api:"call", target:"Permission-checked package actions or a separate RPC client"},
    Hint {api:"open", target:"Navigation actions and session lists"},
    Hint {api:"toast", target:"Return saturn::message from a personal command"},
    Hint {api:"state", target:"Only the selectors needed by the view"},
    Hint {api:"id", target:"The id in plugin.toml"},
];

/// Find likely calls in the common JS template. The source may contain
/// comments, minified code or aliases. Compatibility never depends on a match.
pub fn hints(source: &str) -> Vec<&'static Hint> {
    static MEMBER: LazyLock<Regex> = LazyLock::new(|| Regex::new(
        r"\bsaturn\s*\.\s*([a-zA-Z]+)\b"
    ).unwrap());
    let end = source.floor_char_boundary(source.len().min(64 * 1024));
    let members = MEMBER.captures_iter(&source[..end])
        .filter_map(|m|m.get(1).map(|name|name.as_str()))
        .collect::<BTreeSet<_>>();
    HINTS.iter().filter(|h|members.contains(h.api)).collect()
}

fn directory(parent: impl AsFd, path: &Path) -> Result<Option<OwnedFd>> {
    match openat(parent, path, OFlags::RDONLY|OFlags::CLOEXEC|OFlags::NOFOLLOW|OFlags::DIRECTORY, Mode::empty()) {
        Err(Errno::NOENT) => Ok(None),
        result => Ok(Some(result?)),
    }
}

fn read(parent: &OwnedFd, name: &str, limit: u64) -> Result<Option<String>> {
    let file = match openat(parent, name, OFlags::RDONLY|OFlags::NONBLOCK|OFlags::CLOEXEC|OFlags::NOFOLLOW, Mode::empty()) {
        Err(Errno::NOENT) => return Ok(None),
        result => File::from(result?),
    };
    let meta = file.metadata()?;
    ensure!(meta.is_file() && meta.len() <= limit, "Expected a small regular file");
    let mut text = String::new();
    file.take(limit+1).read_to_string(&mut text)?;
    ensure!(text.len() as u64 <= limit, "File changed during inspection");
    Ok(Some(text))
}

fn entry(plugins: Option<&OwnedFd>, id: &str, theme: bool) -> Result<Value> {
    ensure!(valid_id(id), "Invalid plugin ID");
    let folder = plugins.map(|p|directory(p, Path::new(id))).transpose()?.flatten();
    let local = folder.as_ref().map(|dir|read(dir, MANIFEST, 64*1024)).transpose()?.flatten();
    let Some(text) = local else {
        ensure!(theme && BUILTIN.iter().any(|b|b.id == id), "Missing plugin");
        return Ok(json!({"id":id, "status":"themeTokens", "builtin":true}));
    };
    let root = folder.as_ref().context("Missing plugin folder")?;
    let item = manifest(id,&text)?;
    ensure!((item.kind == PluginKind::Theme)==theme,"Plugin type mismatch");
    let js = read(root, JS, 2<<20)?;
    let css = read(root, CSS, 2<<20)?.is_some();
    ensure!(js.is_some() || css, "Empty plugin");
    let hints = js.as_deref().map(hints).unwrap_or_default();
    let status = if theme && css && js.is_none() {"themeTokens"} else {"classicOnly"};
    Ok(json!({
        "id":id, "status":status, "builtin":false, "javascript":js.is_some(), "css":css,
        "hints":hints.iter().map(|h|json!({"api":h.api, "target":h.target})).collect::<Vec<_>>()
    }))
}

/// Never instantiate the classic runtime, expand the daemon configuration,
/// access credentials in other files, or include source in the report.
pub fn report(config: &Path) -> Result<Value> {
    let root = directory(CWD, config).context("Cannot inspect the local config directory")?;
    let mut entries = Vec::new();
    let mut keys = json!({"status":"default"});
    if let Some(dir) = root {
        if let Some(raw) = read(&dir, "config.toml", 2<<20)? {
            let config = raw.parse::<toml::Table>().map_err(|_|anyhow::anyhow!("Check the syntax in config.toml"))?;
            if let Some(value) = config.get("plugins") {
                let prefs = value.as_table().context("Expected a [plugins] table")?;
                let mut selected = Vec::new();
                if let Some(item) = prefs.get("theme") {
                    let theme = item.as_str().context("Expected a theme ID")?;
                    if !theme.trim().is_empty(){selected.push((theme,true));}
                }
                if let Some(items) = prefs.get("enabled") {
                    for item in items.as_array().context("Expected a list in plugins.enabled")? {
                        let id = item.as_str().context("Expected plugin IDs")?;
                        if !selected.contains(&(id,false)){selected.push((id,false));}
                        ensure!(selected.len() <= 256, "Too many active classic plugins to inspect");
                    }
                }
                if !selected.is_empty() {
                    let plugins = directory(&dir,Path::new("plugins")).context("Cannot inspect the plugins folder")?;
                    for (id,theme) in selected {
                        let item=entry(plugins.as_ref(),id,theme).unwrap_or_else(|_|json!({
                            "id": if valid_id(id){id}else{"<invalid>"},
                            "status":"review",
                            "reason":"Check the folder, plugin kind, manifest and regular source files"
                        }));
                        entries.push(item);
                    }
                }
            }
        }
        keys = match read(&dir, "keys.toml", 2<<20) {
            Ok(None) => keys,
            Ok(Some(source)) => crate::keys::check_for_migration(&source),
            Err(_) => json!({"status":"review"}),
        };
    }
    let count = |status:&str| entries.iter().filter(|e|e["status"]==status).count();
    Ok(json!({
        "scope":"local", "plugins":entries, "keys":keys,
        "classicOnly":count("classicOnly"), "themeTokens":count("themeTokens"),
        "review":count("review") + usize::from(keys["status"]=="review"),
        "guide":"docs/rune-migration.md"
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, os::unix::fs::symlink};

    #[test]
    fn preflight_never_loads_legacy_scripts_or_reports_private_values() -> Result<()> {
        let home = tempfile::tempdir()?;
        let root = home.path().join("config");
        let empty = report(&root)?;
        assert_eq!(empty["classicOnly"], 0);
        assert!(!root.exists());
        fs::create_dir(&root)?;
        super::super::create(&root,"notes",PluginKind::Plugin)?;
        super::super::create(&root,"dark",PluginKind::Theme)?;
        super::super::create(&root,"unused",PluginKind::Plugin)?;
        let file = root.join("plugins/notes/main.js");
        let js = r#"saturn.layout({sidebar:"right"}); saturn . pane({}); saturn.pane({});
            saturn.call("secretMethod"); throw new Error("neverPrinted");"#;
        fs::write(&file,js)?;
        fs::write(root.join("config.toml"), r#"
[plugins]
enabled = ["notes", "notes", "missing"]
theme = "dark"

[machines.test]
token = "neverPrinted"
"#)?;
        fs::write(root.join("keys.toml"), r#"
[bindings]
open = "Ctrl+O"
settings = ""

[[custom]]
action = "prompt"
value = "neverPrinted"
keys = "F4"
"#)?;
        let output = report(&root)?;
        assert_eq!(output["classicOnly"],1);
        assert_eq!(output["themeTokens"],1);
        assert_eq!(output["review"],1);
        assert_eq!(output["plugins"].as_array().unwrap().len(),3);
        assert_eq!(output["plugins"][1]["id"],"notes");
        let calls = output["plugins"][1]["hints"].as_array().unwrap();
        assert_eq!(calls.iter().map(|h|h["api"].as_str().unwrap()).collect::<Vec<_>>(),["layout","pane","call"]);
        assert_eq!(output["keys"],json!({"status":"shared","bindings":2,"unbound":1,"custom":1}));
        for text in ["neverPrinted","secretMethod","unused","Ctrl+O"] {
            assert!(!output.to_string().contains(text));
        }
        assert_eq!(fs::read_to_string(file)?,js);
        assert!(!root.join("desktop-client").exists());
        Ok(())
    }

    #[test]
    fn ambiguous_sources_and_invalid_preferences_are_flagged_without_echoing_source() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let d = dir.path();
        fs::create_dir(d.join("plugins"))?;
        symlink(d,d.join("plugins/linked"))?;
        fs::write(d.join("config.toml"),"[plugins]\ntheme='nord'\nenabled=['linked','../bad']")?;
        fs::write(d.join("keys.toml"),"[bindings]\nkey='x'")?;
        let output = report(d)?;
        assert_eq!(output["review"],3);
        assert_eq!(output["themeTokens"],1);
        assert!(!output.to_string().contains("../bad"));
        fs::write(d.join("config.toml"),"token = 'invalidSECRET")?;
        let error = report(d).unwrap_err();
        assert!(!format!("{error:#}").contains("invalidSECRET"));
        Ok(())
    }

    #[test]
    fn hints_do_not_split_unicode_and_cover_the_published_api() {
        let prefix="ø".repeat(32767);
        let source=format!("{prefix}🌙saturn.slot('titlebar')");
        assert!(hints(&source).is_empty());
        assert_eq!(hints(super::super::PLUGIN_JS).len(),3);
        let docs=include_str!("../../../../docs/plugins.md");
        for h in HINTS {
            assert!(docs.contains(&format!("`{}",h.api)),"{}",h.api);
        }
    }
}
