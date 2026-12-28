//! One pending batch per connection. Files already live in their eventual session directory.
use crate::{core::MAX_IMAGES, util::id};
use anyhow::{Result, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use saturn_base::protocol::{Attachment, AttachmentKind};
use saturn_tools::snapshots;
use serde::Deserialize;
use std::{io::Write, path::PathBuf, sync::Mutex};

#[derive(Deserialize)]
pub struct FileSpec {
    name: String,
    size: u64,
}

#[derive(Default)]
pub struct Uploads(Mutex<Option<Batch>>);

struct Batch {
    state: PathBuf,
    sid: String,
    files: Vec<(Attachment, u64)>,
}

impl Drop for Batch {
    fn drop(&mut self) {
        if !self.sid.is_empty() {
            let _ = snapshots::clear(&self.state, &self.sid);
        }
    }
}

impl Uploads {
    pub fn begin(&self, state: PathBuf, specs: Vec<FileSpec>) -> Result<String> {
        ensure!(
            (1..=MAX_IMAGES).contains(&specs.len()),
            "attach 1 to {MAX_IMAGES} files"
        );
        let mut slot = self.0.lock().unwrap();
        ensure!(slot.is_none(), "another upload is in progress");
        let mut batch = Batch {
            state,
            sid: id(),
            files: Vec::new(),
        };
        let mut remaining = 1024 * 1024 * 1024;
        for f in specs {
            ensure!(f.size <= remaining, "attachment limit is 1 GB");
            remaining -= f.size;
            let path = snapshots::attach(&batch.state, &batch.sid, &f.name, &[])?;
            batch.files.push((
                Attachment {
                    kind: AttachmentKind::File,
                    label: f.name,
                    value: path.to_string_lossy().into_owned(),
                },
                f.size,
            ));
        }
        let token = batch.sid.clone();
        *slot = Some(batch);
        Ok(token)
    }

    pub fn append(&self, token: &str, index: usize, offset: u64, data: &str) -> Result<()> {
        let bytes = STANDARD.decode(data)?;
        let slot = self.0.lock().unwrap();
        let batch = slot
            .as_ref()
            .filter(|b| b.sid == token)
            .ok_or_else(|| anyhow::anyhow!("upload expired"))?;
        let (file, size) = batch
            .files
            .get(index)
            .ok_or_else(|| anyhow::anyhow!("unknown file"))?;
        let mut out = std::fs::OpenOptions::new().append(true).open(&file.value)?;
        ensure!(
            offset == out.metadata()?.len() && offset + bytes.len() as u64 <= *size,
            "invalid file offset or length"
        );
        out.write_all(&bytes)?;
        Ok(())
    }

    pub fn cancel(&self, token: &str) {
        let mut slot = self.0.lock().unwrap();
        if slot.as_ref().is_some_and(|b| b.sid == token) {
            slot.take();
        }
    }

    pub fn attach_to_chat(
        &self,
        state: &std::path::Path,
        sid: &str,
        token: &str,
    ) -> Result<Vec<String>> {
        let dir = snapshots::tmp_dir(state, sid)?.join("files");
        std::fs::create_dir_all(&dir)?;
        let files = self.finish(token)?;
        let src = snapshots::tmp_dir(state, token)?;
        let dest = dir.join(token);
        let result = std::fs::rename(src.join("files"), &dest);
        let _ = snapshots::clear(state, token);
        result?;
        Ok(files
            .iter()
            .map(|f| {
                dest.join(std::path::Path::new(&f.value).file_name().unwrap())
                    .to_string_lossy()
                    .into_owned()
            })
            .collect())
    }

    pub fn finish(&self, token: &str) -> Result<Vec<Attachment>> {
        let mut slot = self.0.lock().unwrap();
        ensure!(
            slot.as_ref().is_some_and(|b| b.sid == token),
            "upload expired"
        );
        let mut batch = slot.take().unwrap();
        for (f, size) in &batch.files {
            ensure!(
                std::fs::metadata(&f.value)?.len() == *size,
                "incomplete upload"
            );
        }
        batch.sid.clear();
        Ok(std::mem::take(&mut batch.files)
            .into_iter()
            .map(|(f, _)| f)
            .collect())
    }
}
