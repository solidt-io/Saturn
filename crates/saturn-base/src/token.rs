use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;

use base64::Engine;
use rand::RngCore;

use crate::paths::Paths;

pub fn token_file(p: &Paths) -> PathBuf {
    p.state.join("token")
}

pub fn read_token(p: &Paths) -> Option<String> {
    std::fs::read_to_string(token_file(p))
        .ok()
        .map(|s| s.trim().to_string())
}

pub fn ensure_token(p: &Paths) -> std::io::Result<String> {
    if let Some(t) = read_token(p).filter(|t| !t.is_empty()) {
        return Ok(t);
    }
    let mut bytes = [0u8; 24];
    rand::rng().fill_bytes(&mut bytes);
    let t = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes);
    let f = token_file(p);
    std::fs::write(&f, format!("{t}\n"))?;
    std::fs::set_permissions(&f, std::fs::Permissions::from_mode(0o600))?;
    Ok(t)
}

pub fn random_id(n: usize) -> String {
    let mut bytes = vec![0u8; n];
    rand::rng().fill_bytes(&mut bytes);
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes)
}
