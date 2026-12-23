//! Text files in the session working directory. Compare against the bytes read
//! by the editor before replacing a file another process may have changed.
use anyhow::{Result, ensure};
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::io::{Read, Write};
use std::path::Path;
use std::sync::Mutex;

const LIMIT: usize = 2 * 1024 * 1024;
static SAVE: Mutex<()> = Mutex::new(());

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileRequest {
    pub session_id: String,
    pub path: String,
    pub text: Option<String>,
    pub revision: Option<String>,
}

fn revision(text: &str) -> String {
    format!("{:x}", Sha256::digest(text.as_bytes()))
}

pub fn access(cwd: &str, request: FileRequest, save: bool) -> Result<Value> {
    let root = Path::new(cwd).canonicalize()?;
    let path = root.join(&request.path).canonicalize()?;
    ensure!(
        path.starts_with(&root) && path.is_file(),
        "Choose a regular file in this session's working directory"
    );
    let _guard = SAVE.lock().unwrap();
    let mut original = String::new();
    std::fs::File::open(&path)?
        .take((LIMIT + 1) as u64)
        .read_to_string(&mut original)?;
    ensure!(
        original.len() <= LIMIT && !original.contains('\0'),
        "Only UTF-8 text files up to 2 MiB can be edited"
    );
    let current = revision(&original);
    if !save {
        return Ok(json!({"text":original,"revision":current}));
    }
    ensure!(
        Some(current) == request.revision,
        "File changed on disk. Keep your edits and reopen the file to compare."
    );
    let text = request
        .text
        .ok_or_else(|| anyhow::anyhow!("Missing text"))?;
    ensure!(
        text.len() <= LIMIT && !text.contains('\0'),
        "Invalid or oversized text"
    );
    let mut tmp = tempfile::NamedTempFile::new_in(path.parent().unwrap())?;
    tmp.write_all(text.as_bytes())?;
    tmp.as_file()
        .set_permissions(path.metadata()?.permissions())?;
    tmp.as_file().sync_all()?;
    ensure!(
        std::fs::read(&path)? == original.as_bytes(),
        "File changed during save"
    );
    tmp.persist(&path)?;
    Ok(json!({"revision":revision(&text)}))
}
