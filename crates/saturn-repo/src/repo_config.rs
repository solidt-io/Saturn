//! Port of packages/daemon/src/repo-config.ts: saturn.toml and saturn.local.toml on top of what Saturn can
//! detect on its own from package.json, justfile, Makefile, composer.json, deno.json, Cargo.toml,
//! pyproject.toml, phpunit.xml, go.mod and the compose file.
//!
//! saturn.toml is read with toml_edit and turned into a serde_json value so keys keep their file order, as
//! they do in the TS version; the `toml` crate's own map sorts them.

use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use regex::Regex;
use saturn_base::protocol::{
    CommandDef, ConfigSource, RepoConfig, RepoServices, Reporter, TestDef,
};
use serde_json::{Map, Value};

use crate::js;

pub const COMPOSE_FILES: &[&str] = &[
    "compose.yaml",
    "compose.yml",
    "docker-compose.yml",
    "docker-compose.yaml",
];
const SKIP: &[&str] = &[
    "node_modules",
    "vendor",
    "dist",
    "build",
    "target",
    "out",
    "coverage",
    "tmp",
];
const MARKERS: &[&str] = &[
    "package.json",
    "composer.json",
    "deno.json",
    "justfile",
    "Justfile",
    "Makefile",
    "Cargo.toml",
    "pyproject.toml",
    "go.mod",
];
const MAX_DIRS: usize = 40;

fn re(p: &str) -> Regex {
    Regex::new(p).expect("static regex")
}

macro_rules! regex {
    ($name:ident, $p:expr) => {
        static $name: LazyLock<Regex> = LazyLock::new(|| re($p));
    };
}

regex!(TEST_NAME, r"^(test|tests|e2e|spec)(:|$)|:(test|e2e)$");
regex!(
    INTERACTIVE,
    r"(^|:)(ui|debug|watch|dev|headed|open|serve|report)$"
);
regex!(
    PNPM_BLOCK,
    r"(?m)^packages:\s*\n((?:[ \t]+-.*\n?|[ \t]*#.*\n?|\s*\n)*)"
);
regex!(PNPM_ITEM, r#"(?m)^[ \t]+-\s*["']?([^"'#\n]+?)["']?\s*$"#);
regex!(STAR, r"^(.*?)/?\*\*?$");
regex!(QUOTED, r#""[^"]*"|'[^']*'"#);
regex!(CHAIN, r"[;&|]");
regex!(VITEST, r"(^|\s|/)vitest(\s|$)");
regex!(PLAYWRIGHT, r"(^|\s|/)playwright\s+test(\s|$)");
regex!(PYTEST, r"(^|\s|/)(pytest|py\.test)(\s|$)");
regex!(PHPUNIT, r"(^|\s|/)phpunit(\s|$)");
regex!(PRE_POST, r"^(pre|post).");
regex!(PRE_POST_PREFIX, r"^(pre|post)");
// The TS patterns end in `:(?!=)`; the regex crate has no lookahead, so `not_assignment` checks the next char.
regex!(JUST_RECIPE, r"(?m)^@?([A-Za-z][\w-]*)(?:\s[^:=]*)?:");
regex!(MAKE_TARGET, r"(?m)^([A-Za-z][\w-]*):");
regex!(PYTEST_TOOL, r"\[tool\.pytest");
regex!(COMPOSE_OTHER, r"^(docker-)?compose\.[\w.-]+\.ya?ml$");
regex!(OVERRIDE, r"\.override\.");
regex!(YAML_EXT, r"(\.ya?ml)$");
regex!(
    COMPOSE_PORT,
    r"(?i)\$\{([A-Za-z_]\w*?PORT\w*):?-(\d{2,5})\}"
);
regex!(ENV_NAME, r"^[A-Za-z_]\w*$");
regex!(BARE_KEY, r"^[\w-]+$");

static EMPTY: LazyLock<Map<String, Value>> = LazyLock::new(Map::new);

fn table(v: Option<&Value>) -> &Map<String, Value> {
    v.and_then(Value::as_object).unwrap_or(&EMPTY)
}

fn toml_value(v: &toml_edit::Value) -> Value {
    use toml_edit::Value as T;
    match v {
        T::String(s) => Value::String(s.value().clone()),
        T::Integer(i) => Value::from(*i.value()),
        T::Float(f) => serde_json::Number::from_f64(*f.value())
            .map(Value::Number)
            .unwrap_or(Value::Null),
        T::Boolean(b) => Value::Bool(*b.value()),
        // smol-toml hands dates over as Date objects, which every reader here treats as "not a string".
        T::Datetime(_) => Value::Object(Map::new()),
        T::Array(a) => Value::Array(a.iter().map(toml_value).collect()),
        T::InlineTable(t) => Value::Object(
            t.iter()
                .map(|(k, v)| (k.to_string(), toml_value(v)))
                .collect(),
        ),
    }
}

fn toml_item(i: &toml_edit::Item) -> Value {
    match i {
        toml_edit::Item::None => Value::Null,
        toml_edit::Item::Value(v) => toml_value(v),
        toml_edit::Item::Table(t) => toml_table(t),
        toml_edit::Item::ArrayOfTables(a) => Value::Array(a.iter().map(toml_table).collect()),
    }
}

fn toml_table(t: &toml_edit::Table) -> Value {
    Value::Object(
        t.iter()
            .map(|(k, v)| (k.to_string(), toml_item(v)))
            .collect(),
    )
}

fn read_toml(file: &Path, errors: &mut Vec<String>) -> Option<Map<String, Value>> {
    if !file.exists() {
        return None;
    }
    let parsed = std::fs::read_to_string(file)
        .map_err(|e| e.to_string())
        .and_then(|s| {
            s.parse::<toml_edit::DocumentMut>()
                .map_err(|e| e.to_string().trim_end().to_string())
        });
    match parsed {
        Ok(doc) => match toml_table(doc.as_table()) {
            Value::Object(m) => Some(m),
            _ => Some(Map::new()),
        },
        Err(e) => {
            errors.push(format!("{}: {e}", file.display()));
            None
        }
    }
}

fn read_json(file: &Path) -> Map<String, Value> {
    std::fs::read_to_string(file)
        .ok()
        .and_then(|s| serde_json::from_str::<Value>(&s).ok())
        .and_then(|v| match v {
            Value::Object(m) => Some(m),
            _ => None,
        })
        .unwrap_or_default()
}

fn read_text(file: &Path) -> String {
    std::fs::read_to_string(file).unwrap_or_default()
}

fn subdirs(p: &Path) -> Vec<String> {
    let Ok(rd) = std::fs::read_dir(p) else {
        return Vec::new();
    };
    let mut out: Vec<String> = rd
        .flatten()
        .filter(|d| d.file_type().is_ok_and(|t| t.is_dir()))
        .map(|d| d.file_name().to_string_lossy().into_owned())
        .filter(|n| !n.starts_with('.') && !SKIP.contains(&n.as_str()))
        .collect();
    out.sort();
    out
}

fn strings(v: Option<&Value>) -> Vec<String> {
    v.and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|x| x.as_str().map(Into::into))
                .collect()
        })
        .unwrap_or_default()
}

