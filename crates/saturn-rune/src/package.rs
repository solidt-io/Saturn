//! Public package format shared by the desktop and the owning daemon.
//! Parsing a manifest, inspecting a release and granting its capabilities are
//! distinct operations. A manifest can declare a request, never authorize one.
mod lock;
mod source;
pub use lock::FileLock;
use anyhow::{Context, Result, ensure};
use semver::{Version, VersionReq};
use serde::{Deserialize, Serialize};
pub use source::{Directory, Release, Snapshot, digest, entries};
use std::collections::{BTreeMap, BTreeSet};

pub const API: u32 = 1;
pub const MAX_PACKAGES: usize = 96;
pub const MAX_FILE: usize = 64 * 1024;
pub const MAX_PACKAGE: usize = 512 * 1024;
pub const PERMISSIONS: &[&str] = &[
    "storage.sqlite",
    "workflows.define",
    "workflows.extend",
    "agents.delegate",
    "tests.run",
    "sessions.read",
    "commands.publish",
    "mcp.publish",
    "mcp.standard",
    "agents.control",
    "orchestrator.control",
    "mcp.intercept",
    "mcp.instructions",
    "documents.read",
    "documents.write",
    "issues.read",
    "issues.write",
    "forge.read",
    "forge.write",
    "services.read",
    "services.manage",
    "browser.open",
    "wiki.read",
    "wiki.write",
    "bots.manage",
    "skills.manage",
    "design.manage",
    "ui.views",
    "usage.read",
    "ui.replace",
    "editor.read",
    "editor.write",
    "editor.query",
    "workflows.run",
    "providers.launch",
    "providers.mcp",
];

pub fn id(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 80
        && value.as_bytes()[0].is_ascii_alphanumeric()
        && value
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"._-".contains(&b))
        && !value.contains("..")
}

