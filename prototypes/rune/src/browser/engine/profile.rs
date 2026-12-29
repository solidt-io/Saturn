//! Chromium never receives Saturn's home directory, tokens, daemon environment
//! or configured shell. A separate lock serializes close/reopen and clearing.
use anyhow::{Context, Result, bail, ensure};
use std::fs::TryLockError;
use std::fs::{self, File};
use std::io::ErrorKind;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

pub struct Profile {
    _lock: File,
    pub home: PathBuf,
    pub downloads: tempfile::TempDir,
}

fn private(path: &Path) -> Result<()> {
    match fs::DirBuilder::new().mode(0o700).create(path) {
        Ok(()) => (),
        Err(e) if e.kind() == ErrorKind::AlreadyExists => {
            ensure!(
                path.symlink_metadata()?.is_dir(),
                "The browser data path must be a directory"
            );
            fs::set_permissions(path, fs::Permissions::from_mode(0o700))?;
        }
        Err(e) => return Err(e.into()),
    }
    Ok(())
}

impl Profile {
    pub fn open(root: &Path) -> Result<Self> {
        fs::create_dir_all(root.parent().context("Missing browser profile directory")?)?;
        private(root)?;
        let lock = File::options()
            .create(true)
            .write(true)
            .truncate(false)
            .mode(0o600)
            .custom_flags(
                rustix::fs::OFlags::NOFOLLOW.bits() as i32
                    | rustix::fs::OFlags::NONBLOCK.bits() as i32,
            )
            .open(root.join("lease"))?;
        ensure!(lock.metadata()?.is_file(), "Invalid browser lease");
        let start = Instant::now();
        loop {
            match lock.try_lock() {
                Ok(()) => break,
                Err(TryLockError::WouldBlock) if start.elapsed() < Duration::from_secs(2) => {
                    std::thread::sleep(Duration::from_millis(32))
                }
                Err(TryLockError::WouldBlock) => {
                    bail!("Saturn's browser is already running in another window")
                }
                Err(TryLockError::Error(e)) => return Err(e.into()),
            }
        }
        let home = root.join("profile");
        private(&home)?;
        private(&home.join("chromium"))?;
        let downloads = tempfile::Builder::new()
            .prefix("staging-")
            .tempdir_in(&home)?;
        Ok(Self {
            _lock: lock,
            home,
            downloads,
        })
    }
    pub fn clear(root: &Path) -> Result<()> {
        let profile = Self::open(root)?;
        fs::remove_dir_all(&profile.home)?;
        Ok(())
    }
}

pub fn suggested_name(value: &str) -> String {
    let name = value
        .trim()
        .chars()
        .filter(|c| {
            !c.is_control() && !matches!(c,'/'|'\\'|'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')
        })
        .take(128)
        .collect::<String>();
    let name = name.trim_start_matches(['.', ' ']);
    let mut limit = name.len().min(160);
    while !name.is_char_boundary(limit) {
        limit -= 1
    }
    if limit == 0 {
        "download".to_owned()
    } else {
        name[..limit].to_owned()
    }
}

pub fn save(path: &Path, name: &str, folder: &Path) -> Result<PathBuf> {
    // Downloads arrive as server-independent UUIDs in a private directory.
    // Copy through a private file, then install without following or replacing
    // any existing file in Downloads. The destination may be on another disk.
    let mut input = File::options()
        .read(true)
        .custom_flags(
            rustix::fs::OFlags::NOFOLLOW.bits() as i32 | rustix::fs::OFlags::NONBLOCK.bits() as i32,
        )
        .open(path)?;
    ensure!(input.metadata()?.is_file(), "Invalid browser download");
    fs::create_dir_all(folder)?;
    let mut prepared = tempfile::NamedTempFile::new_in(folder)?;
    std::io::copy(&mut input, &mut prepared)?;
    prepared.as_file().sync_all()?;
    let name = suggested_name(name);
    let (stem, ext) = name
        .rfind('.')
        .map(|i| name.split_at(i))
        .unwrap_or((&name, ""));
    for n in 0..1000 {
        let candidate = folder.join(if n == 0 {
            name.clone()
        } else {
            format!("{stem} ({n}){ext}")
        });
        match prepared.persist_noclobber(&candidate) {
            Ok(_) => {
                let _ = fs::remove_file(path);
                return Ok(candidate);
            }
            Err(e) if e.error.kind() == ErrorKind::AlreadyExists => prepared = e.file,
            Err(e) => return Err(e.error.into()),
        }
    }
    bail!("Too many downloads with this name")
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn profile_clearing_does_not_follow_links_or_remove_saved_downloads() -> Result<()> {
        let root = tempfile::tempdir()?;
        let data = root.path().join("browser");
        let saved = root.path().join("Downloads");
        let profile = Profile::open(&data)?;
        let from = profile.downloads.path().join("id");
        fs::write(&from, b"existing")?;
        let a = save(&from, "report.txt", &saved)?;
        fs::write(&from, b"new")?;
        let b = save(&from, "../report.txt", &saved)?;
        assert_eq!(b, saved.join("report (1).txt"));
        assert_eq!(fs::read(&a)?, b"existing");
        fs::write(profile.home.join("cookie"), b"private")?;
        let staging = profile.home.join("staging-crash");
        fs::create_dir(&staging)?;
        fs::write(staging.join("partial"), b"unsaved")?;
        drop(profile);
        Profile::clear(&data)?;
        assert!(!staging.exists());
        assert!(!data.join("profile/cookie").exists());
        std::os::unix::fs::symlink(&saved, data.join("profile"))?;
        assert!(Profile::clear(&data).is_err());
        assert_eq!(fs::read(&b)?, b"new");
        Ok(())
    }
}
