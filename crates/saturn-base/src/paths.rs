use std::path::{Path, PathBuf};

#[derive(Clone, Debug)]
pub struct Paths {
    pub config: PathBuf,
    pub state: PathBuf,
    pub data: PathBuf,
}

pub fn home() -> PathBuf {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/"))
}

fn xdg(name: &str, fallback: &str) -> PathBuf {
    match std::env::var(name) {
        Ok(v) if v.starts_with('/') => PathBuf::from(v),
        _ => home().join(fallback),
    }
}

pub fn paths() -> Paths {
    if let Some(root) = std::env::var_os("SATURN_HOME").filter(|v| !v.is_empty()) {
        let root = PathBuf::from(root);
        return Paths {
            config: root.join("config"),
            state: root.join("state"),
            data: root.join("data"),
        };
    }
    Paths {
        config: xdg("XDG_CONFIG_HOME", ".config").join("saturn"),
        state: xdg("XDG_STATE_HOME", ".local/state").join("saturn"),
        data: xdg("XDG_DATA_HOME", ".local/share").join("saturn"),
    }
}

pub fn ensure_dirs(p: &Paths) -> std::io::Result<()> {
    for d in [
        p.config.clone(),
        p.state.clone(),
        p.data.clone(),
        p.state.join("scrollback"),
        p.data.join("worktrees"),
    ] {
        std::fs::create_dir_all(d)?;
    }
    Ok(())
}

/// Like path.resolve: absolute, with "." and ".." folded, without touching the filesystem.
pub fn resolve(p: &str) -> String {
    let base = if p.starts_with('/') {
        PathBuf::from("/")
    } else {
        std::env::current_dir().unwrap_or_else(|_| PathBuf::from("/"))
    };
    normalize(&base.join(p))
}

pub fn normalize(p: &Path) -> String {
    let mut out: Vec<String> = Vec::new();
    for c in p.components() {
        match c {
            std::path::Component::ParentDir => {
                out.pop();
            }
            std::path::Component::Normal(s) => out.push(s.to_string_lossy().into_owned()),
            _ => {}
        }
    }
    format!("/{}", out.join("/"))
}

pub fn expand_home(p: &str) -> String {
    if p == "~" {
        return home().to_string_lossy().into_owned();
    }
    if let Some(rest) = p.strip_prefix("~/") {
        return normalize(&home().join(rest));
    }
    resolve(p)
}

pub fn tildify(p: &str) -> String {
    let h = home().to_string_lossy().into_owned();
    if p == h {
        "~".into()
    } else if let Some(rest) = p.strip_prefix(&format!("{h}/")) {
        format!("~/{rest}")
    } else {
        p.into()
    }
}

pub fn join(a: &str, b: &str) -> String {
    normalize(&Path::new(a).join(b))
}

pub fn basename(p: &str) -> String {
    Path::new(p)
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default()
}

pub fn dirname(p: &str) -> String {
    match Path::new(p).parent() {
        Some(d) if !d.as_os_str().is_empty() => d.to_string_lossy().into_owned(),
        _ => {
            if p.starts_with('/') {
                "/".into()
            } else {
                ".".into()
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tildify_round_trips() {
        let h = home().to_string_lossy().into_owned();
        assert_eq!(tildify(&h), "~");
        assert_eq!(tildify(&format!("{h}/dev/x")), "~/dev/x");
        assert_eq!(expand_home("~/dev/x"), format!("{h}/dev/x"));
        assert_eq!(normalize(Path::new("/a/b/../c/./d")), "/a/c/d");
    }
}
