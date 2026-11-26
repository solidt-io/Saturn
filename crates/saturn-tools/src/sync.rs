//! Copies settings from one machine's config folder to another's: the app's settings, keys.toml, and the plugins
//! folder with `[plugins]`. Settings that name this machine's own setup (`sync_*` under `[app]`) stay where they are.

use std::path::{Component, Path};

use anyhow::{Context, ensure};
use saturn_base::config::{read_raw, sub_table, table, write_raw};
use saturn_base::protocol::{PluginBundle, SyncBundle, SyncFile, SyncPart, SyncResult};
use serde_json::Value;

use crate::keys::keys_file;
use crate::plugins::{plugins_dir, valid_id};

const MAX_FILE: u64 = 2 << 20;
const MAX_TOTAL: usize = 16 << 20;

fn own(key: &str) -> bool {
    key.starts_with("sync_")
}

fn shared_app(raw: &toml::Table) -> toml::Table {
    table(raw, "app")
        .iter()
        .filter(|(k, _)| !own(k))
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect()
}

fn walk(root: &Path, dir: &Path, out: &mut Vec<SyncFile>, total: &mut usize) -> anyhow::Result<()> {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return Ok(());
    };
    let mut entries: Vec<_> = rd.flatten().collect();
    entries.sort_by_key(|e| e.file_name());
    for e in entries {
        let name = e.file_name();
        if name.to_string_lossy().starts_with('.') {
            continue;
        }
        let path = e.path();
        let ft = e.file_type()?;
        if ft.is_dir() {
            walk(root, &path, out, total)?;
            continue;
        }
        if !ft.is_file() || e.metadata()?.len() > MAX_FILE {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(&path) else {
            continue;
        };
        *total += text.len();
        ensure!(
            *total <= MAX_TOTAL,
            "the plugins folder is over {} MB",
            MAX_TOTAL >> 20
        );
        let rel = path.strip_prefix(root)?.to_string_lossy().into_owned();
        out.push(SyncFile { path: rel, text });
    }
    Ok(())
}

pub fn export(config: &Path, machine: &str, parts: &[SyncPart]) -> anyhow::Result<SyncBundle> {
    let raw = read_raw(config)?;
    let mut b = SyncBundle {
        machine: machine.into(),
        ..Default::default()
    };
    for part in parts {
        match part {
            SyncPart::App => b.app = Some(serde_json::to_value(shared_app(&raw))?),
            SyncPart::Keys => {
                b.keys = Some(std::fs::read_to_string(keys_file(config)).unwrap_or_default())
            }
            SyncPart::Plugins => {
                let dir = plugins_dir(config);
                let mut files = Vec::new();
                walk(&dir, &dir, &mut files, &mut 0)?;
                b.plugins = Some(PluginBundle {
                    config: serde_json::to_value(table(&raw, "plugins"))?,
                    files,
                });
            }
        }
    }
    Ok(b)
}

/// A path inside the plugins folder that starts with a plugin's folder and cannot climb out of it.
fn safe(path: &str) -> bool {
    let p = Path::new(path);
    let mut parts = p.components();
    matches!(parts.next(), Some(Component::Normal(first)) if valid_id(&first.to_string_lossy()))
        && parts.clone().next().is_some()
        && parts.all(|c| matches!(c, Component::Normal(_)))
}

fn to_table(v: &Value, what: &str) -> anyhow::Result<toml::Table> {
    match toml::Value::try_from(v).with_context(|| format!("{what} is not valid"))? {
        toml::Value::Table(t) => Ok(t),
        _ => anyhow::bail!("{what} is not a table"),
    }
}