/// Like path.join for a root and a relative dir that may be empty.
fn at(root: &str, dir: &str) -> PathBuf {
    if dir.is_empty() {
        PathBuf::from(root)
    } else {
        Path::new(root).join(dir)
    }
}

pub fn workspace_globs(root: &str) -> Vec<String> {
    let pkg = read_json(&at(root, "package.json"));
    let mut globs = strings(pkg.get("workspaces"));
    globs.extend(strings(table(pkg.get("workspaces")).get("packages")));
    let yaml = read_text(&at(root, "pnpm-workspace.yaml"));
    if let Some(block) = PNPM_BLOCK.captures(&yaml) {
        globs.extend(PNPM_ITEM.captures_iter(&block[1]).map(|m| m[1].to_string()));
    }
    globs
}

fn expand(root: &str, glob: &str) -> Vec<String> {
    if glob.starts_with('!') {
        return Vec::new();
    }
    let clean = glob.strip_prefix("./").unwrap_or(glob);
    let clean = clean.strip_suffix('/').unwrap_or(clean);
    let Some(star) = STAR.captures(clean) else {
        return if at(root, clean).is_dir() {
            vec![clean.to_string()]
        } else {
            Vec::new()
        };
    };
    let base = &star[1];
    subdirs(&at(root, base))
        .into_iter()
        .map(|d| {
            if base.is_empty() {
                d
            } else {
                format!("{base}/{d}")
            }
        })
        .collect()
}

pub struct PackageDirs {
    pub dirs: Vec<String>,
    pub members: Vec<String>,
}

