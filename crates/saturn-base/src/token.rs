use std::fs::{File, OpenOptions, Permissions};
use std::io::{Read, Seek, Write};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::PathBuf;

use base64::Engine;
use rand::RngCore;

use crate::paths::Paths;

pub fn token_file(p: &Paths) -> PathBuf {
    p.state.join("token")
}

pub fn read_token(p: &Paths) -> Option<String> {
    let mut file = File::open(token_file(p)).ok()?;
    file.lock_shared().ok()?;
    let mut contents = String::new();
    file.read_to_string(&mut contents).ok()?;
    Some(contents.trim().to_owned())
}

pub fn ensure_token(p: &Paths) -> std::io::Result<String> {
    if let Some(t) = read_token(p).filter(|t| !t.is_empty()) {
        return Ok(t);
    }
    let mut file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .open(token_file(p))?;
    file.lock()?;

    // Another daemon may have created the token while this one waited for the lock.
    let mut contents = Vec::new();
    file.read_to_end(&mut contents)?;
    if let Ok(existing) = std::str::from_utf8(&contents) {
        let existing = existing.trim();
        if !existing.is_empty() {
            return Ok(existing.to_owned());
        }
    }

    let mut bytes = [0u8; 24];
    rand::rng().fill_bytes(&mut bytes);
    let t = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes);
    file.set_permissions(Permissions::from_mode(0o600))?;
    file.rewind()?;
    file.set_len(0)?;
    writeln!(file, "{t}")?;
    Ok(t)
}

pub fn random_id(n: usize) -> String {
    let mut bytes = vec![0u8; n];
    rand::rng().fill_bytes(&mut bytes);
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn concurrent_starts_share_one_private_token() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths {
            config: dir.path().to_owned(),
            state: dir.path().to_owned(),
            data: dir.path().to_owned(),
        };
        let tokens: Vec<_> = std::thread::scope(|scope| {
            let starts: Vec<_> = (0..8)
                .map(|_| scope.spawn(|| ensure_token(&paths).unwrap()))
                .collect();
            starts
                .into_iter()
                .map(|start| start.join().unwrap())
                .collect()
        });
        assert!(tokens.iter().all(|token| token == &tokens[0]));
        assert_eq!(read_token(&paths).as_ref(), tokens.first());
        assert_eq!(
            token_file(&paths).metadata().unwrap().permissions().mode() & 0o777,
            0o600
        );
    }
}
