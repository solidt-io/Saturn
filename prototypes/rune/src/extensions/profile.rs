//! Grants belong to this desktop. A daemon event or synced preference
//! cannot turn on a local script. Pin each choice to its origin and version.
use super::{Package, Slot};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::io::Write;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub(super) struct Grant {
    pub id: String,
    pub slot: Slot,
    version: String,
    // None is a bundled package. A local override never inherits that grant.
    directory: Option<PathBuf>,
    #[serde(default,skip_serializing_if="Option::is_none")]
    stamp: Option<String>,
}

impl Grant {
    pub fn new(package: &Package, root: &Path) -> Self {
        Self {
            id: package.id.clone(),
            slot: package.slot,
            version: package.version.clone(),
            directory: (!package.builtin).then(|| root.join(&package.id)),
            stamp: package.stamp.clone(),
        }
    }
}

#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Profile {
    /// An exact local path. Never resolve a path supplied by another machine.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layout: Option<PathBuf>,
    pub enabled: Vec<Grant>,
}

impl Profile {
    pub fn load(path: &Path) -> Result<Self> {
        use rustix::fs::{open,Mode,OFlags};
        use std::{fs::File,io::Read};
        let file=match open(path,OFlags::RDONLY|OFlags::NOFOLLOW|OFlags::CLOEXEC|OFlags::NONBLOCK,Mode::empty()){
            Ok(fd)=>File::from(fd),
            Err(rustix::io::Errno::NOENT)=>return Ok(Self::default()),
            Err(e)=>return Err(e.into()),
        };
        ensure!(file.metadata()?.is_file(),"Expected a regular extension profile");
        let mut contents=String::new();
        file.take(64*1024+1).read_to_string(&mut contents)?;
        ensure!(contents.len()<=64*1024,"Extension profile exceeds 64 KiB");
        let profile: Self = toml::from_str(&contents).context("Invalid extension profile")?;
        for (i, grant) in profile.enabled.iter().enumerate() {
            ensure!(
                !profile.enabled[..i]
                    .iter()
                    .any(|g| g.slot == grant.slot || g.id == grant.id),
                "Duplicate extension or slot in profile"
            );
        }
        Ok(profile)
    }

    pub fn save(&self, path: &Path, previous: &Self) -> Result<()> {
        let dir = path.parent().context("Missing profile directory")?;
        std::fs::create_dir_all(dir)?;
        ensure!(dir.symlink_metadata()?.is_dir(),"Expected a local profile directory");
        let _lock=saturn_rune::package::FileLock::for_profile(path)
            .context("Extension profile is busy. Refresh and retry.")?;
        ensure!(
            Self::load(path)? == *previous,
            "Another window changed the extension profile. Refresh and retry."
        );
        let mut file = tempfile::NamedTempFile::new_in(dir)?;
        let contents=toml::to_string(self)?;
        ensure!(contents.len()<=64*1024,"Extension profile exceeds 64 KiB");
        file.write_all(contents.as_bytes())?;
        file.as_file().sync_all()?;
        file.persist(path)?;
        std::fs::File::open(dir)?.sync_all()?;
        Ok(())
    }
}