/// Folders below the repo root with their own scripts: workspace members first, then folders with a manifest one or two levels down (e2e/, apps/web/).
pub fn package_dirs(root: &str) -> PackageDirs {
    let mut members: Vec<String> = Vec::new();
    for d in workspace_globs(root).iter().flat_map(|g| expand(root, g)) {
        if !members.contains(&d) {
            members.push(d);
        }
    }
    let mut dirs = members.clone();
    let has = |d: &str| MARKERS.iter().any(|m| at(root, d).join(m).exists());
    for d in subdirs(Path::new(root)) {
        if members.contains(&d) {
            continue;
        }
        if has(&d) {
            dirs.push(d);
        } else {
            for sub in subdirs(&at(root, &d)) {
                let both = format!("{d}/{sub}");
                if !members.contains(&both) && has(&both) {
                    dirs.push(both);
                }
            }
        }
    }
    let dirs = dirs.into_iter().filter(|d| has(d)).take(MAX_DIRS).collect();
    PackageDirs { dirs, members }
}

fn package_manager(root: &str, dir: &str) -> &'static str {
    let mut d = dir.to_string();
    loop {
        let p = at(root, &d);
        if p.join("pnpm-lock.yaml").exists() {
            return "pnpm";
        }
        if p.join("bun.lock").exists() || p.join("bun.lockb").exists() {
            return "bun";
        }
        if p.join("yarn.lock").exists() {
            return "yarn";
        }
        if p.join("package-lock.json").exists() {
            return "npm";
        }
        if d.is_empty() {
            return "npm";
        }
        d = d.rfind('/').map(|i| d[..i].to_string()).unwrap_or_default();
    }
}

fn compound(body: &str) -> bool {
    CHAIN.is_match(&QUOTED.replace_all(body, ""))
}

fn reporter(sep: &[String], args: &[&str], env: &[(&str, &str)]) -> Reporter {
    Reporter {
        args: sep
            .iter()
            .cloned()
            .chain(args.iter().map(|a| a.to_string()))
            .collect(),
        env: env
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect(),
    }
}

/// Only a script that is a single runner call can take extra args; a chain like `a && b` would hand them to the last command only.
pub fn reporter_for(body: &str, pm: Option<&str>) -> Option<Reporter> {
    if compound(body) {
        return None;
    }
    let sep: Vec<String> = if pm.is_some_and(|p| !p.is_empty() && p != "bun") {
        vec!["--".into()]
    } else {
        Vec::new()
    };
    if VITEST.is_match(body) {
        return Some(reporter(
            &sep,
            &[
                "--reporter=default",
                "--reporter=junit",
                "--outputFile.junit={report}",
            ],
            &[],
        ));
    }
    if PLAYWRIGHT.is_match(body) {
        return Some(reporter(
            &sep,
            &["--reporter=list,junit"],
            &[("PLAYWRIGHT_JUNIT_OUTPUT_FILE", "{report}")],
        ));
    }
    if PYTEST.is_match(body) {
        return Some(reporter(&sep, &["--junitxml={report}"], &[]));
    }
    if PHPUNIT.is_match(body) {
        return Some(reporter(&sep, &["--log-junit", "{report}"], &[]));
    }
    None
}

#[derive(Default)]
struct Found {
    commands: Vec<CommandDef>,
    tests: Vec<TestDef>,
}

impl Found {
    fn add(
        &mut self,
        dir: Option<&str>,
        name: &str,
        run: String,
        source: ConfigSource,
        body: &str,
        pm: Option<&str>,
    ) {
        if self.commands.iter().any(|c| c.name == name) || self.tests.iter().any(|t| t.name == name)
        {
            return;
        }
        let dir = dir.map(Into::into);
        if TEST_NAME.is_match(name) && !INTERACTIVE.is_match(name) {
            self.tests.push(TestDef {
                name: name.into(),
                run,
                dir,
                source,
                report: None,
                reporter: reporter_for(body, pm),
            });
        } else {
            self.commands.push(CommandDef {
                name: name.into(),
                run,
                dir,
                source,
            });
        }
    }
}

fn scripts(file: &Path, key: &str) -> Vec<(String, String)> {
    let json = read_json(file);
    table(json.get(key))
        .iter()
        .filter_map(|(k, v)| match v {
            Value::String(s) => Some((k.clone(), s.clone())),
            Value::Array(_) => Some((k.clone(), strings(Some(v)).join(" && "))),
            _ => None,
        })
        .collect()
}

fn not_assignment(text: &str, end: usize) -> bool {
    !text[end..].starts_with('=')
}

