//! Short, nonblocking local profile writes. Explicitly unlock at the end of
//! the transaction even if a concurrent child inherited the file description
//! between fork and exec. Closing only our own handle would leave it locked.
use anyhow::{Result, ensure};
use rustix::fs::{open, Mode, OFlags};
use std::{fs::File, path::Path};

pub struct FileLock(File);

impl FileLock {
    pub fn acquire(file: File) -> Result<Self> {
        file.try_lock()?;
        Ok(Self(file))
    }

    pub fn for_profile(path:&Path)->Result<Self>{
        let file=File::from(open(path.with_extension("lock"),
            OFlags::CREATE|OFlags::WRONLY|OFlags::CLOEXEC|OFlags::NONBLOCK|OFlags::NOFOLLOW,
            Mode::RUSR|Mode::WUSR)?);
        ensure!(file.metadata()?.is_file(),"Expected a regular lock file");
        Self::acquire(file)
    }
}

impl Drop for FileLock {
    fn drop(&mut self) {
        let _=self.0.unlock();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn lock_expires_even_when_another_handle_is_alive()->Result<()>{
        let dir=tempfile::tempdir()?;
        let file=File::open(dir.path())?;
        let inherited=file.try_clone()?;
        let guard=FileLock::acquire(file)?;
        assert!(FileLock::acquire(File::open(dir.path())?).is_err());
        drop(guard);
        let _next=FileLock::acquire(File::open(dir.path())?)?;
        drop(inherited);
        Ok(())
    }
}
