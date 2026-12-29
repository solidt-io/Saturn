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
    let permissions = path.metadata()?.permissions();
    let read_only = permissions.readonly();
    if !save {
        // A conditional editor.read checks an already open file without
        // sending the same document over the wire on every focus check.
        if request.revision.as_ref() == Some(&current) {
            return Ok(json!({"unchanged":true,"revision":current,"readOnly":read_only}));
        }
        return Ok(json!({"text":original,"revision":current,"readOnly":read_only}));
    }
    // A writable parent directory permits rename over a read-only file.
    // Honour the target's permission bit even for atomic replacement.
    ensure!(
        !read_only,
        "File is read-only. Your edits have not been saved."
    );
    ensure!(
        Some(current) == request.revision,
        "File changed on disk. Compare with disk before saving."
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
    tmp.as_file().set_permissions(permissions.clone())?;
    tmp.as_file().sync_all()?;
    let mut latest = Vec::new();
    std::fs::File::open(&path)?
        .take((LIMIT + 1) as u64)
        .read_to_end(&mut latest)?;
    ensure!(
        latest == original.as_bytes() && path.metadata()?.permissions() == permissions,
        "File changed during save"
    );
    tmp.persist(&path)?;
    Ok(json!({"revision":revision(&text)}))
}

pub fn list(cwd: &str, relative: &str) -> Result<Value> {
    let root = Path::new(cwd).canonicalize()?;
    let dir = root.join(relative).canonicalize()?;
    ensure!(
        dir.starts_with(&root),
        "Choose a directory inside the session"
    );
    let mut entries = Vec::new();
    for entry in dir.read_dir()? {
        let entry = entry?;
        let kind = entry.file_type()?;
        if !kind.is_dir() && !kind.is_file() {
            continue;
        }
        if let Ok(name) = entry.file_name().into_string()
            && name != ".git"
        {
            entries.push((!kind.is_dir(), name));
        }
    }
    entries.sort();
    Ok(Value::Array(
        entries
            .into_iter()
            .map(|(file, name)| json!({"name":name, "directory":!file}))
            .collect(),
    ))
}