fn detect_in(root: &str, dir: &str) -> Found {
    let p = at(root, dir);
    let d = if dir.is_empty() { None } else { Some(dir) };
    let mut out = Found::default();

    if p.join("package.json").exists() {
        let pm = package_manager(root, dir);
        let list = scripts(&p.join("package.json"), "scripts");
        let names: HashSet<&str> = list.iter().map(|(n, _)| n.as_str()).collect();
        for (name, body) in &list {
            if !PRE_POST.is_match(name)
                || !names.contains(PRE_POST_PREFIX.replace(name, "").as_ref())
            {
                out.add(
                    d,
                    name,
                    format!("{pm} run {name}"),
                    ConfigSource::PackageJson,
                    body,
                    Some(pm),
                );
            }
        }
    }
    for f in ["deno.json", "deno.jsonc"] {
        if p.join(f).exists() {
            for (name, body) in scripts(&p.join(f), "tasks") {
                out.add(
                    d,
                    &name,
                    format!("deno task {name}"),
                    ConfigSource::DenoJson,
                    &body,
                    None,
                );
            }
        }
    }
    if let Some(just) = ["justfile", "Justfile", ".justfile"]
        .into_iter()
        .find(|f| p.join(f).exists())
    {
        let text = read_text(&p.join(just));
        for m in JUST_RECIPE.captures_iter(&text) {
            if let Some(all) = m.get(0)
                && not_assignment(&text, all.end())
            {
                out.add(
                    d,
                    &m[1],
                    format!("just {}", &m[1]),
                    ConfigSource::Justfile,
                    "",
                    None,
                );
            }
        }
    }
    if p.join("Makefile").exists() {
        let text = read_text(&p.join("Makefile"));
        for m in MAKE_TARGET.captures_iter(&text) {
            if let Some(all) = m.get(0)
                && not_assignment(&text, all.end())
            {
                out.add(
                    d,
                    &m[1],
                    format!("make {}", &m[1]),
                    ConfigSource::Makefile,
                    "",
                    None,
                );
            }
        }
    }
    if p.join("composer.json").exists() {
        for (name, body) in scripts(&p.join("composer.json"), "scripts") {
            out.add(
                d,
                &name,
                format!("composer run-script {name}"),
                ConfigSource::ComposerJson,
                &body,
                Some("composer"),
            );
        }
        if out.tests.is_empty()
            && (p.join("phpunit.xml").exists() || p.join("phpunit.xml.dist").exists())
        {
            out.add(
                d,
                "phpunit",
                "vendor/bin/phpunit".into(),
                ConfigSource::PhpunitXml,
                "phpunit",
                None,
            );
        }
    }
    if out.tests.is_empty() && p.join("Cargo.toml").exists() {
        out.add(
            d,
            "cargo test",
            "cargo test".into(),
            ConfigSource::CargoToml,
            "",
            None,
        );
    }
    if out.tests.is_empty() && p.join("go.mod").exists() {
        out.add(
            d,
            "go test",
            "go test ./...".into(),
            ConfigSource::GoMod,
            "",
            None,
        );
    }
    if out.tests.is_empty()
        && (p.join("pytest.ini").exists()
            || PYTEST_TOOL.is_match(&read_text(&p.join("pyproject.toml"))))
    {
        out.add(
            d,
            "pytest",
            "pytest".into(),
            ConfigSource::PyprojectToml,
            "pytest",
            None,
        );
    }
    out
}

fn install_for(p: &Path) -> Option<&'static str> {
    if p.join("pnpm-lock.yaml").exists() {
        return Some("pnpm install --frozen-lockfile");
    }
    if p.join("bun.lock").exists() || p.join("bun.lockb").exists() {
        return Some("bun install --frozen-lockfile");
    }
    if p.join("yarn.lock").exists() {
        return Some("yarn install");
    }
    if p.join("package-lock.json").exists() {
        return Some("npm ci");
    }
    if p.join("composer.lock").exists() {
        return Some("composer install");
    }
    if p.join("uv.lock").exists() {
        return Some("uv sync");
    }
    None
}

pub fn detect_setup(root: &str, dirs: &[String], members: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    let own = dirs
        .iter()
        .filter(|d| !members.contains(d))
        .map(String::as_str);
    for dir in std::iter::once("").chain(own) {
        if let Some(cmd) = install_for(&at(root, dir)) {
            out.push(if dir.is_empty() {
                cmd.to_string()
            } else {
                format!("(cd {} && {cmd})", js::quote(dir))
            });
        }
    }
    if at(root, ".env.example").exists() && !at(root, ".env").exists() {
        out.push("cp -n .env.example .env".into());
    }
    out
}

pub fn detect_compose(root: &str, dirs: &[String]) -> Option<String> {
    for dir in std::iter::once("").chain(dirs.iter().map(String::as_str)) {
        let p = at(root, dir);
        let named = COMPOSE_FILES
            .iter()
            .find(|f| p.join(f).exists())
            .map(|f| f.to_string());
        let other = named.or_else(|| {
            let mut files: Vec<String> = std::fs::read_dir(&p)
                .map(|rd| {
                    rd.flatten()
                        .map(|e| e.file_name().to_string_lossy().into_owned())
                        .collect()
                })
                .unwrap_or_default();
            files.retain(|f| COMPOSE_OTHER.is_match(f) && !OVERRIDE.is_match(f));
            files.sort();
            files.into_iter().next()
        });
        if let Some(other) = other {
            return Some(if dir.is_empty() {
                other
            } else {
                format!("{dir}/{other}")
            });
        }
    }
    None
}

