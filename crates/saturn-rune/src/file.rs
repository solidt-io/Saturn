use std::{
    io::{ErrorKind, Read},
    path::PathBuf,
};

use anyhow::{Result, anyhow, ensure};

type Source = Result<Option<String>, String>;

/// Poll a single local script by content, including saves that replace the file.
/// Keep one instance per script and call it from the worker running the compiler.
pub struct ScriptFile {
    path: PathBuf,
    changes: ScriptChanges,
}

impl ScriptFile {
    pub fn new(path: PathBuf) -> Self {
        Self {
            path,
            changes: ScriptChanges::default(),
        }
    }

    pub fn poll<T>(
        &mut self,
        force: bool,
        compile: impl FnOnce(&str) -> Result<T>,
    ) -> Option<Result<Option<T>>> {
        self.changes.poll(force, || read_file(&self.path), compile)
    }
}

/// The daemon, desktop layout and package host use the same stability
/// checks. Each host supplies its own trusted source reader.
#[derive(Default)]
pub struct ScriptChanges {
    last: Option<Source>,
    pending: Option<Source>,
}

impl ScriptChanges {
    /// Pass `force = true` on startup or an explicit reload. Otherwise edits,
    /// read errors and deletions must appear in two consecutive samples.
    ///
    /// The outer `None` means keep the current state, including diagnostics.
    /// `Some(Ok(None))` means the file is absent. Only publish a new script on
    /// `Some(Ok(Some(script)))`. On error, retain the last working generation.
    pub fn poll<T>(
        &mut self,
        force: bool,
        read: impl Fn() -> Result<Option<String>>,
        compile: impl FnOnce(&str) -> Result<T>,
    ) -> Option<Result<Option<T>>> {
        let source = read().map_err(super::diagnostic);
        if !force {
            if self.last.as_ref() == Some(&source) {
                self.pending = None;
                return None;
            }
            if self.pending.as_ref() != Some(&source) {
                self.pending = Some(source);
                return None;
            }
        }
        self.pending = None;
        let candidate = match &source {
            Ok(Some(code)) => compile(code).map(Some),
            Ok(None) => Ok(None),
            Err(error) => Err(anyhow!(error.clone())),
        };
        // A newer save supersedes both a successful build and its diagnostics.
        if read().map_err(super::diagnostic) != source {
            self.last = None;
            return None;
        }
        self.last = Some(source);
        Some(candidate)
    }
}

pub(crate) fn read_file(path: &std::path::Path) -> Result<Option<String>> {
    let metadata = match path.metadata() {
        Ok(m) => m,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    ensure!(metadata.is_file(), "{name} must be a regular file");
    let mut code = String::new();
    std::fs::File::open(path)?
        .take(65537)
        .read_to_string(&mut code)?;
    ensure!(code.len() <= 65536, "{name} exceeds 64 KiB");
    Ok(Some(code))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn parse(source: &str) -> Result<u32> {
        Ok(source.parse()?)
    }

    #[test]
    fn watches_renames_and_confirms_removals() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("ui.rn");
        let mut file = ScriptFile::new(path.clone());
        assert_eq!(file.poll(true, parse).unwrap()?, None);
        assert!(file.poll(false, parse).is_none());
        fs::write(&path, "123")?;
        assert!(file.poll(false, parse).is_none());
        assert_eq!(file.poll(false, parse).unwrap()?, Some(123));

        let tmp = dir.path().join("save.tmp");
        fs::write(&tmp, "456")?;
        fs::rename(&tmp, &path)?;
        assert!(file.poll(false, parse).is_none());
        assert_eq!(file.poll(false, parse).unwrap()?, Some(456));

        // A transient gap followed by the same file leaves the registry intact.
        fs::rename(&path, &tmp)?;
        assert!(file.poll(false, parse).is_none());
        fs::rename(&tmp, &path)?;
        assert!(file.poll(false, parse).is_none());
        fs::remove_file(&path)?;
        assert!(file.poll(false, parse).is_none());
        assert_eq!(file.poll(false, parse).unwrap()?, None);
        assert!(file.poll(false, parse).is_none());
        Ok(())
    }

    #[test]
    fn discards_obsolete_builds_and_errors() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("ui.rn");
        let mut file = ScriptFile::new(path.clone());
        fs::write(&path, "1")?;
        assert_eq!(file.poll(true, parse).unwrap()?, Some(1));

        for source in ["2", "invalid"] {
            fs::write(&path, source)?;
            let candidate = file.poll(true, |s| {
                assert_eq!(s, source);
                fs::write(&path, "3")?;
                parse(s)
            });
            assert!(candidate.is_none());
            assert!(file.poll(false, parse).is_none());
            assert_eq!(file.poll(false, parse).unwrap()?, Some(3));
        }
        Ok(())
    }

    #[test]
    fn reports_errors_once_unless_forced_and_recovers() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("init.rn");
        let mut file = ScriptFile::new(path.clone());
        fs::create_dir(&path)?;
        let error = file.poll(true, parse).unwrap().unwrap_err();
        assert_eq!(error.to_string(), "init.rn must be a regular file");
        fs::remove_dir(&path)?;
        fs::write(&path, "1".repeat(65537))?;
        let error = file.poll(true, parse).unwrap().unwrap_err();
        assert_eq!(error.to_string(), "init.rn exceeds 64 KiB");
        assert!(file.poll(false, parse).is_none());

        fs::write(&path, "invalid")?;
        assert!(file.poll(false, parse).is_none());
        assert!(file.poll(false, parse).unwrap().is_err());
        assert!(file.poll(false, parse).is_none());
        assert!(file.poll(true, parse).unwrap().is_err());
        fs::write(&path, "17")?;
        assert!(file.poll(false, parse).is_none());
        assert_eq!(file.poll(false, parse).unwrap()?, Some(17));
        Ok(())
    }
}
