//! Local manifests and bundled copies share a namespace. Discovery never reads
//! script contents. Activation resolves the package again using the granted ID.
use anyhow::{Context, Result, ensure};
use rustix::{
    fd::OwnedFd,
    fs::{AtFlags, CWD, Dir, FileType, Mode, OFlags, openat, statat},
    io::Errno,
};
use saturn_tools::plugins::valid_id;
use serde::{Deserialize, Serialize};
use std::{collections::BTreeSet, fs::File, io::Read, path::Path};

mod write;
pub(crate) use write::{create, save};

const MANIFEST: &str = "plugin.toml";
const SCRIPT: &str = "ui.rn";
const LIMIT: usize = 64 * 1024;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Slot {
    Toolbar,
    Statusbar,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Package {
    pub id: String,
    pub name: String,
    pub description: String,
    pub version: String,
    pub slot: Slot,
    pub builtin: bool,
    pub stamp: Option<String>,
    pub error: Option<String>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    api: u64,
    #[serde(default)]
    name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    description: String,
    version: String,
    slot: Slot,
}

// Resolve each fixed leaf relative to its already-open parent. A symlink swap
// between discovery and activation must never redirect a read outside the tree.
fn flags() -> OFlags {
    OFlags::RDONLY | OFlags::CLOEXEC | OFlags::NOFOLLOW | OFlags::NONBLOCK
}

fn directory(path: &Path) -> Result<Option<OwnedFd>> {
    match openat(
        CWD,
        path.components().as_path(),
        flags() | OFlags::DIRECTORY,
        Mode::empty(),
    ) {
        Ok(dir) => Ok(Some(dir)),
        Err(Errno::NOENT) => Ok(None),
        Err(e) => Err(e).with_context(|| format!("Cannot open {}", path.display())),
    }
}

fn check_file(dir: &OwnedFd, name: &str) -> Result<()> {
    let stat = statat(dir, name, AtFlags::SYMLINK_NOFOLLOW).with_context(|| name.to_owned())?;
    ensure!(
        FileType::from_raw_mode(stat.st_mode).is_file(),
        "{name} must be a regular file"
    );
    ensure!(stat.st_size as u64 <= LIMIT as u64, "{name} exceeds 64 KiB");
    Ok(())
}

fn read(dir: &OwnedFd, name: &str) -> Result<String> {
    check_file(dir, name)?;
    let fd = openat(dir, name, flags(), Mode::empty()).with_context(|| name.to_owned())?;
    let file = File::from(fd);
    ensure!(file.metadata()?.is_file(), "{name} must be a regular file");
    let mut text = String::new();
    file.take(LIMIT as u64 + 1)
        .read_to_string(&mut text)
        .with_context(|| name.to_owned())?;
    ensure!(text.len() <= LIMIT, "{name} exceeds 64 KiB");
    Ok(text)
}

enum Origin<'a> {
    Local(OwnedFd),
    Bundled(&'a str, &'a str),
}

fn resolve<'a>(
    root: Option<&OwnedFd>,
    bundled: &[(&str, &'a str, &'a str)],
    id: &str,
) -> Result<Option<Origin<'a>>> {
    ensure!(valid_id(id), "Invalid extension ID");
    if let Some(root) = root {
        let kind = match statat(root, id, AtFlags::SYMLINK_NOFOLLOW) {
            Err(Errno::NOENT) => None,
            result => Some(FileType::from_raw_mode(result?.st_mode)),
        };
        ensure!(
            !kind.is_some_and(|k| k.is_symlink()),
            "Extension directories cannot be symlinks"
        );
        if kind.is_some_and(|k| k.is_dir()) {
            let dir = openat(root, id, flags() | OFlags::DIRECTORY, Mode::empty())?;
            match statat(&dir, MANIFEST, AtFlags::SYMLINK_NOFOLLOW) {
                Err(Errno::NOENT) => {}
                result => {
                    result?;
                    return Ok(Some(Origin::Local(dir)));
                }
            }
        }
    }
    Ok(bundled
        .iter()
        .find(|p| p.0 == id)
        .map(|p| Origin::Bundled(p.1, p.2)))
}

