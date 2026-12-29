use std::{
    env, fs,
    hash::{DefaultHasher, Hasher},
    path::{Path, PathBuf},
};

fn asset(files: &mut String, root: &Path, name: &str, mime: &str) {
    let path = root.join(name);
    assert!(
        path.symlink_metadata().is_ok_and(|m| m.is_file()),
        "Missing or non-regular Spaces asset: {name}"
    );
    let mut revision = DefaultHasher::new();
    revision.write(&fs::read(&path).unwrap());
    let tag = format!("W/\"{:016x}\"", revision.finish());
    let gzip = if name.ends_with(".wasm") {
        let zip = root.join(format!("{name}.gz"));
        assert!(
            zip.symlink_metadata().is_ok_and(|m| m.is_file()),
            "Build the complete web folder with clients/spaces/build_web.py"
        );
        format!("include_bytes!({zip:?})")
    } else {
        "&[]".to_owned()
    };
    files.push_str(&format!(
        "Asset {{ path: \"/{name}\", mime: {mime:?}, tag: {tag:?}, bytes: include_bytes!({path:?}), gzip: {gzip} }},\n"
    ));
}

/// wasm-bindgen writes JS modules below versioned snippet directories.
/// Never expose a filesystem service or embed other build artifacts.
fn snippets(files: &mut String, root: &Path, prefix: &str) {
    let dir = root.join(prefix);
    assert!(dir.symlink_metadata().is_ok_and(|m| m.is_dir()));
    let mut entries = fs::read_dir(dir)
        .expect("Missing wasm-bindgen snippets")
        .map(Result::unwrap)
        .collect::<Vec<_>>();
    entries.sort_by_key(|entry| entry.file_name());
    for entry in entries {
        let leaf = entry.file_name().into_string().unwrap();
        assert!(
            !leaf.starts_with('.')
                && leaf
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.')),
            "Unexpected Spaces snippet path"
        );
        let name = format!("{prefix}/{leaf}");
        let ty = entry.file_type().unwrap();
        if ty.is_dir() {
            snippets(files, root, &name);
        } else {
            assert!(
                ty.is_file() && leaf.ends_with(".js"),
                "Unexpected Spaces snippet: {name}"
            );
            asset(files, root, &name, "text/javascript");
        }
    }
}

fn main() {
    println!("cargo:rerun-if-env-changed=SATURN_SPACES_UI");
    println!("cargo:rerun-if-env-changed=SATURN_SPACES_RUNE_UI");
    let legacy = env::var_os("SATURN_SPACES_UI");
    let rune = env::var_os("SATURN_SPACES_RUNE_UI");
    assert!(
        legacy.is_none() || rune.is_none(),
        "Choose either SATURN_SPACES_RUNE_UI or SATURN_SPACES_UI"
    );
    let mut files = String::new();
    let browser = rune.is_some();
    if let Some(dir) = rune.or(legacy) {
        let dir = PathBuf::from(dir)
            .canonicalize()
            .expect("Build the Spaces UI first");
        println!("cargo:rerun-if-changed={}", dir.display());
        for (name, mime) in [
            ("index.html", "text/html; charset=utf-8"),
            ("spaces.js", "text/javascript"),
            ("spaces.css", "text/css"),
        ] {
            asset(&mut files, &dir, name, mime);
        }
        if browser {
            asset(&mut files, &dir, "boot.js", "text/javascript");
            asset(&mut files, &dir, "spaces_bg.wasm", "application/wasm");
            asset(&mut files, &dir, "mermaid.wasm", "application/wasm");
            asset(&mut files, &dir, "notices.txt", "text/plain; charset=utf-8");
            assert!(
                dir.join("math")
                    .symlink_metadata()
                    .is_ok_and(|m| m.is_dir())
            );
            for name in [
                "math/ratex-math.wasm.deflate",
                "math/katex-fonts.pack.deflate",
            ] {
                asset(&mut files, &dir, name, "application/octet-stream");
            }
            snippets(&mut files, &dir, "snippets");
        }
    }
    fs::write(
        PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("web.rs"),
        format!("&[{files}]"),
    )
    .unwrap();
}