fn file_name(value: &str, suffix: &str) -> bool {
    !value.is_empty()
        && value.len() <= 200
        && value.ends_with(suffix)
        && value.split('/').count() <= 4
        && value.split('/').all(id)
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Entry {
    pub workflows: Option<String>,
    pub actions: Option<String>,
    pub mcp: Option<String>,
    pub ui: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub editor: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
}

impl Entry {
    pub fn all(&self) -> impl Iterator<Item = &str> {
        [&self.workflows, &self.actions, &self.mcp, &self.ui, &self.editor, &self.provider]
            .into_iter()
            .filter_map(|v| v.as_deref())
    }
    pub fn daemon(&self) -> bool {
        self.workflows.is_some() || self.actions.is_some() || self.mcp.is_some() || self.provider.is_some()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Scope {
    Workspace,
    Machine,
    Device,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Database {
    pub name: String,
    pub scope: Scope,
    pub migrations: Vec<String>,
    #[serde(default)]
    pub formats: Vec<Portable>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Portable {
    pub name: String,
    pub version: u32,
    /// Host executes a SELECT against this one managed database.
    pub export: Option<String>,
    pub table: Option<String>,
    #[serde(default)]
    pub fields: BTreeMap<String, String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    pub api: u32,
    #[serde(default)]
    pub api_max: Option<u32>,
    pub id: String,
    pub version: String,
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub renderers: Vec<String>,
    #[serde(default)]
    pub views: Vec<String>,
    #[serde(default)]
    pub fallback: BTreeMap<String, String>,
    #[serde(default)]
    pub dependencies: BTreeMap<String, String>,
    #[serde(default)]
    pub grants: Vec<String>,
    #[serde(default)]
    pub entry: Entry,
    #[serde(default,skip_serializing_if = "Option::is_none")]
    pub provider: Option<crate::provider::Spec>,
    #[serde(default)]
    pub databases: Vec<Database>,
    /// Public method name to an installed provider action.
    #[serde(default)]
    pub aliases: BTreeMap<String, String>,
    #[serde(default)]
    pub replaces: Vec<String>,
}

impl Manifest {
    pub fn parse(directory: &str, text: &str) -> Result<Self> {
        ensure!(text.len() <= MAX_FILE, "plugin.toml exceeds 64 KiB");
        let m: Self =
            toml::from_str(text).map_err(|e| anyhow::anyhow!("plugin.toml: {}", e.message()))?;
        ensure!(
            m.api > 0 && (m.api..=m.api_max.unwrap_or(m.api)).contains(&API),
            "plugin.toml requires an incompatible API version"
        );
        ensure!(
            id(directory) && m.id == directory,
            "Package ID must match its directory"
        );
        ensure!(
            !m.name.trim().is_empty()
                && m.name.len() <= 128
                && !m.name.contains(char::is_control)
                && m.description.len() <= 1024,
            "Invalid package name or description"
        );
        Version::parse(&m.version).context("Expected a semantic version")?;
        ensure!(
            m.grants.len() <= PERMISSIONS.len()
                && m.grants.iter().collect::<BTreeSet<_>>().len() == m.grants.len(),
            "Duplicate permissions"
        );
        for grant in &m.grants {
            ensure!(
                PERMISSIONS.contains(&grant.as_str()),
                "Unknown permission {grant}"
            );
        }
        ensure!(
            m.views.is_empty() || m.can("ui.views") && m.views.iter().all(|item| id(item)),
            "Registering a view requires ui.views and valid names"
        );
        for (dep, req) in &m.dependencies {
            ensure!(id(dep) && *dep != m.id, "Invalid dependency {dep}");
            VersionReq::parse(req)
                .with_context(|| format!("Invalid dependency version for {dep}"))?;
        }
        for (kind, names) in [
            ("view", &m.views),
            ("replacement", &m.replaces),
            ("renderer", &m.renderers),
        ] {
            ensure!(
                names.iter().all(|name| id(name))
                    && names.iter().collect::<BTreeSet<_>>().len() == names.len(),
                "Invalid or duplicate {kind}"
            );
        }
        ensure!(!m.replaces.contains(&m.id), "A package cannot replace itself");
        crate::ui::validate_fallbacks(&m)?;
        ensure!(
            m.entry.all().all(|file| file_name(file, ".rn")),
            "Expected relative .rn entry points"
        );
        ensure!(
            m.entry.all().next().is_some() || !m.aliases.is_empty() || !m.views.is_empty(),
            "Package has no entry point"
        );
        ensure!(m.entry.provider.is_some() == m.provider.is_some() && m.provider.is_some() == m.can("providers.launch"),"An agent provider requires [provider], entry.provider and providers.launch");
        ensure!(!m.can("providers.mcp") || m.provider.is_some(), "providers.mcp requires an agent provider");
        if let Some(spec) = &m.provider {
            spec.validate()?;
            ensure!(spec.has("mcp") == m.can("providers.mcp"),"The mcp capability requires providers.mcp");
        }
        ensure!(
            m.entry.workflows.is_none() || m.can("workflows.define") || m.can("workflows.extend"),
            "Workflow entry requires a workflow permission"
        );
        ensure!(
            m.entry.mcp.is_none()
                || m.can("mcp.publish")
                || m.can("mcp.intercept")
                || m.can("mcp.instructions"),
            "MCP entry requires an MCP permission"
        );
        ensure!(
            m.entry.ui.is_none() || m.can("ui.views") || m.can("ui.replace"),
            "A UI entry requires ui.views or ui.replace"
        );
        ensure!(
            m.entry.editor.is_none() || m.can("editor.read"),
            "Editor entry requires editor.read"
        );
        ensure!(
            m.entry.actions.is_none() || m.can("commands.publish"),
            "Action entry requires commands.publish"
        );
        ensure!(
            m.databases.is_empty() || m.can("storage.sqlite"),
            "Databases require storage.sqlite"
        );
        ensure!(
            m.databases.len() <= 8,
            "At most eight logical databases per package"
        );
        let mut names = BTreeSet::new();
        for db in &m.databases {
            ensure!(
                id(&db.name) && names.insert(&db.name),
                "Invalid or duplicate database name"
            );
            ensure!(
                !db.migrations.is_empty()
                    && db.migrations.len() <= 64
                    && db.migrations.iter().all(|file| file_name(file, ".sql"))
                    && db.migrations.iter().collect::<BTreeSet<_>>().len() == db.migrations.len(),
                "Expected ordered, unique .sql migrations"
            );
            ensure!(db.formats.len() <= 16, "Too many portable record types");
            let mut formats = BTreeSet::new();
            for fmt in &db.formats {
                ensure!(
                    id(&fmt.name) && fmt.version > 0 && formats.insert((&fmt.name, fmt.version)),
                    "Invalid or duplicate portable record type"
                );
                ensure!(
                    fmt.export.is_some() || fmt.table.is_some(),
                    "Specify an export or import"
                );
                ensure!(
                    fmt.table.is_some() == !fmt.fields.is_empty() && fmt.fields.len() <= 128,
                    "An import requires a table and a field mapping"
                );
                if let Some(sql) = &fmt.export {
                    ensure!(
                        !sql.trim().is_empty() && sql.len() <= 8192,
                        "Invalid export query"
                    );
                }
            }
        }
        Ok(m)
    }
    pub fn supports_renderer(&self, renderer: &str) -> bool {
        self.renderers.is_empty() || self.renderers.iter().any(|name| name == renderer)
    }

    pub fn can(&self, permission: &str) -> bool {
        self.grants.iter().any(|g| g == permission)
    }

    pub fn files(&self) -> impl Iterator<Item = &str> {
        self.entry.all().chain(
            self.databases
                .iter()
                .flat_map(|d| d.migrations.iter().map(String::as_str)),
        )
    }
}

#[derive(Debug,Default)]
pub struct Resolution {
    pub active:Vec<String>,
    pub replaced:BTreeMap<String,String>,
}

/// Disabling a replacement restores the requested installation. Sources and
/// grants of suppressed packages are retained but no hooks or commands run.
pub fn resolve<'a>(manifests:impl IntoIterator<Item=&'a Manifest>)->Result<Resolution>{
    let manifests:Vec<_>=manifests.into_iter().collect();
    let mut replaced=BTreeMap::new();
    for manifest in &manifests {
        for target in &manifest.replaces{
            ensure!(replaced.insert(target.clone(),manifest.id.clone()).is_none(),"Conflicting providers replacing {target}");
        }
    }
    // A view lists where a package contributes. Two panels can share a
    // surface. Actual slot, command, tool and method collisions are checked
    // by the respective registries when that renderer is activated.
    for m in &manifests{
        ensure!(!replaced.contains_key(&m.id) || m.replaces.is_empty(),"Chained replacements are ambiguous");
    }
    let active=order(manifests.into_iter().filter(|m|!replaced.contains_key(&m.id)))?;
    Ok(Resolution{active,replaced})
}

/// A reproducible order, checked before setup. A package can depend on an
/// interface exposed by an earlier release, never on a directory's iteration order.
pub fn order<'a>(manifests: impl IntoIterator<Item = &'a Manifest>) -> Result<Vec<String>> {
    let mut pending = BTreeMap::new();
    for manifest in manifests {
        ensure!(
            pending.insert(manifest.id.clone(), manifest).is_none(),
            "Duplicate provider {}",
            manifest.id
        );
    }
    for m in pending.values() {
        for (id, req) in &m.dependencies {
            let Some(provider) = pending.get(id) else {
                anyhow::bail!("{} requires {id} {req}", m.id)
            };
            ensure!(
                VersionReq::parse(req)?.matches(&Version::parse(&provider.version)?),
                "{} requires {id} {req}, found {}",
                m.id,
                provider.version
            );
        }
    }
    let mut sorted = Vec::new();
    while !pending.is_empty() {
        let Some(next) = pending
            .values()
            .find(|m| m.dependencies.keys().all(|k| !pending.contains_key(k)))
        else {
            anyhow::bail!(
                "Dependency cycle involving {}",
                pending.keys().cloned().collect::<Vec<_>>().join(", ")
            );
        };
        let key = next.id.clone();
        pending.remove(&key);
        sorted.push(key);
    }
    Ok(sorted)
}
