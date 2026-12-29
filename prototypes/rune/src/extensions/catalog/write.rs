//! Writes are explicit editor actions. Keep the directory open from
//! validation through publication, including cleanup of incomplete files.
use super::*;
use rustix::{
    fd::AsFd,
    fs::{FlockOperation, fchmod, flock, fstat, mkdirat, renameat, unlinkat},
};
use std::io::Write;
use std::sync::atomic::{AtomicU64, Ordering};

fn same_entry(dir: &OwnedFd, name: &str, fd: impl AsFd) -> Result<bool> {
    let a = fstat(fd)?;
    let b = statat(dir, name, AtFlags::SYMLINK_NOFOLLOW)?;
    Ok(a.st_dev == b.st_dev && a.st_ino == b.st_ino)
}

struct NewFile<'a> {
    dir: &'a OwnedFd,
    name: &'a str,
    file: File,
    keep: bool,
}

impl<'a> NewFile<'a> {
    fn write(dir: &'a OwnedFd, name: &'a str, text: &str, mode: Mode) -> Result<Self> {
        let flags =
            OFlags::CREATE | OFlags::EXCL | OFlags::WRONLY | OFlags::CLOEXEC | OFlags::NOFOLLOW;
        let fd = openat(dir, name, flags, Mode::RUSR | Mode::WUSR)?;
        let mut next = Self {
            dir,
            name,
            file: fd.into(),
            keep: false,
        };
        next.file.write_all(text.as_bytes())?;
        fchmod(&next.file, mode)?;
        next.file.sync_all()?;
        Ok(next)
    }
}

impl Drop for NewFile<'_> {
    fn drop(&mut self) {
        if !self.keep && same_entry(self.dir, self.name, &self.file).unwrap_or(false) {
            let _ = unlinkat(self.dir, self.name, AtFlags::empty());
        }
    }
}

pub(crate) fn create(root: &Path, id: &str, slot: Slot, code: &str) -> Result<()> {
    ensure!(
        valid_id(id),
        "Choose a lowercase ID using letters, digits, - and _"
    );
    ensure!(code.len() <= LIMIT, "{SCRIPT} exceeds 64 KiB");
    let manifest = toml::to_string(&Manifest {
        name: id.into(),
        description: String::new(),
        version: "0.1.0".into(),
        api: 1,
        slot,
    })?;
    std::fs::create_dir_all(root)?;
    let root = directory(root)?.context("Missing extensions directory")?;
    mkdirat(&root, id, Mode::RWXU).with_context(|| format!("Cannot create extension {id}"))?;
    let dir = openat(&root, id, flags() | OFlags::DIRECTORY, Mode::empty())?;
    let result = (|| {
        // Discovery starts with plugin.toml, so create the script first.
        let mode = Mode::RUSR | Mode::WUSR;
        let mut script = NewFile::write(&dir, SCRIPT, code, mode)?;
        let mut manifest = NewFile::write(&dir, MANIFEST, &manifest, mode)?;
        ensure!(same_entry(&root, id, &dir)?, "Extension directory changed");
        script.keep = true;
        manifest.keep = true;
        Ok(())
    })();
    if result.is_err() && same_entry(&root, id, &dir).unwrap_or(false) {
        // Never recursively delete a folder that another program may have edited.
        let _ = unlinkat(&root, id, AtFlags::REMOVEDIR);
    }
    result
}

