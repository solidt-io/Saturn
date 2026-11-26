use std::path::Path;

use saturn_base::paths::{join, resolve};

pub fn now() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

pub fn id() -> String {
    saturn_base::token::random_id(6)
}

pub fn exists(p: &str) -> bool {
    Path::new(p).exists()
}

pub fn title_from(text: &str, max: usize) -> String {
    let line = text
        .lines()
        .find(|l| !l.trim().is_empty())
        .map(str::trim)
        .unwrap_or("");
    if line.chars().count() > max {
        let cut: String = line.chars().take(max - 1).collect();
        format!("{}…", cut.trim_end())
    } else {
        line.to_string()
    }
}

pub fn iso_now() -> String {
    chrono::Utc::now()
        .format("%Y-%m-%dT%H:%M:%S%.3fZ")
        .to_string()
}

/// A path an agent or test runner printed, relative to wherever it ran; tries shorter suffixes so a path from a
/// monorepo package or a container still finds the file in this checkout.
pub fn locate(file: &str, cwd: &str) -> String {
    let absolute = file.starts_with('/');
    let abs = if absolute {
        resolve(file)
    } else {
        resolve(&join(cwd, file))
    };
    if exists(&abs) || !exists(cwd) {
        return abs;
    }
    let parts: Vec<&str> = file.split('/').filter(|s| !s.is_empty()).collect();
    for i in (if absolute { 0 } else { 1 })..parts.len() {
        let candidate = join(cwd, &parts[i..].join("/"));
        if exists(&candidate) {
            return candidate;
        }
    }
    abs
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn titles() {
        assert_eq!(title_from("\n  fix the build  \nmore", 60), "fix the build");
        assert_eq!(title_from(&"x".repeat(70), 60).chars().count(), 60);
        assert!(title_from(&"x".repeat(70), 60).ends_with('…'));
    }
}
