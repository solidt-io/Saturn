//! Screenshots and recordings for a session, kept in `<state>/tmp/<session>/snapshots` on the session's machine so its
//! agent can open them. The session's tmp folder is deleted when the session is settled.

use std::io::Write;
use std::path::{Path, PathBuf};

use anyhow::ensure;
use saturn_base::protocol::{Snapshot, SnapshotKind};

const MAX_FILE: u64 = 256 << 20;
const MAX_IMAGE_READ: u64 = 16 << 20;

fn plain(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 120
        && !s.starts_with('.')
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
}

pub fn tmp_dir(state: &Path, sid: &str) -> anyhow::Result<PathBuf> {
    ensure!(
        plain(sid) && !sid.contains('.'),
        "not a session id: {sid:?}"
    );
    Ok(state.join("tmp").join(sid))
}

pub fn dir(state: &Path, sid: &str) -> anyhow::Result<PathBuf> {
    Ok(tmp_dir(state, sid)?.join("snapshots"))
}

pub fn kind(name: &str) -> Option<SnapshotKind> {
    if !plain(name) {
        return None;
    }
    let ext = name.rsplit_once('.')?.1.to_ascii_lowercase();
    match ext.as_str() {
        "png" | "jpg" | "jpeg" | "webp" => Some(SnapshotKind::Image),
        "mp4" | "webm" | "mkv" => Some(SnapshotKind::Video),
        _ => None,
    }
}

fn file(state: &Path, sid: &str, name: &str) -> anyhow::Result<(PathBuf, SnapshotKind)> {
    let k = kind(name).ok_or_else(|| {
        anyhow::anyhow!("{name:?} is not a snapshot name (letters, digits, - _ . and a png, jpg, webp, mp4, webm or mkv ending)")
    })?;
    Ok((dir(state, sid)?.join(name), k))
}

fn describe(path: &Path, k: SnapshotKind) -> anyhow::Result<Snapshot> {
    let meta = std::fs::metadata(path)?;
    let at = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_millis() as i64);
    Ok(Snapshot {
        name: path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default(),
        path: path.to_string_lossy().into_owned(),
        size: meta.len(),
        at,
        kind: k,
    })
}

/// Writes a snapshot, or adds to the end of one when `append` is set, so a long recording can come in pieces.
pub fn write(
    state: &Path,
    sid: &str,
    name: &str,
    bytes: &[u8],
    append: bool,
) -> anyhow::Result<Snapshot> {
    let (path, k) = file(state, sid, name)?;
    let had = if append {
        std::fs::metadata(&path).map_or(0, |m| m.len())
    } else {
        0
    };
    ensure!(
        had + bytes.len() as u64 <= MAX_FILE,
        "a snapshot can be at most {} MB",
        MAX_FILE >> 20
    );
    std::fs::create_dir_all(path.parent().unwrap())?;
    let mut f = std::fs::OpenOptions::new()
        .create(true)
        .write(true)
        .append(append)
        .truncate(!append)
        .open(&path)?;
    f.write_all(bytes)?;
    describe(&path, k)
}

/// Only publish a recording after the last contiguous chunk. A retry from
/// offset zero replaces an interrupted upload without touching the old file.
pub fn stage(
    state: &Path,
    sid: &str,
    name: &str,
    bytes: &[u8],
    offset: u64,
    eof: bool,
) -> anyhow::Result<Snapshot> {
    let (path, k) = file(state, sid, name)?;
    ensure!(
        !bytes.is_empty() && offset <= MAX_FILE && bytes.len() as u64 <= MAX_FILE - offset,
        "Invalid or oversized snapshot chunk"
    );
    let folder = path.parent().unwrap();
    std::fs::create_dir_all(folder)?;
    let temp = folder.join(format!(".{name}.partial"));
    if offset == 0 {
        remove_stale(folder);
        if let Err(e) = std::fs::remove_file(&temp) {
            if e.kind() != std::io::ErrorKind::NotFound {
                return Err(e.into());
            }
        }
    }
    let mut f = std::fs::OpenOptions::new()
        .create_new(offset == 0)
        .append(true)
        .open(&temp)?;
    ensure!(f.metadata()?.len() == offset, "Unexpected snapshot offset");
    f.write_all(bytes)?;
    if eof {
        std::fs::rename(&temp, &path)?;
        describe(&path, k)
    } else {
        describe(&temp, k)
    }
}

fn remove_stale(folder: &Path) {
    for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if name
            .strip_prefix('.')
            .and_then(|s| s.strip_suffix(".partial"))
            .and_then(kind)
            .is_some()
            && entry
                .metadata()
                .and_then(|m| m.modified())
                .ok()
                .and_then(|m| m.elapsed().ok())
                .is_some_and(|age| age.as_secs() >= 900)
        {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

pub fn list(state: &Path, sid: &str) -> anyhow::Result<Vec<Snapshot>> {
    let folder = dir(state, sid)?;
    remove_stale(&folder);
    let Ok(rd) = std::fs::read_dir(folder) else {
        return Ok(Vec::new());
    };
    let mut out: Vec<Snapshot> = rd
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            describe(&e.path(), kind(&name)?).ok()
        })
        .collect();
    out.sort_by(|a, b| a.at.cmp(&b.at).then_with(|| a.name.cmp(&b.name)));
    Ok(out)
}

/// An image's bytes, so the desktop can attach an earlier screenshot to a chat message.
pub fn read_image(state: &Path, sid: &str, name: &str) -> anyhow::Result<Vec<u8>> {
    let (path, k) = file(state, sid, name)?;
    ensure!(k == SnapshotKind::Image, "{name} is not an image");
    ensure!(
        std::fs::metadata(&path)?.len() <= MAX_IMAGE_READ,
        "{name} is too large to attach"
    );
    Ok(std::fs::read(path)?)
}