pub(crate) fn save(root: &Path, pkg: &Package, original: &str, code: &str) -> Result<()> {
    ensure!(
        !pkg.builtin && pkg.error.is_none(),
        "This extension is read-only"
    );
    ensure!(code.len() <= LIMIT, "{SCRIPT} exceeds 64 KiB");
    let root = directory(root)?.context("Missing extensions directory")?;
    let origin = resolve(Some(&root), &[], &pkg.id)?.context("Extension removed")?;
    let Origin::Local(dir) = &origin else {
        anyhow::bail!("Expected a local extension")
    };
    // Two Saturn windows must not both validate the same original then rename.
    flock(dir, FlockOperation::NonBlockingLockExclusive)
        .context("This extension is busy. Retry saving.")?;
    ensure!(
        origin.package(&pkg.id)? == *pkg,
        "Extension changed. Refresh the list."
    );
    let stat = statat(dir, SCRIPT, AtFlags::SYMLINK_NOFOLLOW)?;
    let mode = Mode::from_raw_mode(stat.st_mode) & (Mode::RWXU | Mode::RWXG | Mode::RWXO);
    static SERIAL: AtomicU64 = AtomicU64::new(0);
    let name = format!(
        ".ui.rn.{}.{}",
        std::process::id(),
        SERIAL.fetch_add(1, Ordering::Relaxed)
    );
    let mut next = NewFile::write(dir, &name, code, mode)?;
    ensure!(
        same_entry(&root, &pkg.id, dir)?
            && same_entry(dir, &name, &next.file)?
            && origin.package(&pkg.id)? == *pkg,
        "Extension changed. Refresh the list."
    );
    let contents = read(dir, SCRIPT)?;
    let current = statat(dir, SCRIPT, AtFlags::SYMLINK_NOFOLLOW)?;
    ensure!(
        stat.st_dev == current.st_dev
            && stat.st_ino == current.st_ino
            && stat.st_mode == current.st_mode
            && contents == original,
        "{SCRIPT} changed on disk. Reload it before saving."
    );
    renameat(dir, &name, dir, SCRIPT)?;
    next.keep = true;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        fs,
        os::unix::fs::{MetadataExt, PermissionsExt, symlink},
    };

    #[test]
    fn creates_new_packages_only() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path().join("extensions");
        for id in ["", "UPPER", "a/b", "../escape", "/absolute"] {
            assert!(create(&root, id, Slot::Toolbar, "bad").is_err());
        }
        assert!(create(&root, "large", Slot::Toolbar, &"x".repeat(LIMIT + 1)).is_err());
        assert!(!root.exists());
        create(&root, "clock", Slot::Statusbar, "untested source")?;
        let pkg = scan(&root, &[])?.remove(0);
        assert_eq!(pkg.name, "clock");
        assert_eq!(pkg.version, "0.1.0");
        assert_eq!(pkg.slot, Slot::Statusbar);
        fs::create_dir(root.join("folder"))?;
        fs::write(root.join("file"), "unrelated")?;
        symlink(temp.path(), root.join("link"))?;
        for id in ["clock", "folder", "file", "link"] {
            assert!(create(&root, id, Slot::Toolbar, "overwrite").is_err());
        }
        assert_eq!(fs::read_to_string(root.join("file"))?, "unrelated");
        assert_eq!(source(&root, &[], &pkg)?, "untested source");
        assert!(!temp.path().join(SCRIPT).exists());
        Ok(())
    }

    #[test]
    fn atomic_saves_preserve_modes_and_reject_stale_edits() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path();
        create(root, "notes", Slot::Toolbar, "old")?;
        let pkg = scan(root, &[])?.remove(0);
        let path = root.join("notes/ui.rn");
        fs::set_permissions(&path, fs::Permissions::from_mode(0o754))?;
        let before = File::open(&path)?;
        save(root, &pkg, "old", "new")?;
        assert_ne!(before.metadata()?.ino(), path.metadata()?.ino());
        assert_eq!(path.metadata()?.mode() & 0o777, 0o754);
        assert!(save(root, &pkg, "old", "stale").is_err());
        assert!(save(root, &pkg, "new", &"x".repeat(LIMIT + 1)).is_err());
        let manifest = root.join("notes/plugin.toml");
        fs::write(
            &manifest,
            fs::read_to_string(&manifest)?.replace("toolbar", "statusbar"),
        )?;
        assert!(save(root, &pkg, "new", "wrong slot").is_err());
        assert_eq!(fs::read_to_string(&path)?, "new");
        assert_eq!(fs::read_dir(root.join("notes"))?.count(), 2);
        Ok(())
    }

    #[test]
    fn concurrent_windows_cannot_publish_from_the_same_original() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path();
        create(root, "notes", Slot::Toolbar, "old")?;
        let pkg = scan(root, &[])?.remove(0);
        let start = std::sync::Barrier::new(2);
        let attempt = |text| {
            start.wait();
            save(root, &pkg, "old", text).is_ok()
        };
        let (left, right) = std::thread::scope(|scope| {
            let first = scope.spawn(|| attempt("first"));
            let second = attempt("second");
            (first.join().unwrap(), second)
        });
        assert_ne!(left, right);
        assert_eq!(
            source(root, &[], &pkg)?,
            if left { "first" } else { "second" }
        );
        Ok(())
    }

    #[test]
    fn rejects_read_only_packages_links_and_non_regular_scripts() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path();
        create(root, "notes", Slot::Toolbar, "old")?;
        let mut pkg = scan(root, &[])?.remove(0);
        pkg.builtin = true;
        assert!(save(root, &pkg, "old", "new").is_err());
        pkg.builtin = false;
        let path = root.join("notes/ui.rn");
        let outside = root.join("unrelated");
        fs::rename(&path, &outside)?;
        symlink(&outside, &path)?;
        assert!(save(root, &pkg, "old", "new").is_err());
        assert!(path.is_symlink());
        fs::remove_file(&path)?;
        fs::create_dir(&path)?;
        assert!(save(root, &pkg, "old", "new").is_err());
        assert!(path.is_dir());
        assert_eq!(fs::read_to_string(outside)?, "old");
        Ok(())
    }
}