/// Writes what the bundle holds and reports what changed. Nothing is written, so nothing is announced, when a part is
/// already the same, which keeps two machines that sync to each other from echoing forever. Plugin files are added or
/// replaced but never deleted.
pub fn import(config: &Path, b: &SyncBundle) -> anyhow::Result<SyncResult> {
    for f in b.plugins.iter().flat_map(|p| &p.files) {
        ensure!(
            safe(&f.path),
            "a plugin file path is not allowed: {:?}",
            f.path
        );
    }
    let mut r = SyncResult::default();
    let mut raw = read_raw(config)?;
    let mut dirty = false;
    if let Some(app) = &b.app {
        let theirs = to_table(app, "app settings")?;
        if theirs != shared_app(&raw) {
            let t = sub_table(&mut raw, &["app"]);
            t.retain(|k, _| own(k));
            t.extend(theirs);
            r.app = true;
            dirty = true;
        }
    }
    if let Some(keys) = &b.keys {
        keys.parse::<toml::Table>()
            .context("keys.toml from the other machine")?;
        let f = keys_file(config);
        if std::fs::read_to_string(&f).unwrap_or_default() != *keys {
            std::fs::create_dir_all(config)?;
            std::fs::write(&f, keys)?;
            r.keys = true;
        }
    }
    if let Some(p) = &b.plugins {
        let theirs = to_table(&p.config, "[plugins]")?;
        if theirs != *table(&raw, "plugins") {
            raw.insert("plugins".into(), toml::Value::Table(theirs));
            r.plugins = true;
            dirty = true;
        }
        let dir = plugins_dir(config);
        for f in &p.files {
            let dest = dir.join(&f.path);
            if std::fs::read_to_string(&dest).ok().as_deref() == Some(f.text.as_str()) {
                continue;
            }
            std::fs::create_dir_all(dest.parent().unwrap())?;
            std::fs::write(&dest, &f.text)?;
            r.files += 1;
            r.plugins = true;
        }
    }
    if dirty {
        write_raw(config, &raw)?;
    }
    Ok(r)
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: &[SyncPart] = &[SyncPart::App, SyncPart::Keys, SyncPart::Plugins];

    #[test]
    fn copies_settings_once_and_keeps_the_machines_own() {
        let a = tempfile::tempdir().unwrap();
        let b = tempfile::tempdir().unwrap();
        std::fs::write(
            a.path().join("config.toml"),
            "port = 1\n[app]\nsend_key = \"mod-enter\"\nsync_to = [\"b\"]\n[plugins]\nenabled = [\"focus\"]\n",
        )
        .unwrap();
        std::fs::write(
            a.path().join("keys.toml"),
            "[bindings]\n\"palette.open\" = \"Ctrl+K\"\n",
        )
        .unwrap();
        std::fs::create_dir_all(a.path().join("plugins/focus")).unwrap();
        std::fs::write(
            a.path().join("plugins/focus/main.js"),
            "export default () => {}\n",
        )
        .unwrap();
        std::fs::write(
            b.path().join("config.toml"),
            "port = 2\n[app]\nreasoning = \"hidden\"\nsync_auto = true\n",
        )
        .unwrap();

        let bundle = export(a.path(), "a", ALL).unwrap();
        assert!(bundle.app.as_ref().unwrap().get("sync_to").is_none());
        let r = import(b.path(), &bundle).unwrap();
        assert_eq!(
            r,
            SyncResult {
                app: true,
                keys: true,
                plugins: true,
                files: 1
            }
        );

        let raw = read_raw(b.path()).unwrap();
        assert_eq!(raw["port"].as_integer(), Some(2));
        let app = table(&raw, "app");
        assert_eq!(app["send_key"].as_str(), Some("mod-enter"));
        assert!(app.get("reasoning").is_none());
        assert_eq!(app["sync_auto"].as_bool(), Some(true));
        assert!(b.path().join("plugins/focus/main.js").exists());
        assert!(
            std::fs::read_to_string(b.path().join("keys.toml"))
                .unwrap()
                .contains("Ctrl+K")
        );

        assert_eq!(import(b.path(), &bundle).unwrap(), SyncResult::default());
    }

    #[test]
    fn refuses_paths_that_leave_the_plugins_folder() {
        for bad in ["../x", "/etc/x", "focus/../../x", "Bad Id/x", "focus"] {
            assert!(!safe(bad), "{bad}");
        }
        assert!(safe("focus/main.js") && safe("focus/img/a.svg"));
        let b = tempfile::tempdir().unwrap();
        let bundle = SyncBundle {
            plugins: Some(PluginBundle {
                config: serde_json::json!({}),
                files: vec![SyncFile {
                    path: "../evil".into(),
                    text: String::new(),
                }],
            }),
            ..Default::default()
        };
        assert!(import(b.path(), &bundle).is_err());
    }
}