/// Ports written as ${API_PORT:-3000} in the compose file are the ones a second checkout has to move.
pub fn compose_ports(text: &str) -> BTreeMap<String, u16> {
    let mut out = BTreeMap::new();
    for m in COMPOSE_PORT.captures_iter(text) {
        let Ok(n) = m[2].parse::<u32>() else { continue };
        if n > 0 && n < 65536 && !out.contains_key(&m[1]) {
            out.insert(m[1].to_string(), n as u16);
        }
    }
    out
}

fn label(dir: &str, taken: &mut HashSet<String>) -> String {
    let short = Path::new(dir)
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    if taken.insert(short.clone()) {
        short
    } else {
        dir.into()
    }
}

/// The part of a RepoConfig Saturn works out without a saturn.toml.
#[derive(Clone, Debug, PartialEq)]
pub struct Detected {
    pub setup: Vec<String>,
    pub commands: Vec<CommandDef>,
    pub tests: Vec<TestDef>,
    pub services: RepoServices,
}

pub fn override_file(file: &str) -> String {
    YAML_EXT.replace(file, ".override$1").into_owned()
}

pub fn detect(root: &str) -> Detected {
    let PackageDirs { dirs, members } = package_dirs(root);
    let mut commands = Vec::new();
    let mut tests = Vec::new();
    let mut taken = HashSet::new();
    for dir in std::iter::once("").chain(dirs.iter().map(String::as_str)) {
        let f = detect_in(root, dir);
        let prefix = if dir.is_empty() {
            String::new()
        } else {
            format!("{}/", label(dir, &mut taken))
        };
        commands.extend(f.commands.into_iter().map(|c| CommandDef {
            name: format!("{prefix}{}", c.name),
            ..c
        }));
        tests.extend(f.tests.into_iter().map(|t| TestDef {
            name: format!("{prefix}{}", t.name),
            ..t
        }));
    }
    let compose = detect_compose(root, &dirs);
    let mut ports = BTreeMap::new();
    if let Some(compose) = &compose {
        let file = at(root, compose).to_string_lossy().into_owned();
        ports.extend(compose_ports(&read_text(Path::new(&override_file(&file)))));
        ports.extend(compose_ports(&read_text(Path::new(&file))));
    }
    Detected {
        setup: detect_setup(root, &dirs, &members),
        commands,
        tests,
        services: RepoServices { compose, ports },
    }
}

fn run_of(v: &Value) -> Option<String> {
    if let Value::String(s) = v {
        return Some(s.clone());
    }
    match table(Some(v)).get("run") {
        Some(Value::String(s)) => Some(s.clone()),
        Some(r @ Value::Array(_)) => Some(strings(Some(r)).join(" && ")),
        _ => None,
    }
}

fn setup_of(v: &Value) -> Vec<String> {
    match v {
        Value::String(s) => vec![s.clone()],
        Value::Array(_) => strings(Some(v)),
        _ => match table(Some(v)).get("run") {
            Some(Value::String(s)) => vec![s.clone()],
            r => strings(r),
        },
    }
}

fn dir_of(v: &Value) -> Option<String> {
    match table(Some(v)).get("dir") {
        Some(Value::String(d)) if !d.is_empty() && d != "." => {
            let d = d.strip_prefix("./").unwrap_or(d);
            Some(d.strip_suffix('/').unwrap_or(d).to_string())
        }
        _ => None,
    }
}

fn port_of(v: &Value) -> Option<u16> {
    let f = v.as_f64()?;
    (f.fract() == 0.0 && f > 0.0 && f < 65536.0).then_some(f as u16)
}

