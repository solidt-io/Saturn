use std::{env, fs, path::PathBuf};

fn main() {
    println!("cargo:rerun-if-env-changed=SATURN_SPACES_UI");
    let mut files = String::new();
    if let Some(dir) = env::var_os("SATURN_SPACES_UI") {
        let dir = PathBuf::from(dir)
            .canonicalize()
            .expect("Build the Spaces UI first");
        println!("cargo:rerun-if-changed={}", dir.display());
        for (name, mime) in [
            ("index.html", "text/html; charset=utf-8"),
            ("spaces.js", "text/javascript"),
            ("spaces.css", "text/css"),
        ] {
            let path = dir.join(name);
            files.push_str(&format!(
                "(\"/{name}\", \"{mime}\", include_bytes!({path:?})),\n"
            ));
        }
    }
    fs::write(
        PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("web.rs"),
        format!("&[{files}]"),
    )
    .unwrap();
}