pub fn remove(state: &Path, sid: &str, name: &str) -> anyhow::Result<()> {
    let (path, _) = file(state, sid, name)?;
    match std::fs::remove_file(path) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.into()),
        _ => Ok(()),
    }
}

/// A file the user attached to a session's first prompt, under `<state>/tmp/<session>/files`; a name already taken
/// gets a number, so two files called the same both reach the agent.
pub fn attach(state: &Path, sid: &str, name: &str, bytes: &[u8]) -> anyhow::Result<PathBuf> {
    let dir = tmp_dir(state, sid)?.join("files");
    let base = Path::new(name)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let clean: String = base
        .trim_start_matches('.')
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || matches!(c, '-' | '_' | '.' | ' ') {
                c
            } else {
                '_'
            }
        })
        .take(120)
        .collect();
    let clean = if clean.trim().is_empty() {
        "file".to_string()
    } else {
        clean
    };
    let (stem, ext) = match clean.rsplit_once('.') {
        Some((s, e)) if !s.is_empty() => (s.to_string(), format!(".{e}")),
        _ => (clean.clone(), String::new()),
    };
    std::fs::create_dir_all(&dir)?;
    let mut path = dir.join(&clean);
    let mut n = 2;
    while path.exists() {
        path = dir.join(format!("{stem}-{n}{ext}"));
        n += 1;
    }
    std::fs::write(&path, bytes)?;
    Ok(path)
}

/// Deletes a session's tmp folder with everything in it.
pub fn clear(state: &Path, sid: &str) -> anyhow::Result<()> {
    match std::fs::remove_dir_all(tmp_dir(state, sid)?) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.into()),
        _ => Ok(()),
    }
}

/// Deletes the tmp folders of sessions that `keep` no longer wants, for a daemon that stopped before it could.
pub fn sweep(state: &Path, keep: impl Fn(&str) -> bool) {
    let Ok(rd) = std::fs::read_dir(state.join("tmp")) else {
        return;
    };
    for e in rd.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if e.file_type().is_ok_and(|t| t.is_dir()) && !keep(&name) {
            let _ = std::fs::remove_dir_all(e.path());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn attaches_files_without_clobbering() {
        let t = tempfile::tempdir().unwrap();
        let a = attach(t.path(), "s1", "notes.txt", b"a").unwrap();
        let b = attach(t.path(), "s1", "../notes.txt", b"b").unwrap();
        assert!(a.ends_with("tmp/s1/files/notes.txt"));
        assert!(b.ends_with("tmp/s1/files/notes-2.txt"));
        assert_eq!(std::fs::read(&b).unwrap(), b"b");
        assert!(
            attach(t.path(), "s1", ".env", b"x")
                .unwrap()
                .ends_with("files/env")
        );
        assert!(
            attach(t.path(), "s1", "a/b:c?.md", b"x")
                .unwrap()
                .ends_with("files/b_c_.md")
        );
        assert!(attach(t.path(), "..", "x", b"x").is_err());
    }

    #[test]
    fn interrupted_video_is_invisible_and_retries_replace_partial_bytes() {
        let t = tempfile::tempdir().unwrap();
        let send = |bytes: &[u8], pos, done| stage(t.path(), "s1", "rec.mp4", bytes, pos, done);
        send(b"old", 0, false).unwrap();
        assert!(list(t.path(), "s1").unwrap().is_empty());
        assert!(send(b"x", 2, true).is_err());
        send(b"ab", 0, false).unwrap();
        let file = send(b"cd", 2, true).unwrap();
        assert_eq!(std::fs::read(file.path).unwrap(), b"abcd");
        assert_eq!(list(t.path(), "s1").unwrap().len(), 1);
    }

    #[test]
    fn writes_appends_lists_and_clears() {
        let t = tempfile::tempdir().unwrap();
        let s = t.path();
        write(s, "s1", "shot-1.png", b"png", false).unwrap();
        write(s, "s1", "rec-1.mp4", b"ab", false).unwrap();
        let v = write(s, "s1", "rec-1.mp4", b"cd", true).unwrap();
        assert_eq!(v.size, 4);
        assert_eq!(v.kind, SnapshotKind::Video);
        assert!(v.path.ends_with("tmp/s1/snapshots/rec-1.mp4"));
        assert_eq!(list(s, "s1").unwrap().len(), 2);
        assert_eq!(read_image(s, "s1", "shot-1.png").unwrap(), b"png");
        assert!(read_image(s, "s1", "rec-1.mp4").is_err());
        remove(s, "s1", "shot-1.png").unwrap();
        assert_eq!(list(s, "s1").unwrap().len(), 1);
        clear(s, "s1").unwrap();
        assert!(list(s, "s1").unwrap().is_empty());
        assert!(!s.join("tmp/s1").exists());
    }

    #[test]
    fn refuses_names_that_leave_the_folder() {
        let t = tempfile::tempdir().unwrap();
        for bad in ["../x.png", ".x.png", "a/b.png", "x.sh", "x"] {
            assert!(write(t.path(), "s1", bad, b"", false).is_err(), "{bad}");
        }
        assert!(write(t.path(), "../s", "x.png", b"", false).is_err());
        assert!(tmp_dir(t.path(), "..").is_err());
    }

    #[test]
    fn sweeps_folders_of_gone_sessions() {
        let t = tempfile::tempdir().unwrap();
        write(t.path(), "live", "a.png", b"", false).unwrap();
        write(t.path(), "gone", "a.png", b"", false).unwrap();
        sweep(t.path(), |id| id == "live");
        assert!(t.path().join("tmp/live").exists());
        assert!(!t.path().join("tmp/gone").exists());
    }
}