fn merge(cfg: &mut RepoConfig, raw: &Map<String, Value>, source: ConfigSource) {
    if let Some(setup) = raw.get("setup") {
        cfg.setup = setup_of(setup);
    }
    for (name, v) in table(raw.get("commands")) {
        let run = run_of(v);
        cfg.commands.retain(|c| &c.name != name);
        if let Some(run) = run.filter(|r| !r.is_empty()) {
            cfg.commands.push(CommandDef {
                name: name.clone(),
                run,
                dir: dir_of(v),
                source,
            });
        }
    }
    for (name, v) in table(raw.get("tests")) {
        let run = run_of(v);
        cfg.tests.retain(|t| &t.name != name);
        let Some(run) = run.filter(|r| !r.is_empty()) else {
            continue;
        };
        let report = table(Some(v))
            .get("report")
            .and_then(Value::as_str)
            .map(String::from);
        let reporter = if report.as_deref().is_some_and(|r| !r.is_empty()) {
            None
        } else {
            reporter_for(&run, None)
        };
        cfg.tests.push(TestDef {
            name: name.clone(),
            run,
            dir: dir_of(v),
            source,
            report,
            reporter,
        });
    }
    for name in strings(raw.get("hide")) {
        cfg.commands.retain(|c| c.name != name);
        cfg.tests.retain(|t| t.name != name);
    }
    let services = table(raw.get("services"));
    if let Some(Value::String(c)) = services.get("compose") {
        cfg.services.compose = Some(c.clone());
    }
    for (name, v) in table(services.get("ports")) {
        if let Some(port) = port_of(v)
            && ENV_NAME.is_match(name)
        {
            cfg.services.ports.insert(name.clone(), port);
        }
    }
}

pub fn load_repo_config(path: &str) -> RepoConfig {
    let d = detect(path);
    let mut cfg = RepoConfig {
        path: path.into(),
        has_config: false,
        setup: d.setup,
        commands: d.commands,
        tests: d.tests,
        services: d.services,
        errors: Vec::new(),
    };
    let main = read_toml(&at(path, "saturn.toml"), &mut cfg.errors);
    let local = read_toml(&at(path, "saturn.local.toml"), &mut cfg.errors);
    if let Some(main) = &main {
        merge(&mut cfg, main, ConfigSource::SaturnToml);
    }
    if let Some(local) = &local {
        merge(&mut cfg, local, ConfigSource::SaturnLocalToml);
    }
    cfg.has_config = main.is_some() || local.is_some();
    cfg
}

pub fn detect_commands(path: &str) -> Vec<CommandDef> {
    detect(path).commands
}

