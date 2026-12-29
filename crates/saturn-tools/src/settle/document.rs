//! A wiki draft can outlive the session that created it. Complete only the
//! original placeholder in that exact file, never a user's subsequent edit.
use std::fs::{self, File};
use std::io::{Read, Write};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, ensure};
use tempfile::NamedTempFile;

use super::{PENDING, SettleFacts, render};

pub struct Draft {
    path: PathBuf,
    file: File,
    original: String,
    marker: Option<usize>,
}

fn stage(path: &Path, text: &str) -> Result<NamedTempFile> {
    let dir = path.parent().context("Missing wiki directory")?;
    ensure!(
        fs::symlink_metadata(dir)?.is_dir(),
        "The wiki sessions directory is a link or file"
    );
    let mut temp = NamedTempFile::new_in(dir)?;
    temp.write_all(text.as_bytes())?;
    temp.as_file().sync_data()?;
    Ok(temp)
}

impl Draft {
    /// Install a complete document under a previously unused name.
    pub fn create(path: &str, facts: &SettleFacts) -> Result<Self> {
        let path = PathBuf::from(path);
        fs::DirBuilder::new()
            .mode(0o700)
            .recursive(true)
            .create(path.parent().context("Missing wiki directory")?)?;
        let (original, marker) = render(facts);
        let file = stage(&path, &original)?.persist_noclobber(&path)?;
        Ok(Self {
            path,
            file,
            original,
            marker,
        })
    }

    pub fn markdown(&self) -> &str {
        &self.original
    }

    fn unchanged(&self) -> Result<()> {
        let saved = self.file.metadata()?;
        let current = File::options()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(&self.path)
            .context("The wiki draft was removed or moved")?;
        let info = current.metadata()?;
        let mut bytes = vec![];
        if info.is_file()
            && info.ino() == saved.ino()
            && info.dev() == saved.dev()
            && info.len() == self.original.len() as u64
        {
            current.take(info.len() + 1).read_to_end(&mut bytes)?;
        }
        ensure!(
            bytes == self.original.as_bytes(),
            "The wiki draft changed while the summary was being written. Your changes were kept."
        );
        Ok(())
    }

    /// Only roll back a failed database commit when the file is still ours.
    pub fn discard(self) -> Result<()> {
        self.unchanged()?;
        fs::remove_file(self.path)?;
        Ok(())
    }

    pub fn finish(self, summary: &str) -> Result<String> {
        let marker = self.marker.context("Missing summary placeholder")?;
        let mut text = self.original.clone();
        text.replace_range(marker..marker + PENDING.len(), summary.trim());
        let next = stage(&self.path, &text)?;
        self.unchanged()?;
        next.persist(&self.path)?;
        Ok(text)
    }
}