/// Search the working copy, including untracked files. Git's NUL separators
/// keep colons in paths unambiguous. Limit both output and time per keystroke.
pub async fn search(cwd: &str, query: &str) -> Result<Value> {
    use std::{process::Stdio, time::Duration};
    use tokio::io::AsyncReadExt;
    ensure!(
        !query.trim().is_empty() && query.len() <= 1024 && !query.contains(['\n', '\r', '\0']),
        "Enter one line of search text"
    );
    let mut child = tokio::process::Command::new("git")
        .current_dir(cwd)
        .args([
            "--no-lazy-fetch",
            "grep",
            "--threads=2",
            "-I",
            "-n",
            "-z",
            "-F",
            "-i",
            "--no-color",
            "--no-textconv",
            "--untracked",
            "--exclude-standard",
            "-e",
            query,
            "--",
            ".",
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()?;
    let mut bytes = Vec::new();
    tokio::time::timeout(Duration::from_secs(8), async {
        child
            .stdout
            .take()
            .unwrap()
            .take(LIMIT as u64)
            .read_to_end(&mut bytes)
            .await?;
        if bytes.len() == LIMIT {
            let _ = child.kill().await;
        } else {
            ensure!(
                matches!(child.wait().await?.code(), Some(0 | 1)),
                "Search requires a Git working copy"
            );
        }
        Ok::<_, anyhow::Error>(())
    })
    .await
    .map_err(|_| anyhow::anyhow!("Search timed out"))??;
    let mut matches = Vec::new();
    for row in bytes.split(|&b| b == b'\n') {
        let Ok(line) = std::str::from_utf8(row) else {
            continue;
        };
        let mut fields = line.splitn(3, '\0');
        let (Some(path), Some(number), Some(text)) = (fields.next(), fields.next(), fields.next())
        else {
            continue;
        };
        let Ok(line) = number.parse::<usize>() else {
            continue;
        };
        matches.push(json!({"path":path,"line":line,"text":text.trim().chars().take(240).collect::<String>()}));
        if matches.len() >= 150 {
            break;
        }
    }
    Ok(Value::Array(matches))
}

/// Offer the immediate directory even outside Git. For basename searches,
/// include tracked and non-ignored nested files without reading their content.
pub fn suggestions(cwd: &str, relative: &str) -> Result<Value> {
    use std::process::{Command, Stdio};
    let mut result = list(cwd, relative)?;
    if !relative.is_empty() {
        return Ok(result);
    }
    let Ok(mut child) = Command::new("git")
        .current_dir(cwd)
        .args([
            "--no-lazy-fetch",
            "ls-files",
            "-z",
            "--cached",
            "--others",
            "--exclude-standard",
            "--",
            ".",
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
    else {
        return Ok(result);
    };
    let mut bytes = Vec::new();
    let limit = 2 * 1024 * 1024;
    let read = child
        .stdout
        .take()
        .unwrap()
        .take(limit)
        .read_to_end(&mut bytes);
    if read.is_err() || bytes.len() as u64 == limit {
        let _ = child.kill();
    }
    let _ = child.wait();
    let Some(end) = bytes.iter().rposition(|b| *b == 0) else {
        return Ok(result);
    };
    let entries = result.as_array_mut().unwrap();
    let mut seen = std::collections::HashSet::new();
    for path in bytes[..end].split(|b| *b == 0) {
        let Ok(name) = std::str::from_utf8(path) else {
            continue;
        };
        if !name.contains('/') || name.contains(['\n', '\r']) || !seen.insert(name) {
            continue;
        }
        entries.push(json!({"name":name,"directory":false}));
        if seen.len() == 25000 {
            break;
        }
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    #[test]
    fn conditional_reads_and_saves_respect_permissions_and_deletion() -> anyhow::Result<()> {
        use std::fs;
        let root = tempfile::tempdir()?;
        let path = root.path().join("notes");
        let cwd = root.path().to_str().unwrap();
        let request = |revision: Option<&str>| super::FileRequest {
            session_id: "one".into(),
            path: "notes".into(),
            text: Some("mine".into()),
            revision: revision.map(str::to_owned),
        };
        fs::write(&path, "old")?;
        let old = super::access(cwd, request(None), false)?;
        assert_eq!(old["text"], "old");
        assert_eq!(old["readOnly"], false);
        let revision = old["revision"].as_str().unwrap();
        let original = path.metadata()?.permissions();
        let mut locked = original.clone();
        locked.set_readonly(true);
        fs::set_permissions(&path, locked)?;
        let same = super::access(cwd, request(Some(revision)), false)?;
        assert_eq!(same["unchanged"], true);
        assert!(same.get("text").is_none());
        assert_eq!(same["readOnly"], true);
        let failure = super::access(cwd, request(Some(revision)), true).unwrap_err();
        assert!(failure.to_string().contains("read-only"));
        assert_eq!(fs::read_to_string(&path)?, "old");
        fs::set_permissions(&path, original)?;
        fs::write(&path, "changed")?;
        let next = super::access(cwd, request(Some(revision)), false)?;
        assert_eq!(next["text"], "changed");
        assert!(super::access(cwd, request(Some(revision)), true).is_err());
        fs::remove_file(&path)?;
        assert!(super::access(cwd, request(next["revision"].as_str()), true).is_err());
        assert!(!path.exists());
        Ok(())
    }

    #[test]
    fn listing_stays_in_session() {
        let root = tempfile::tempdir().unwrap();
        let cwd = root.path().to_str().unwrap();
        std::fs::write(root.path().join("notes"), "ok").unwrap();
        assert_eq!(super::list(cwd, "").unwrap()[0]["name"], "notes");
        assert!(super::list(cwd, "..").is_err());
    }
}
