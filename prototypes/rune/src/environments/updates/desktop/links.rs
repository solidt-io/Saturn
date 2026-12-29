//! The manual installer and the desktop use the same release identities,
//! process lock and recovery record. Only native/current and native/previous move.
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::fs::{self, File};
use std::io::Write;
use std::os::unix::fs::{OpenOptionsExt, symlink};
use std::path::{Path, PathBuf};

use super::{digest_id, read_small};

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Switch {
    current: Option<String>,
    previous: Option<String>,
    target: String,
}

pub(super) struct Lock<'a> {
    pub root: &'a Path,
    _file: File,
}

impl<'a> Lock<'a> {
    pub fn acquire(root: &'a Path) -> Result<Self> {
        for dir in [root.to_owned(), root.join("releases")] {
            ensure!(fs::symlink_metadata(&dir)?.is_dir(), "Invalid native release directory");
        }
        let file=File::options().create(true).write(true).truncate(false).mode(0o600)
            .custom_flags(rustix::fs::OFlags::NOFOLLOW.bits() as i32)
            .open(root.join(".switch.lock"))?;
        ensure!(file.metadata()?.is_file(),"Invalid native release lock");
        file.try_lock().context("Another desktop installation is in progress")?;
        let lock = Self {root,_file:file};
        lock.recover()?;
        Ok(lock)
    }

    pub fn release(&self, key:&str) -> Result<PathBuf> {
        ensure!(digest_id(key), "Invalid desktop release identity");
        Ok(self.root.join("releases").join(key))
    }

    pub fn selected(&self, name:&str)->Result<Option<String>> {
        let path=self.root.join(name);
        let target=match fs::read_link(path) {
            Ok(path)=>path,
            Err(e) if e.kind()==std::io::ErrorKind::NotFound=>return Ok(None),
            Err(e)=>return Err(e).with_context(||format!("Invalid desktop {name} link")),
        };
        let key=target.file_name().and_then(|v|v.to_str()).context("Missing native release identity")?;
        ensure!(digest_id(key)&&target.as_os_str()==Path::new("releases").join(key).as_os_str(),"Unexpected desktop {name} link");
        Ok(Some(key.to_string()))
    }

    fn set(&self,name:&str,key:Option<&str>)->Result<()> {
        let old=self.selected(name)?;
        if let Some(key)=key {
            ensure!(digest_id(key),"Invalid desktop release identity");
            let temp = tempfile::Builder::new().prefix(".link-").tempdir_in(self.root)?;
            let staged = temp.path().join(name);
            symlink(Path::new("releases").join(key), &staged)?;
            fs::rename(staged,self.root.join(name))?;
        } else if old.is_some() {
            fs::remove_file(self.root.join(name))?;
        }
        Ok(())
    }

    fn recover(&self)->Result<()> {
        let path=self.root.join(".switch.json");
        match fs::symlink_metadata(&path) {
            Err(e) if e.kind()==std::io::ErrorKind::NotFound=>return Ok(()),
            other=>ensure!(other?.is_file(),"Invalid native activation journal"),
        }
        let txn:Switch=serde_json::from_slice(&read_small(&path,1024)?)?;
        for key in txn.current.iter().chain(txn.previous.iter()).chain([&txn.target]) {
            ensure!(digest_id(key),"Invalid native activation journal");
        }
        let active=self.selected("current")?;
        let backup=self.selected("previous")?;
        if active==txn.current && (backup==txn.current || backup==txn.previous) {
            if backup!=txn.previous {
                self.set("previous",txn.previous.as_deref())?;
            }
        } else {
            ensure!(active.as_deref()==Some(&txn.target) && backup==txn.current,"The desktop release changed during recovery");
        }
        fs::remove_file(path)?;
        Ok(())
    }

    pub fn activate(&self, target:&str)->Result<()> {
        let current=self.selected("current")?;
        ensure!(current.as_deref()!=Some(target),"That desktop is already selected");
        ensure!(fs::symlink_metadata(self.release(target)?)?.is_dir(),"The desktop release is missing");
        let record=Switch{current,previous:self.selected("previous")?,target:target.to_owned()};
        let mut pending=tempfile::NamedTempFile::new_in(self.root)?;
        pending.write_all(&serde_json::to_vec(&record)?)?;
        pending.as_file().sync_all()?;
        let path=self.root.join(".switch.json");
        pending.persist_noclobber(&path)?;
        if let Err(e)=self.set("previous",record.current.as_deref())
            .and_then(|_|self.set("current",Some(target))) {
            self.recover()?;
            return Err(e);
        }
        fs::remove_file(path)?;
        Ok(())
    }
}
