//! Images belong to the chat payload. Other files use saturnd's upload
//! staging area. Only one chunk is in flight at a time.
use super::*;
use pictures::{Job, codec};
use saturn_base::images::encode_b64;
use std::sync::{
    Arc, OnceLock,
    atomic::{AtomicBool, Ordering},
};
use std::{io::Read, path::PathBuf};

#[derive(Clone)]
pub(crate) enum Attachment {
    File(PathBuf),
    // A private copy lives until the last draft or queued message releases it.
    // The original name is for display and upload only, never a path component.
    Saved {
        name: String,
        file: Arc<tempfile::TempPath>,
    },
    Png {
        name: String,
        bytes: std::sync::Arc<[u8]>,
    },
}

impl Attachment {
    pub(super) fn path(&self) -> Option<&std::path::Path> {
        match self {
            Self::File(path) => Some(path),
            Self::Saved {file, ..} => Some(file.as_ref()),
            Self::Png {..} => None,
        }
    }

    pub(crate) fn is_image(&self) -> bool {
        match self {
            Self::File(path) => codec::picture(path),
            Self::Saved {name, ..} => codec::picture(std::path::Path::new(name)),
            Self::Png { .. } => true,
        }
    }

    pub(super) fn same(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::File(a), Self::File(b)) => a == b,
            (Self::Saved { file:a, .. }, Self::Saved { file:b, .. }) => Arc::ptr_eq(a,b),
            (Self::Png { bytes: a, .. }, Self::Png { bytes: b, .. }) => Arc::ptr_eq(a, b),
            _ => false,
        }
    }

    pub(crate) fn name(&self) -> String {
        match self {
            Self::File(path) => path
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned(),
            Self::Png { name, .. } | Self::Saved {name, ..} => name.clone(),
        }
    }
}

/// Stage a device capture in the active draft. No file or temporary path
/// is needed, and no bytes are sent until the user submits the draft.
pub fn attach_png(s: &mut State, name: String, bytes: Vec<u8>) {
    if let Err(error) = try_attach_png(s, name, bytes) {
        if current(s).is_some() {
            current_mut(s).warning = Some(error);
        } else {
            s.error = Some(error);
        }
    }
}

pub fn try_attach_png(s: &mut State, name: String, bytes: Vec<u8>) -> Result<(), String> {
    if !s.active().is_some_and(|x| x.view == SessionView::Chat) || current(s).is_none() {
        return Err("Choose a chat before attaching a screenshot.".into());
    }
    if !models::supports_images(s) {
        return Err("Choose a model with image support first.".into());
    }
    let thread = current_mut(s);
    if thread.sending {
        return Err("Wait for the current upload to finish.".into());
    }
    if thread.attachments.len() >= 10 {
        return Err("Attach at most ten files.".into());
    }
    if bytes.len() > saturn_base::images::MAX_IMAGE_BYTES {
        return Err("Screenshots must be at most 5 MB.".into());
    }
    if !bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Err("The screenshot is not a PNG image.".into());
    }
    thread.attachments.push(Attachment::Png {
        name,
        bytes: bytes.into(),
    });
    thread.warning = None;
    Ok(())
}

mod draft;
pub(super) use draft::{Draft, chat_paste, chat_strip};
pub(crate) use draft::{compose_button, compose_input, compose_panel};

pub(crate) fn stage_files(s: &mut State, files: &[PathBuf], tx: &mut Tx) {
    Draft::Chat(s.chat.generation).stage(s, files, tx);
}

pub(super) fn choose(s: &mut State, tx: &mut Tx) {
    Draft::Chat(s.chat.generation).choose(s, tx);
}

mod transfer;
pub(crate) use transfer::{Transfer, cancel_compose, compose};
pub(super) use transfer::{cancel, submit, tick};

#[cfg(test)]
mod dropped {
    use super::*;
    #[test]
    fn staging_os_files_happens_locally_and_never_queues_reads_or_requests() {
        let mut s = State::from_options(crate::Options {
            bundled: true,
            ..Default::default()
        });
        let mut tx = Tx::default();
        s.drain(&mut tx);
        let before = s.sequence;
        let names = vec![PathBuf::from("a-file-that-is-never-opened.txt"); 10];
        stage_files(&mut s, &names, &mut tx);
        stage_files(&mut s, &names, &mut tx);
        assert_eq!(current(&s).unwrap().attachments.len(), 10);
        assert!(
            current(&s)
                .unwrap()
                .warning
                .as_deref()
                .unwrap()
                .contains("ten")
        );
        assert!(current(&s).unwrap().queue.is_empty());
        assert_eq!(before, s.sequence);
    }
}

/// Freeze file selections once, before a reviewed operation with more than
/// one recipient. Call on an attachment worker. Never expose a temporary
/// filename to the agent in place of the user's filename.
pub(crate) fn snapshot(items:Vec<Attachment>)->Result<Vec<Attachment>,String>{
    fn copy(path:&std::path::Path,left:&mut u64)->anyhow::Result<tempfile::TempPath>{
        let (file,len)=codec::open(path).map_err(anyhow::Error::msg)?;
        anyhow::ensure!(len<=*left,"Attach at most 1 GiB of files at a time");
        anyhow::ensure!(!codec::picture(path) || len<=codec::MAX_SOURCE as u64,"The source image exceeds 32 MiB");
        let time=file.metadata()?.modified().ok();
        let mut reader=file.take(len+1);
        let mut temp=tempfile::Builder::new().prefix("saturn-attachment-").tempfile()?;
        let actual=std::io::copy(&mut reader,&mut temp)?;
        let after=reader.get_ref().metadata()?;
        anyhow::ensure!(actual==len && after.len()==len && after.modified().ok()==time,
            "The file changed while Saturn was preparing the upload. Check the file and try again");
        *left-=len;
        Ok(temp.into_temp_path())
    }
    if items.len()>10{return Err("Attach at most ten files.".into());}
    let mut left=1<<30;
    items.into_iter().map(|item|{
        if let Attachment::File(path)=&item{
            let name=item.name();
            let file=copy(path,&mut left).map_err(|e|format!("{name} · {e}"))?;
            Ok(Attachment::Saved{name,file:Arc::new(file)})
        }else{
            if let Some(path)=item.path(){
                let size=path.metadata().map_err(|e|e.to_string())?.len();
                left=left.checked_sub(size).ok_or("Attach at most 1 GiB of files at a time")?;
            }
            Ok(item)
        }
    }).collect()
}

pub(crate) fn same(a:&[Attachment],b:&[Attachment])->bool{
    a.len()==b.len() && a.iter().zip(b).all(|(a,b)|a.same(b))
}
