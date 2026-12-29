use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::Command;

fn run(root: &Path, args: &[&str]) -> String {
    let out = Command::new(env!("CARGO_BIN_EXE_saturn"))
        .env("SATURN_HOME", root)
        .env("PATH", root.join("bin"))
        .env("SATURN_URL", "ws://127.0.0.1:1")
        .arg("desktop")
        .args(args)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap()
}

fn host(path: &Path, title: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(
        path,
        format!("#!/bin/sh\necho {title}\nfor arg do printf '[%s]\\n' \"$arg\"; done\n"),
    )
    .unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
}

#[test]
fn preference_is_local_reversible_and_keeps_arguments_separate() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    host(&root.join("bin/saturn-desktop"), "old");
    let new = root.join("data/native/current/bin/saturn-rune");
    host(&new, "rune");
    let status: serde_json::Value = serde_json::from_str(&run(root, &["--status"])).unwrap();
    assert_eq!(status["default"], "legacy");
    assert_eq!(run(root, &[]), "old\n");
    assert_eq!(run(root, &["--set-default", "rune"]), "rune\n");
    assert_eq!(run(root, &[]), "rune\n[--live]\n");
    let file = "one path/$(echo example).rn";
    assert_eq!(
        run(root, &["--ui", file]),
        format!("rune\n[--live]\n[--ui]\n[{file}]\n")
    );
    assert_eq!(
        run(
            root,
            &["--sample", "--window-id", "work", "--profile", "minimal"]
        ),
        "rune\n[--sample]\n[--window-id]\n[work]\n[--profile]\n[minimal]\n"
    );
    assert_eq!(run(root, &["--legacy"]), "old\n");
    assert_eq!(run(root, &["--bundled"]), "rune\n[--live]\n[--bundled]\n");
    assert!(!root.join("config/config.toml").exists());
    fs::remove_file(new).unwrap();
    assert_eq!(run(root, &[]), "old\n");
    fs::write(root.join("config/desktop-client"), "bad data").unwrap();
    assert_eq!(run(root, &["--legacy"]), "old\n");
    assert_eq!(run(root, &["--set-default", "legacy"]), "legacy\n");
    assert_eq!(run(root, &[]), "old\n");
}
