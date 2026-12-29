use super::{MAX_FILE, MAX_PACKAGE, MAX_PACKAGES, Manifest, id};
use anyhow::{Context, Result, ensure};
use rustix::{
    fd::OwnedFd,
    fs::{CWD, Dir, Mode, OFlags, fstat, openat},
    io::Errno,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{collections::BTreeMap, fs::File, io::Read, path::Path};

const MANIFEST: &str = "plugin.toml";

pub fn digest(text: impl AsRef<[u8]>) -> String {
    format!("{:x}", Sha256::digest(text))
}

fn flags() -> OFlags {
    OFlags::RDONLY | OFlags::CLOEXEC | OFlags::NOFOLLOW | OFlags::NONBLOCK
}

fn root(path: &Path) -> Result<Option<OwnedFd>> {
    match openat(CWD, path, flags() | OFlags::DIRECTORY, Mode::empty()) {
        Err(Errno::NOENT) => Ok(None),
        r => {
            Ok(Some(r.with_context(|| {
                format!("Cannot open {}", path.display())
            })?))
        }
    }
}

pub fn entries(path: &Path) -> Result<Vec<String>> {
    let Some(fd) = root(path)? else {
        return Ok(Vec::new());
    };
    let mut ids = Vec::new();
    for entry in Dir::read_from(&fd)? {
        let entry = entry?;
        let Ok(name) = entry.file_name().to_str() else {
            continue;
        };
        if id(name) {
            ensure!(ids.len() < MAX_PACKAGES, "Too many packages");
            ids.push(name.to_string());
        }
    }
    ids.sort();
    Ok(ids)
}

/// All reads are relative to one directory handle, including during upgrades.
/// Directory replacement cannot silently inherit a running installation.
pub struct Directory {
    fd: OwnedFd,
    name: String,
}

impl Directory {
    pub fn open(path: &Path, name: &str) -> Result<Self> {
        ensure!(id(name), "Invalid package ID");
        let parent = root(path)?.context("No local packages directory")?;
        let fd = openat(parent, name, flags() | OFlags::DIRECTORY, Mode::empty())
            .with_context(|| format!("Cannot open package {name}"))?;
        Ok(Self {
            fd,
            name: name.to_string(),
        })
    }

    pub fn stamp(&self) -> Result<String> {
        let stat = fstat(&self.fd)?;
        Ok(format!("{}:{}", stat.st_dev, stat.st_ino))
    }

    pub(crate) fn read(&self, path: &str) -> Result<String> {
        let mut dir = None;
        let mut parts = path.split('/').peekable();
        while let Some(part) = parts.next() {
            ensure!(id(part), "Invalid path component {part}");
            let parent = dir.as_ref().unwrap_or(&self.fd);
            if parts.peek().is_some() {
                dir = Some(openat(
                    parent,
                    part,
                    flags() | OFlags::DIRECTORY,
                    Mode::empty(),
                )?);
                continue;
            }
            let file = File::from(openat(parent, part, flags(), Mode::empty())?);
            let meta = file.metadata()?;
            ensure!(
                meta.is_file() && meta.len() <= MAX_FILE as u64,
                "{path} must be a regular file up to 64 KiB"
            );
            let mut text = String::new();
            file.take(MAX_FILE as u64 + 1).read_to_string(&mut text)?;
            ensure!(text.len() <= MAX_FILE, "{path} exceeds 64 KiB");
            return Ok(text);
        }
        anyhow::bail!("Empty file path")
    }

    /// Replace one existing Rune entry from a locally opened snapshot. This
    /// does not grant, install, compile or run any of the source.
    pub fn save_entry(&self,stamp:&str,previous:&Release,path:&str,code:&str)->Result<Release>{
        use std::{io::Write,sync::atomic::{AtomicU64,Ordering}};
        use rustix::fs::{renameat,unlinkat,AtFlags};
        static NEXT:AtomicU64=AtomicU64::new(1);
        ensure!(self.stamp()?==stamp && previous.manifest.id==self.name,"The package directory was replaced. Reopen it first.");
        ensure!(previous.manifest.entry.all().any(|entry|entry==path),"Not a Rune entry point");
        let mut next=previous.snapshot.clone();
        next.files.insert(path.into(),code.into());
        let release=next.release()?;
        // dup() would share the Directory's file description, so two saves
        // through it could both enter the transaction and keep it locked.
        let guard = File::from(openat(&self.fd, ".", flags() | OFlags::DIRECTORY, Mode::empty())?);
        let _lock = super::FileLock::acquire(guard).context("Another window is saving this package")?;
        let mut dir=None;
        let mut parts=path.split('/').peekable();
        while parts.peek().is_some() && parts.clone().nth(1).is_some(){
            let name=parts.next().unwrap();
            ensure!(id(name),"Invalid source directory");
            dir=Some(openat(dir.as_ref().unwrap_or(&self.fd),name,flags()|OFlags::DIRECTORY,Mode::empty())?);
        }
        let name=parts.next().context("Missing file name")?;
        ensure!(id(name),"Invalid source file");
        let parent=dir.as_ref().unwrap_or(&self.fd);
        let temp=format!(".saturn-{}-{}.tmp",std::process::id(),NEXT.fetch_add(1,Ordering::Relaxed));
        let mut output=File::from(openat(parent,&temp,OFlags::WRONLY|OFlags::EXCL|OFlags::CREATE|OFlags::CLOEXEC|OFlags::NOFOLLOW,Mode::from_raw_mode(0o600))?);
        let publish=(||->Result<()>{
            output.write_all(code.as_bytes())?;
            output.sync_all()?;
            ensure!(self.snapshot()?==previous.snapshot,"This package changed on disk. Reopen it before saving.");
            renameat(parent,&temp,parent,name)?;
            Ok(())
        })();
        if let Err(e)=publish{
            let _=unlinkat(parent,&temp,AtFlags::empty());
            return Err(e);
        }
        File::from(parent.try_clone()?).sync_all()?;
        Ok(release)
    }

    /// Legacy desktop bars have a slot instead of a package identity.
    pub fn is_bar(&self) -> Result<bool> {
        let text=self.read(MANIFEST)?;
        Ok(text.parse::<toml::Table>().is_ok_and(|t|t.contains_key("slot") && !t.contains_key("id")))
    }

    pub fn manifest(&self) -> Result<Manifest> {
        Manifest::parse(&self.name, &self.read(MANIFEST)?)
    }

    pub fn snapshot(&self) -> Result<Snapshot> {
        Snapshot::read(&self.name, |file| self.read(file))
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, Eq, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Snapshot {
    pub id: String,
    files: BTreeMap<String, String>,
}

impl Snapshot {
    pub fn bundled(id: &str, files: &[(&str, &str)]) -> Result<Self> {
        Self::read(id, |name| {
            files
                .iter()
                .find(|f| f.0 == name)
                .map(|f| f.1.to_string())
                .context("Missing bundled file")
        })
    }

    fn read(id: &str, read: impl Fn(&str) -> Result<String>) -> Result<Self> {
        let manifest = read(MANIFEST)?;
        let m = Manifest::parse(id, &manifest)?;
        let mut size = manifest.len();
        let mut files = BTreeMap::from([(MANIFEST.to_string(), manifest)]);
        for path in m.files() {
            if files.contains_key(path) {
                continue;
            }
            let text = read(path).with_context(|| path.to_string())?;
            size += text.len();
            ensure!(
                text.len() <= MAX_FILE && size <= MAX_PACKAGE,
                "Package exceeds file or package size limit"
            );
            files.insert(path.to_string(), text);
        }
        Ok(Self {
            id: id.to_string(),
            files,
        })
    }

    pub fn release(&self) -> Result<Release> {
        let mut size = 0;
        for text in self.files.values() {
            size += text.len();
            ensure!(
                text.len() <= MAX_FILE && size <= MAX_PACKAGE,
                "Invalid package size"
            );
        }
        let manifest = Manifest::parse(
            &self.id,
            self.files.get(MANIFEST).context("Missing plugin.toml")?,
        )?;
        ensure!(
            manifest.files().all(|n| self.files.contains_key(n)),
            "Incomplete package"
        );
        let checksum = digest(serde_json::to_vec(self)?);
        Ok(Release {
            manifest,
            checksum,
            snapshot: self.clone(),
        })
    }
}

#[derive(Clone, Debug)]
pub struct Release {
    pub manifest: Manifest,
    pub checksum: String,
    pub snapshot: Snapshot,
}

impl Release {
    pub fn file(&self, name: &str) -> Result<&str> {
        self.snapshot
            .files
            .get(name)
            .map(String::as_str)
            .with_context(|| format!("Unknown package file {name}"))
    }

    /// Desktop edits alone must not replace the daemon generation or revoke
    /// active reads. Keep the whole manifest, SQL and every daemon entry in
    /// the binding, even if an author reuses a filename across both hosts.
    pub fn daemon_checksum(&self) -> String {
        let entry = &self.manifest.entry;
        let mut files = self.snapshot.files.iter().collect::<BTreeMap<_,_>>();
        for path in [&entry.ui, &entry.editor].into_iter().flatten() {
            if ![&entry.actions, &entry.workflows, &entry.mcp, &entry.provider]
                .into_iter().flatten().any(|name| name == path)
            {
                files.remove(path);
            }
        }
        digest(serde_json::to_vec(&files).expect("package files contain only strings"))
    }

    /// A development grant covers edits to Rune code only. Migrations,
    /// dependencies, identities, entry points and permissions remain locked.
    pub fn editable_with(&self, next: &Self) -> bool {
        self.manifest == next.manifest
            && self.snapshot.files.iter().all(|(path, text)| {
                path.ends_with(".rn") || next.snapshot.files.get(path) == Some(text)
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn edit_locks_only_the_transaction_even_on_a_stale_save() -> Result<()> {
        let home = tempfile::tempdir()?;
        let root = home.path().join("notes");
        fs::create_dir(&root)?;
        fs::write(root.join(MANIFEST), r#"
api = 1
id = "notes"
name = "Notes"
version = "1.0.0"
grants = ["ui.replace"]
[entry]
ui = "ui.rn"
"#)?;
        fs::write(root.join("ui.rn"), "original")?;
        let first = Directory::open(home.path(), "notes")?;
        let second = Directory::open(home.path(), "notes")?;
        let stamp = first.stamp()?;
        let previous = first.snapshot()?.release()?;
        let next = first.save_entry(&stamp, &previous, "ui.rn", "new")?;
        let error = second.save_entry(&stamp, &previous, "ui.rn", "stale").unwrap_err();
        assert!(error.to_string().contains("changed on disk"));
        let guard = super::super::FileLock::acquire(File::open(&root)?)?;
        assert!(first.save_entry(&stamp, &next, "ui.rn", "racing").is_err());
        drop(guard);
        second.save_entry(&stamp, &next, "ui.rn", "final")?;
        assert_eq!(fs::read_to_string(root.join("ui.rn"))?, "final");
        Ok(())
    }
}
