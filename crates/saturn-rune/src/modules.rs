//! Resolve only explicit `mod foo;` imports. The graph remembers failed
//! lookups, so creating a missing file is itself a reload event.
use crate::{diagnostic, file::read_file, package::Directory};
use anyhow::{Result, anyhow, ensure};
use rune::{Item, ast::Spanned, compile, item::ComponentRef};
use std::{collections::BTreeMap, path::{Path, PathBuf}};

type Text = Result<String, String>;
type Source = Result<Option<String>, String>;

#[derive(Default)]
pub struct Modules {
    root: Option<PathBuf>,
    files: BTreeMap<String, Text>,
    bytes: usize,
}

impl Modules {
    pub fn new(path: &Path) -> Self {
        Self { root: path.parent().map(Path::to_owned), ..Self::default() }
    }

    fn read(&self, name: &str) -> Text {
        let Some(root) = &self.root else {
            return Err("Source loading is not supported in this context".into());
        };
        Directory::open(root, "rune").and_then(|d| d.read(name)).map_err(diagnostic)
    }

    fn load_module(&mut self, item: &Item) -> Result<rune::Source> {
        let mut path = String::new();
        for part in item {
            let ComponentRef::Str(name) = part else {anyhow::bail!("Expected a local module")};
            ensure!(name.len() <= 60 && name.starts_with(|c: char| c.is_ascii_lowercase())
                && name.bytes().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'_'),
                "Expected a lowercase module name");
            if !path.is_empty() { path.push('/'); }
            path.push_str(name);
            ensure!(path.len() < 240, "Module path is too long");
        }
        ensure!(!path.is_empty() && self.files.len() < 32, "Expected at most 32 imported modules");
        path.push_str(".rn");
        let text = self.read(&path);
        self.files.insert(path.clone(), text.clone());
        let code = text.map_err(|e| anyhow!("rune/{path}: {e}"))?;
        self.bytes += code.len();
        ensure!(self.bytes <= 512 * 1024, "Imported modules exceed 512 KiB");
        let name = format!("rune/{path}");
        Ok(rune::Source::with_path(&name, code, &name)?)
    }

    pub fn paths(&self) -> impl Iterator<Item = &str> {
        self.files.keys().map(String::as_str)
    }

    pub(crate) fn location(&self, entry: &str, code: &str, token: &str) -> Option<String> {
        std::iter::once((entry.to_owned(), code))
            .chain(self.files.iter().filter_map(|(name, source)|
                Some((format!("rune/{name}"), source.as_ref().ok()?.as_str()))))
            .find_map(|(file, text)| text.lines().position(|line| line.contains(token)
                && !line.trim_start().starts_with("//")).map(|i| format!("{file}:{}",i+1)))
    }
}

impl compile::SourceLoader for Modules {
    fn load(&mut self, _: &rune::alloc::path::Path, item: &Item, span: &dyn Spanned) -> compile::Result<rune::Source> {
        self.load_module(item).map_err(|e| compile::Error::msg(span, e.to_string()))
    }
}

#[derive(PartialEq)]
struct Graph {
    root: Source,
    imports: BTreeMap<String, Text>,
}

/// A script and its explicitly loaded modules are one atomic generation.
/// Only the worker touches this object. No directory traversal or code from
/// siblings, projects, or other packages is included.
pub struct ProjectFile {
    path: PathBuf,
    last: Option<Graph>,
    pending: Option<Graph>,
}

impl ProjectFile {
    pub fn new(path: PathBuf) -> Self {
        Self { path, last: None, pending: None }
    }

    fn sample(&self, imports: Option<&BTreeMap<String, Text>>) -> Graph {
        let root = read_file(&self.path).map_err(diagnostic);
        let modules = Modules::new(&self.path);
        let imports = imports.into_iter().flat_map(|m| m.keys())
            .map(|name| (name.clone(),modules.read(name))).collect();
        Graph {root, imports}
    }

    pub fn poll<T>(&mut self, force: bool, compile: impl FnOnce(&str, &mut Modules) -> Result<T>) -> Option<Result<Option<T>>> {
        let mut sample = self.sample(self.last.as_ref().map(|g| &g.imports));
        if !force {
            if self.last.as_ref() == Some(&sample) {
                self.pending = None;
                return None;
            }
            if self.pending.as_ref() != Some(&sample) {
                self.pending = Some(sample);
                return None;
            }
        }
        self.pending = None;
        let mut modules = Modules::new(&self.path);
        let candidate = match &sample.root {
            Ok(Some(source)) => compile(source, &mut modules).map(Some),
            Ok(None) => Ok(None),
            Err(error) => Err(anyhow!(error.clone())),
        };
        sample.imports = modules.files;
        if self.sample(Some(&sample.imports)) != sample {
            self.last = None;
            return None;
        }
        self.last = Some(sample);
        Some(candidate)
    }

    /// Check a fresh snapshot without changing watch state or publishing it.
    pub fn check<T>(&self, compile: impl FnOnce(&str, &mut Modules) -> Result<T>) -> Result<Option<T>> {
        Self::new(self.path.clone()).poll(true, compile)
            .ok_or_else(||anyhow!("Files changed during validation, please retry"))?
    }
}