pub fn suggest_repo_config(path: &str) -> String {
    let d = detect(path);
    let first = d.commands.first().map(|c| c.name.as_str()).unwrap_or("dev");
    let test = d.tests.first();
    let mut lines: Vec<String> = vec![
        "# Optional. Saturn already reads package.json, justfile, Makefile, composer.json, deno.json".into(),
        "# and your compose file; only put things here that it gets wrong or cannot know.".into(),
        "# Use saturn.local.toml (gitignored) for changes that are only yours.".into(),
        "".into(),
        "# Runs once in every new worktree. Detected:".into(),
    ];
    if d.setup.is_empty() {
        lines.push("#   (nothing)".into());
    } else {
        lines.extend(d.setup.iter().map(|s| format!("#   {s}")));
    }
    let key = if BARE_KEY.is_match(first) {
        first.to_string()
    } else {
        js::quote(first)
    };
    let ports = d
        .services
        .ports
        .iter()
        .map(|(k, v)| format!("{k} = {v}"))
        .collect::<Vec<_>>()
        .join(", ");
    lines.extend([
        "# setup = []".into(),
        "".into(),
        "# Hide detected scripts you never run from Saturn.".into(),
        "# hide = []".into(),
        "".into(),
        "# [commands]".into(),
        format!("# {key} = \"…\"   # override or add; use {{ run = \"…\", dir = \"sub/dir\" }} for a subfolder"),
        "".into(),
        "# [tests.smoke]".into(),
        format!("# run = {}", js::quote(test.map(|t| t.run.as_str()).unwrap_or("pnpm test"))),
        "# report = \"junit.xml\"   # only if the runner writes JUnit somewhere Saturn cannot guess".into(),
        "".into(),
        "# [services]".into(),
        format!("# compose = {}", js::quote(d.services.compose.as_deref().unwrap_or("compose.yaml"))),
        format!("# ports = {{ {} }}   # moved by 100 per worktree", if ports.is_empty() { "API_PORT = 3000" } else { &ports }),
        "".into(),
    ]);
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn temp_repo(files: &[(&str, &str)]) -> (tempfile::TempDir, String) {
        let dir = tempfile::Builder::new()
            .prefix("saturn-test-")
            .tempdir()
            .expect("tempdir");
        for (name, body) in files {
            let p = dir.path().join(name);
            fs::create_dir_all(p.parent().expect("parent")).expect("mkdir");
            fs::write(p, body).expect("write");
        }
        let path = dir.path().to_string_lossy().into_owned();
        (dir, path)
    }

    #[test]
    fn reads_saturn_toml_and_lets_saturn_local_toml_override() {
        let (_d, dir) = temp_repo(&[
            (
                "saturn.toml",
                "setup = [\"pnpm i\"]\n[commands]\ndev = \"pnpm dev\"\n[tests.unit]\nrun = \"vitest run\"\nreport = \"junit.xml\"\n",
            ),
            (
                "saturn.local.toml",
                "[commands]\ndev = \"pnpm dev --port 4000\"\n",
            ),
        ]);
        let c = load_repo_config(&dir);
        assert!(c.has_config);
        assert_eq!(c.setup, vec!["pnpm i"]);
        fs::write(
            Path::new(&dir).join("saturn.toml"),
            "[setup]\nrun = [\"a\", \"b\"]\n",
        )
        .expect("write");
        assert_eq!(load_repo_config(&dir).setup, vec!["a", "b"]);
        assert_eq!(
            c.commands
                .iter()
                .find(|x| x.name == "dev")
                .map(|x| x.run.as_str()),
            Some("pnpm dev --port 4000")
        );
        assert_eq!(
            c.commands
                .iter()
                .find(|x| x.name == "dev")
                .map(|x| x.source),
            Some(ConfigSource::SaturnLocalToml)
        );
        assert_eq!(c.tests.len(), 1);
        assert_eq!(
            (
                c.tests[0].name.as_str(),
                c.tests[0].run.as_str(),
                c.tests[0].report.as_deref()
            ),
            ("unit", "vitest run", Some("junit.xml"))
        );
        assert_eq!(c.tests[0].reporter, None);
    }

    #[test]
    fn reports_a_broken_saturn_toml_instead_of_guessing() {
        let (_d, dir) = temp_repo(&[("saturn.toml", "[tests.unit\nrun = 1")]);
        let c = load_repo_config(&dir);
        assert_eq!(c.errors.len(), 1);
        assert!(c.errors[0].starts_with(&format!("{dir}/saturn.toml: ")));
        assert!(!c.has_config);
    }

    #[test]
    fn reads_scripts_tests_setup_compose_and_ports_without_a_saturn_toml() {
        let pkg = serde_json::json!({
            "scripts": {
                "test": "playwright test",
                "test:runtime": "npm run -s sanitize && playwright test --grep @admin",
                "test:ui": "playwright test --ui",
                "pretest": "echo hi",
                "stack:up": "tsx up.ts",
            }
        })
        .to_string();
        let (_d, dir) = temp_repo(&[
            (
                "docker-compose.yml",
                "services:\n  web:\n    ports: ['${WEB_PORT:-8088}:80']\n",
            ),
            (
                "docker-compose.override.yml",
                "services:\n  db:\n    ports: ['${DB_PORT:-3306}:3306']\n",
            ),
            ("e2e/package-lock.json", "{}"),
            ("e2e/compose.e2e.yml", "services: {}\n"),
            ("e2e/package.json", &pkg),
            ("apps/notes/x", ""),
        ]);
        let c = load_repo_config(&dir);
        assert!(!c.has_config);
        let tests: Vec<(&str, Option<&str>, &str)> = c
            .tests
            .iter()
            .map(|t| (t.name.as_str(), t.dir.as_deref(), t.run.as_str()))
            .collect();
        assert_eq!(
            tests,
            vec![
                ("e2e/test", Some("e2e"), "npm run test"),
                ("e2e/test:runtime", Some("e2e"), "npm run test:runtime")
            ]
        );
        assert_eq!(
            c.tests[0].reporter,
            Some(Reporter {
                args: vec!["--".into(), "--reporter=list,junit".into()],
                env: BTreeMap::from([("PLAYWRIGHT_JUNIT_OUTPUT_FILE".into(), "{report}".into())]),
            })
        );
        assert_eq!(c.tests[1].reporter, None);
        assert_eq!(
            c.commands
                .iter()
                .map(|x| x.name.as_str())
                .collect::<Vec<_>>(),
            vec!["e2e/test:ui", "e2e/stack:up"]
        );
        assert_eq!(c.setup, vec![r#"(cd "e2e" && npm ci)"#]);
        assert_eq!(
            c.services,
            RepoServices {
                compose: Some("docker-compose.yml".into()),
                ports: BTreeMap::from([("DB_PORT".into(), 3306), ("WEB_PORT".into(), 8088)])
            }
        );
        let s = suggest_repo_config(&dir);
        assert!(s.starts_with("# Optional"));
        assert!(s.contains("# \"e2e/test:ui\" = \"…\""));
        assert!(s.contains("# run = \"npm run test\""));
        assert!(s.contains("# ports = { DB_PORT = 3306, WEB_PORT = 8088 }"));
    }

    #[test]
    fn follows_workspaces_and_lets_saturn_toml_override_add_and_hide() {
        let root_pkg =
            serde_json::json!({ "scripts": { "test": "vitest run", "build": "tsc -b" } })
                .to_string();
        let api_pkg = serde_json::json!({ "scripts": { "test": "vitest", "test:e2e": "playwright test", "lint": "eslint ." } }).to_string();
        let (_d, dir) = temp_repo(&[
            ("pnpm-lock.yaml", ""),
            ("pnpm-workspace.yaml", "packages:\n  - 'packages/*'\n"),
            ("package.json", &root_pkg),
            ("packages/api/package.json", &api_pkg),
            (
                "saturn.toml",
                "hide = [\"api/lint\"]\n[tests.smoke]\nrun = \"pytest -k smoke\"\ndir = \"py\"\n[commands]\nbuild = \"make all\"\n",
            ),
        ]);
        let c = load_repo_config(&dir);
        assert_eq!(c.setup, vec!["pnpm install --frozen-lockfile"]);
        assert_eq!(
            c.tests.iter().map(|t| t.name.as_str()).collect::<Vec<_>>(),
            vec!["test", "api/test", "api/test:e2e", "smoke"]
        );
        assert_eq!(
            c.tests[0].reporter.as_ref().map(|r| r.args.clone()),
            Some(vec![
                "--".into(),
                "--reporter=default".into(),
                "--reporter=junit".into(),
                "--outputFile.junit={report}".into()
            ])
        );
        assert_eq!(c.tests[3].dir.as_deref(), Some("py"));
        assert_eq!(c.tests[3].source, ConfigSource::SaturnToml);
        assert_eq!(
            c.tests[3].reporter.as_ref().map(|r| r.args.clone()),
            Some(vec!["--junitxml={report}".to_string()])
        );
        assert_eq!(
            c.commands
                .iter()
                .map(|x| (x.name.as_str(), x.run.as_str()))
                .collect::<Vec<_>>(),
            vec![("build", "make all")]
        );
    }

    #[test]
    fn reads_justfile_makefile_cargo_and_composer() {
        let (_d, dir) = temp_repo(&[
            (
                "justfile",
                "set shell := [\"bash\"]\nx := \"1\"\n@test arg:\n  echo\nfmt:\n  cargo fmt\n",
            ),
            ("tools/Makefile", "CC:=gcc\nall: build\nlint:\n\techo\n"),
            ("tools/Cargo.toml", "[package]\n"),
            ("php/composer.json", r#"{"scripts":{"cs":"phpcs"}}"#),
            ("php/phpunit.xml.dist", ""),
        ]);
        let c = load_repo_config(&dir);
        let cmds: Vec<(&str, &str)> = c
            .commands
            .iter()
            .map(|x| (x.name.as_str(), x.run.as_str()))
            .collect();
        // Like the TS version, the fallbacks are filed by name, and "phpunit" and "cargo test" do not look
        // like test names, so they land in commands.
        assert_eq!(
            cmds,
            vec![
                ("fmt", "just fmt"),
                ("php/cs", "composer run-script cs"),
                ("php/phpunit", "vendor/bin/phpunit"),
                ("tools/all", "make all"),
                ("tools/lint", "make lint"),
                ("tools/cargo test", "cargo test"),
            ]
        );
        let tests: Vec<(&str, &str, ConfigSource)> = c
            .tests
            .iter()
            .map(|x| (x.name.as_str(), x.run.as_str(), x.source))
            .collect();
        assert_eq!(tests, vec![("test", "just test", ConfigSource::Justfile)]);
        assert_eq!(c.commands[2].source, ConfigSource::PhpunitXml);
    }

    #[test]
    fn picks_reporters_only_for_single_runner_calls() {
        assert_eq!(
            reporter_for("vitest run", Some("bun")).map(|r| r.args.len()),
            Some(3)
        );
        assert_eq!(
            reporter_for("pytest -q", Some("npm")).map(|r| r.args),
            Some(vec!["--".into(), "--junitxml={report}".into()])
        );
        assert_eq!(reporter_for("vitest run && echo done", None), None);
        assert!(reporter_for(r#"vitest run -t "a && b""#, None).is_some());
        assert_eq!(reporter_for("jest", None), None);
    }

    #[test]
    fn reads_compose_ports_first_value_wins() {
        assert_eq!(
            compose_ports(
                "${api_port:-3000} ${API_PORT:-4000} ${DB_PORT-5432} ${X_PORT:-9} ${BIG_PORT:-70000}"
            ),
            BTreeMap::from([
                ("api_port".into(), 3000),
                ("API_PORT".into(), 4000),
                ("DB_PORT".into(), 5432)
            ])
        );
    }
}