impl Origin<'_> {
    fn package(&self, id: &str) -> Result<Package> {
        let text = match self {
            Self::Local(dir) => read(dir, MANIFEST)?,
            Self::Bundled(text, _) => {
                ensure!(text.len() <= LIMIT, "{MANIFEST} exceeds 64 KiB");
                text.to_string()
            }
        };
        let m: Manifest =
            toml::from_str(&text).map_err(|e| anyhow::anyhow!("{MANIFEST} · {}", e.message()))?;
        ensure!(m.api == 1, "{MANIFEST} requires api = 1");
        ensure!(
            !m.version.trim().is_empty(),
            "{MANIFEST} requires a version"
        );
        let script = match self {
            Self::Local(dir) => check_file(dir, SCRIPT),
            Self::Bundled(_, code) if code.len() > LIMIT => {
                Err(anyhow::anyhow!("{SCRIPT} exceeds 64 KiB"))
            }
            Self::Bundled(..) => Ok(()),
        };
        Ok(Package {
            id: id.into(),
            name: if m.name.trim().is_empty() {
                id.into()
            } else {
                m.name
            },
            description: m.description,
            version: m.version,
            slot: m.slot,
            builtin: matches!(self, Self::Bundled(..)),
            stamp: match self {
                Self::Local(dir)=>{
                    let stat=rustix::fs::fstat(dir)?;
                    Some(format!("{}:{}",stat.st_dev,stat.st_ino))
                },
                Self::Bundled(..)=>None,
            },
            error: script.err().map(|e| format!("{e:#}")),
        })
    }
}

pub(crate) fn scan(root: &Path, bundled: &[(&str, &str, &str)]) -> Result<Vec<Package>> {
    let root = directory(root)?;
    let mut ids = BTreeSet::new();
    if let Some(dir) = &root {
        for entry in Dir::read_from(dir)? {
            if let Ok(id) = entry?.file_name().to_str()
                && valid_id(id)
            {
                ids.insert(id.to_owned());
            }
        }
    }
    Ok(list(root.as_ref(), bundled, ids))
}

/// Recovery mode must skip even looking for local overrides.
pub(crate) fn bundled(bundled: &[(&str, &str, &str)]) -> Vec<Package> {
    list(None, bundled, BTreeSet::new())
}

fn list(
    root: Option<&OwnedFd>,
    bundled: &[(&str, &str, &str)],
    mut ids: BTreeSet<String>,
) -> Vec<Package> {
    for (id, _, _) in bundled {
        if valid_id(id) {
            ids.insert(id.to_string());
        }
    }
    let mut packages = Vec::new();
    for id in ids {
        let Some(origin) = resolve(root, bundled, &id).transpose() else {
            continue;
        };
        // The daemon package catalog owns manifests with an explicit
        // package ID. Do not list the same package as a broken desktop bar.
        if let Ok(Origin::Local(dir))=&origin
            && let Ok(text)=read(dir,MANIFEST)
            && let Ok(table)=text.parse::<toml::Table>()
            && table.contains_key("id") && !table.contains_key("slot")
        {
            continue;
        }
        let builtin = matches!(origin, Ok(Origin::Bundled(..)));
        let pkg = origin
            .and_then(|o| o.package(&id))
            .unwrap_or_else(|e| Package {
                name: id.clone(),
                id,
                builtin,
                stamp:None,
                description: String::new(),
                version: String::new(),
                slot: Slot::Statusbar,
                error: Some(format!("{e:#}")),
            });
        packages.push(pkg);
    }
    packages
}

