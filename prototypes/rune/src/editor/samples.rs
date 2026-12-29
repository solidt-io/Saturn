use super::*;
use std::collections::{BTreeMap, BTreeSet};

/// A private checkout per demo session. Sample edits never cross the daemon
/// boundary or reference the machine running the client.
pub(super) struct Samples(BTreeMap<String, (String, usize)>);

impl Samples {
    pub(super) fn new() -> Self {
        const IGNORE: &str = "node_modules/
dist/
out/
.saturn/
saturn.local.toml
/.claude/settings.local.json
*.log
.hutch/
packages/desktop/build/
packages/desktop/artifacts/
.cottontail-tmp/
target/
";
        Self(
            [
                (".gitignore", IGNORE),
                (
                    "query.sql",
                    "SELECT 'Saturn' AS project;\nSELECT 1 AS value;\n",
                ),
                ("README.md", "# Saturn\n\nSample workspace\n"),
                (
                    "Cargo.toml",
                    "[package]\nname = \"saturn\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
                ),
                ("src/main.rs", "fn main() {\n    println!(\"Saturn\");\n}\n"),
            ]
            .into_iter()
            .map(|(key, value)| (key.to_owned(), (value.to_owned(), 1)))
            .collect(),
        )
    }

    pub(super) fn call(&mut self, method: &str, params: &Value) -> Result<Value, String> {
        let path = params["path"].as_str().unwrap_or_default();
        match method {
            "editor.read" | "editor.save" => {
                let (text, revision) = self
                    .0
                    .get_mut(path)
                    .ok_or_else(|| format!("No such file: {path}"))?;
                if method == "editor.save" {
                    if params["revision"]
                        .as_str()
                        .and_then(|s| s.parse::<usize>().ok())
                        != Some(*revision)
                    {
                        return Err("File changed since it was opened".into());
                    }
                    *text = params["text"].as_str().ok_or("Missing text")?.to_owned();
                    *revision += 1;
                }
                Ok(json!({"text": text, "revision":revision.to_string()}))
            }
            "editor.list" | "composer.paths" => {
                let prefix = if path.is_empty() {
                    String::new()
                } else {
                    format!("{path}/")
                };
                let entries: BTreeSet<_> = self
                    .0
                    .keys()
                    .filter_map(|file| {
                        let relative = file.strip_prefix(&prefix)?;
                        if method == "editor.list"
                            && let Some((dir, _)) = relative.split_once('/')
                        {
                            return Some((false, dir));
                        }
                        Some((true, relative))
                    })
                    .collect();
                Ok(Value::Array(
                    entries
                        .into_iter()
                        .map(|(file, name)| json!({"name":name,"directory":!file}))
                        .collect(),
                ))
            }
            "editor.search" => {
                let query = params["query"].as_str().unwrap_or_default().to_lowercase();
                let mut hits = vec![];
                for (path, (content, _)) in &self.0 {
                    for (i, text) in content.lines().enumerate() {
                        if text.to_lowercase().contains(&query) {
                            hits.push(json!({"path":path, "line":i+1, "text":text}));
                            if hits.len() == 150 {
                                return Ok(Value::Array(hits));
                            }
                        }
                    }
                }
                Ok(Value::Array(hits))
            }
            _ => Err("Unsupported sample operation".into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Samples, json};
    #[test]
    fn sample_isolated_between_sessions_and_checks_saved_revision() {
        let mut a = Samples::new();
        let mut b = Samples::new();
        let path = json!({"path":".gitignore"});
        let read = a.call("editor.read", &path).unwrap();
        let update = json!({"path":".gitignore","revision":read["revision"],"text":"test\n"});
        let saved = a.call("editor.save", &update).unwrap();
        assert_ne!(saved["revision"], read["revision"]);
        assert!(a.call("editor.save", &update).is_err());
        assert_eq!(b.call("editor.read", &path).unwrap(), read);
        assert!(
            a.call("editor.read", &json!({"path":"../other/.gitignore"}))
                .is_err()
        );
        assert_eq!(
            a.call("editor.search", &json!({"query":"TEST"})).unwrap()[0]["path"],
            ".gitignore"
        );
        assert_eq!(
            a.call("editor.list", &json!({"path":"src"})).unwrap(),
            json!([{"name":"main.rs","directory":false}])
        );
    }
}
