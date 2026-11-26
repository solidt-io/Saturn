use std::borrow::Cow;
use std::path::{Component, Path, PathBuf};

use wry::http::{Request, Response, StatusCode, header::CONTENT_TYPE};

pub const SCHEME: &str = "saturn";
pub const ORIGIN: &str = "saturn://app";

/// The vite build Saturn serves: `SATURN_UI`, then `<prefix>/share/saturn/ui` next to the binary, then this
/// checkout's `packages/desktop/dist`, so `cargo run` works straight after `bun run build:renderer`.
pub fn dist_dir() -> Result<PathBuf, Vec<PathBuf>> {
    let mut tried = Vec::new();
    if let Some(dir) = std::env::var_os("SATURN_UI").filter(|v| !v.is_empty()) {
        tried.push(PathBuf::from(dir));
    }
    if let Some(prefix) = std::env::current_exe()
        .ok()
        .and_then(|e| e.parent()?.parent().map(Path::to_path_buf))
    {
        tried.push(prefix.join("share/saturn/ui"));
    }
    tried.push(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../packages/desktop/dist"));
    match tried.iter().find(|d| d.join("index.html").is_file()) {
        Some(d) => Ok(d.canonicalize().unwrap_or_else(|_| d.clone())),
        None => Err(tried),
    }
}

pub fn missing_page(tried: &[PathBuf]) -> String {
    let list: String = tried
        .iter()
        .map(|p| format!("<li><code>{}</code></li>", escape(&p.to_string_lossy())))
        .collect();
    format!(
        "<!doctype html><meta charset=utf-8><title>Saturn</title>\
         <body style=\"background:#0f1115;color:#e6e8eb;font:14px system-ui;padding:32px\">\
         <h2>Saturn's UI isn't built</h2><p>None of these has an <code>index.html</code>:</p><ul>{list}</ul>\
         <p>Run <code>bun run build:renderer</code> in <code>packages/desktop</code>, or point <code>SATURN_UI</code> at the build.</p>"
    )
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

pub fn serve(root: &Path, req: &Request<Vec<u8>>) -> Response<Cow<'static, [u8]>> {
    let path = decode(req.uri().path());
    let rel = path.trim_start_matches('/');
    let rel = if rel.is_empty() { "index.html" } else { rel };
    let Some(file) = resolve(root, rel) else {
        return status(StatusCode::NOT_FOUND);
    };
    match std::fs::read(&file) {
        Ok(body) => Response::builder()
            .header(CONTENT_TYPE, mime(&file))
            .header("Cache-Control", "no-cache")
            .body(Cow::Owned(body))
            .unwrap_or_else(|_| status(StatusCode::INTERNAL_SERVER_ERROR)),
        Err(_) => status(StatusCode::NOT_FOUND),
    }
}

fn status(code: StatusCode) -> Response<Cow<'static, [u8]>> {
    let mut r = Response::new(Cow::Borrowed(
        code.canonical_reason().unwrap_or("").as_bytes(),
    ));
    *r.status_mut() = code;
    r
}

/// Only plain components, and the result must still sit under `root` once symlinks are followed.
fn resolve(root: &Path, rel: &str) -> Option<PathBuf> {
    let rel = Path::new(rel);
    if !rel.components().all(|c| matches!(c, Component::Normal(_))) {
        return None;
    }
    let file = root.join(rel).canonicalize().ok()?;
    (file.starts_with(root) && file.is_file()).then_some(file)
}

fn decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let hex = |c: u8| (c as char).to_digit(16);
        if b[i] == b'%'
            && let (Some(h), Some(l)) = (
                b.get(i + 1).and_then(|&c| hex(c)),
                b.get(i + 2).and_then(|&c| hex(c)),
            )
        {
            out.push((h * 16 + l) as u8);
            i += 3;
            continue;
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn mime(p: &Path) -> &'static str {
    match p
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase()
        .as_str()
    {
        "html" | "htm" => "text/html; charset=utf-8",
        "js" | "mjs" => "text/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "json" | "map" => "application/json",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "ico" => "image/x-icon",
        "woff" => "font/woff",
        "woff2" => "font/woff2",
        "ttf" => "font/ttf",
        "otf" => "font/otf",
        "wasm" => "application/wasm",
        "txt" => "text/plain; charset=utf-8",
        _ => "application/octet-stream",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn get(root: &Path, uri: &str) -> Response<Cow<'static, [u8]>> {
        serve(root, &Request::builder().uri(uri).body(Vec::new()).unwrap())
    }

    #[test]
    fn serves_files_under_the_root_only() {
        let base = std::env::temp_dir().join(format!("saturn-ui-{}", std::process::id()));
        let root = base.join("dist");
        std::fs::create_dir_all(root.join("assets")).unwrap();
        std::fs::write(root.join("index.html"), "<p>hi").unwrap();
        std::fs::write(root.join("assets/a b.js"), "1").unwrap();
        std::fs::write(base.join("secret"), "no").unwrap();
        let root = root.canonicalize().unwrap();

        let r = get(&root, "saturn://app/");
        assert_eq!(r.status(), StatusCode::OK);
        assert_eq!(r.headers()[CONTENT_TYPE], "text/html; charset=utf-8");
        assert_eq!(
            &*get(&root, "saturn://app/assets/a%20b.js?v=1").into_body(),
            b"1"
        );
        assert_eq!(
            get(&root, "saturn://app/../secret").status(),
            StatusCode::NOT_FOUND
        );
        assert_eq!(
            get(&root, "saturn://app/%2e%2e/secret").status(),
            StatusCode::NOT_FOUND
        );
        assert_eq!(
            get(&root, "saturn://app/assets").status(),
            StatusCode::NOT_FOUND
        );
        std::fs::remove_dir_all(&base).unwrap();
    }
}
