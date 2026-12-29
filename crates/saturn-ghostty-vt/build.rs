use std::env;
use std::process::Command;

fn main() {
    println!("cargo:rustc-check-cfg=cfg(has_ghostty_vt)");
    println!("cargo:rerun-if-env-changed=PKG_CONFIG_PATH");
    println!("cargo:rerun-if-env-changed=GHOSTTY_VT_LIB_DIR");
    println!("cargo:rerun-if-env-changed=SATURN_DISABLE_GHOSTTY_VT");

    if env::var("SATURN_DISABLE_GHOSTTY_VT").is_ok_and(|v| v == "1" || v.eq_ignore_ascii_case("true")) {
        return;
    }

    if let Ok(dir) = env::var("GHOSTTY_VT_LIB_DIR") {
        let dir = dir.trim();
        if !dir.is_empty() {
            println!("cargo:rustc-link-search=native={dir}");
            println!("cargo:rustc-link-lib=ghostty-vt");
            println!("cargo:rustc-cfg=has_ghostty_vt");
            return;
        }
    }

    let candidates: Vec<String> = match env::var("PKG_CONFIG") {
        Ok(v) if !v.trim().is_empty() => vec![v],
        _ => vec!["pkg-config".into(), "pkgconf".into()],
    };
    let output = candidates.iter().find_map(|bin| {
        let out = Command::new(bin)
            .args(["--libs", "libghostty-vt"])
            .output()
            .ok()?;
        out.status.success().then_some(out)
    });
    let Some(output) = output else {
        return;
    };

    let flags = String::from_utf8_lossy(&output.stdout);
    let mut linked = false;
    for flag in flags.split_whitespace() {
        if let Some(path) = flag.strip_prefix("-L") {
            if !path.is_empty() {
                println!("cargo:rustc-link-search=native={path}");
            }
        } else if let Some(lib) = flag.strip_prefix("-l") {
            if !lib.is_empty() {
                println!("cargo:rustc-link-lib={lib}");
                linked = true;
            }
        }
    }

    if linked {
        println!("cargo:rustc-cfg=has_ghostty_vt");
    }
}