pub(crate) fn source(root: &Path, bundled: &[(&str, &str, &str)], pkg: &Package) -> Result<String> {
    ensure!(
        pkg.error.is_none(),
        "Fix the extension before activating it"
    );
    let root = directory(root)?;
    let origin = resolve(root.as_ref(), bundled, &pkg.id)?.context("Extension removed")?;
    let verify = || -> Result<()> {
        ensure!(
            origin.package(&pkg.id)? == *pkg,
            "Extension changed. Refresh the list."
        );
        Ok(())
    };
    verify()?;
    match &origin {
        Origin::Bundled(_, code) => Ok(code.to_string()),
        Origin::Local(dir) => {
            let code = read(dir, SCRIPT)?;
            verify()?;
            Ok(code)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, os::unix::fs::symlink};

    const VALID: &str = "api = 1\nversion = '0.2.0'\nslot = 'toolbar'\n";
    const STOCK: &[(&str, &str, &str)] = &[("clock", VALID, "shipped")];

    fn install(root: &Path) -> Result<()> {
        fs::create_dir_all(root.join("clock"))?;
        fs::write(root.join("clock/plugin.toml"), VALID)?;
        fs::write(root.join("clock/ui.rn"), "local")?;
        Ok(())
    }

    #[test]
    fn local_override_never_inherits_bundled_identity() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path().join("extensions");
        let shipped = bundled(STOCK).remove(0);
        assert_eq!(scan(&root, STOCK)?, std::slice::from_ref(&shipped));
        assert_eq!(source(&root, STOCK, &shipped)?, "shipped");
        install(&root)?;
        let mut packages = scan(&root, STOCK)?;
        assert_eq!(packages.len(), 1);
        let local = packages.remove(0);
        assert!(!local.builtin);
        assert_eq!(source(&root, STOCK, &local)?, "local");
        assert!(source(&root, STOCK, &shipped).is_err());
        fs::write(root.join("clock/plugin.toml"), "broken")?;
        assert!(scan(&root, STOCK)?[0].error.is_some());
        assert!(source(&root, STOCK, &shipped).is_err());
        fs::remove_dir_all(&root)?;
        assert!(source(&root, STOCK, &local).is_err());
        Ok(())
    }

    #[test]
    fn invalid_manifests_and_missing_scripts_are_visible() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path();
        for (id, manifest) in [
            ("bad ID", VALID.to_string()),
            ("absent", format!("{VALID}name='Missing script'")),
            ("unknown", format!("{VALID}dependencies=[]")),
            ("api", VALID.replace("api = 1", "api = 2")),
            ("slot", VALID.replace("toolbar", "sidebar")),
            ("version", VALID.replace("0.2.0", " ")),
        ] {
            fs::create_dir(root.join(id))?;
            fs::write(root.join(id).join(MANIFEST), manifest)?;
            if id != "absent" {
                fs::write(root.join(id).join(SCRIPT), "source")?;
            }
        }
        fs::create_dir(root.join("empty"))?;
        fs::write(root.join("file"), "unrelated")?;
        let packages = scan(root, &[])?;
        assert_eq!(
            packages.iter().map(|p| p.id.as_str()).collect::<Vec<_>>(),
            ["absent", "api", "slot", "unknown", "version"]
        );
        assert_eq!(packages[0].name, "Missing script");
        assert!(packages[0].error.as_ref().unwrap().contains(SCRIPT));
        for p in &packages {
            assert!(p.error.is_some());
            assert!(source(root, &[], p).is_err());
        }
        Ok(())
    }

    #[test]
    fn activation_reads_live_code_only_for_the_approved_manifest() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path();
        install(root)?;
        let pkg = scan(root, &[])?.remove(0);
        assert_eq!(pkg.slot, Slot::Toolbar);
        assert_eq!(pkg.name, "clock");
        fs::write(root.join("clock/ui.rn"), "saved")?;
        assert_eq!(source(root, &[], &pkg)?, "saved");
        for changed in [
            VALID.replace("toolbar", "statusbar"),
            VALID.replace("0.2.0", "0.3.0"),
            format!("{VALID}description='new'"),
            format!("{VALID}name='other'"),
        ] {
            fs::write(root.join("clock/plugin.toml"), changed)?;
            assert!(source(root, &[], &pkg).is_err());
        }
        Ok(())
    }

    #[test]
    fn discovery_only_stats_scripts_and_limits_both_files() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path();
        install(root)?;
        let script = root.join("clock/ui.rn");
        fs::write(&script, [0xff])?;
        let pkg = scan(root, &[])?.remove(0);
        assert!(pkg.error.is_none());
        assert!(source(root, &[], &pkg).is_err());
        fs::write(&script, "x".repeat(LIMIT))?;
        assert_eq!(source(root, &[], &pkg)?.len(), LIMIT);
        for name in [SCRIPT, MANIFEST] {
            fs::write(root.join("clock").join(name), "x".repeat(LIMIT + 1))?;
            let issue = scan(root, &[])?.remove(0).error.unwrap();
            assert!(issue.contains(name) && issue.contains("64 KiB"));
            assert!(source(root, &[], &pkg).is_err());
        }
        Ok(())
    }

    #[test]
    fn rejects_links_at_every_level_and_forged_ids() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path().join("extensions");
        install(&root)?;
        let pkg = scan(&root, &[])?.remove(0);
        let mut forged = pkg.clone();
        forged.id = "../clock".into();
        assert!(source(&root, &[], &forged).is_err());
        for child in ["clock/ui.rn", "clock/plugin.toml", "clock"] {
            let path = root.join(child);
            let outside = temp.path().join("outside");
            fs::rename(&path, &outside)?;
            symlink(&outside, &path)?;
            assert!(scan(&root, STOCK)?[0].error.is_some());
            assert!(source(&root, STOCK, &pkg).is_err());
            fs::remove_file(&path)?;
            fs::rename(outside, path)?;
        }
        let link = temp.path().join("linked");
        symlink(&root, &link)?;
        assert!(scan(&link, STOCK).is_err());
        assert!(source(&link, STOCK, &pkg).is_err());
        Ok(())
    }
}
