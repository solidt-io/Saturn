//! Public declarations for Saturn's MCP endpoint. A profile publishes immutable
//! tool bindings. Rune can propose a single next action. Only the daemon may
//! approve, dispatch or audit an action.
mod catalog;
mod schema;
mod script;
#[cfg(test)]
mod tests;

use anyhow::{Context as _, Result, bail, ensure};
use rune::runtime::SyncFunction;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

pub struct Source<'a> {
    pub package: &'a str,
    pub identity: &'a str,
    pub version: &'a str,
    pub checksum: &'a str,
    pub grants: &'a [String],
    pub file: &'a str,
    pub code: &'a str,
}

#[derive(Clone, Debug, Default)]
pub struct Facts {
    pub orchestrator: bool,
    pub agents: Vec<String>,
    pub agent_summary: String,
    pub skills: Vec<String>,
    pub skill_summary: String,
    pub guide: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Binding {
    pub name: String,
    pub provider: String,
    pub description: String,
    pub input_schema: Value,
    pub action: Option<String>,
    pub hooks: Vec<String>,
    pub routes: Vec<String>,
    pub grants: Vec<String>,
    pub revision: String,
    pub replaced: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Resource {
    pub uri: String,
    pub name: String,
    pub mime_type: String,
    pub provider: String,
    pub text: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Prompt {
    pub name: String,
    pub description: String,
    pub provider: String,
    pub template: String,
    pub arguments: Vec<String>,
}

#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
pub struct ProfileInfo {
    pub id: String,
    pub label: String,
}

#[derive(Clone, Debug, Default, Serialize, PartialEq, Eq)]
pub struct Selection {
    pub tools: Vec<Binding>,
    pub resources: Vec<Resource>,
    pub prompts: Vec<Prompt>,
    pub instructions: String,
    #[serde(skip)]
    instruction_parts: Vec<String>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Decision {
    Next(Value),
    Approve(Value),
    Route(String, Value),
    Call(String, Value),
    Reply(Value),
    Reject(String),
}

struct Tool {
    name: String,
    description: String,
    schema: Value,
    target: Target,
    formatter: Option<SyncFunction>,
}
enum Target {
    Action(String),
    Callback(SyncFunction),
}
struct Hook {
    after: bool,
    callback: SyncFunction,
}

struct Package {
    activation: u64,
    priority: i64,
    identity: String,
    version: String,
    checksum: String,
    grants: Vec<String>,
    tools: Vec<Tool>,
    hooks: BTreeMap<String, Hook>,
    instructions: Vec<String>,
    resources: Vec<Resource>,
    prompts: Vec<Prompt>,
}

impl Package {
    fn granted(&self, grant: &str) -> bool {
        self.grants.iter().any(|g| g == grant)
    }
}

struct Profile {
    label: String,
    base: String,
    operations: Vec<Operation>,
}

enum Operation {
    Include(String),
    Publish(String, String),
    Hide(String),
    Rename(String, String),
    Describe(String, String),
    Replace(String, String),
    Wrap(String, String),
    Route(String, String),
    Instructions(String),
    ClearInstructions,
}

#[derive(Default)]
pub struct Registry {
    order: Vec<String>,
    packages: BTreeMap<String, Package>,
    declarations: BTreeMap<String, Profile>,
    profiles: BTreeMap<String, Selection>,
}

fn valid(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 96
        && name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
}

fn provider_parts(reference: &str) -> Result<(&str, &str)> {
    let (pkg, id) = reference.split_once('/').context("Expected package/name")?;
    ensure!(
        crate::package::id(pkg) && valid(id),
        "Invalid MCP provider {reference}"
    );
    Ok((pkg, id))
}

/// Public privileged actions. The handler name never authorizes its caller.
/// A private package command executes through that package's own command host.
pub fn permission(action: &str) -> Result<&'static str> {
    Ok(match action {
        "agents.delegate" | "workers.enqueue" | "workers.start" => "agents.delegate",
        "agents.wait" | "agents.status" | "workers.list" | "workers.pending" | "workers.jobs"
        | "workers.result" => "sessions.read",
        "agents.send" | "agents.stop" | "agents.switch" | "workers.send" => "agents.control",
        "browser.open" => "browser.open",
        "usage.plans" => "usage.read",
        "design.history" | "design.read" | "design.save" | "design.propose" => "design.manage",
        "documents.markdown.list" | "documents.markdown.get" => "documents.read",
        "documents.markdown.create" | "documents.markdown.update" | "documents.markdown.review" => {
            "documents.write"
        }
        "wiki.skill" => "wiki.read",
        "orchestrator.overview"
        | "orchestrator.read"
        | "orchestrator.start"
        | "orchestrator.send"
        | "orchestrator.stop"
        | "orchestrator.approve"
        | "orchestrator.answer"
        | "orchestrator.confirm" => "orchestrator.control",
        "workflows.run" => "workflows.run",
        "workflows.status" | "sessions.changes" => "sessions.read",
        a if a.strip_prefix("command:").is_some_and(crate::package::id) => "commands.publish",
        _ => bail!("Unknown MCP action {action}"),
    })
}

impl Registry {
    pub fn compile(sources: &[Source<'_>]) -> Result<Self> {
        ensure!(
            sources.len() <= 96
                && sources.iter().map(|s| s.code.len()).sum::<usize>() <= 1024 * 1024,
            "MCP modules exceed the profile limit"
        );
        let mut registry = Self::default();
        for src in sources {
            ensure!(
                crate::package::id(src.package)
                    && !src.identity.is_empty()
                    && !registry.packages.contains_key(src.package),
                "Duplicate or invalid MCP package {}",
                src.package
            );
            let (pkg, profiles) = script::compile(src).map_err(|e| {
                anyhow::anyhow!("{} {} ({}): {e}", src.package, src.version, src.file)
            })?;
            registry.order.push(src.package.into());
            registry.packages.insert(src.package.into(), pkg);
            registry.declarations.extend(profiles);
        }
        registry
            .order
            .sort_by_key(|pkg| std::cmp::Reverse(registry.packages[pkg].priority));
        registry.compose()?;
        Ok(registry)
    }

    fn package(&self, id: &str) -> Result<&Package> {
        self.packages
            .get(id)
            .with_context(|| format!("Missing or disabled MCP package {id}"))
    }

    fn tool(&self, id: &str) -> Result<(&Package, &Tool)> {
        let (package, name) = provider_parts(id)?;
        let pkg = self.package(package)?;
        let tool = pkg
            .tools
            .iter()
            .find(|t| t.name == name)
            .with_context(|| format!("Unknown MCP provider {id}"))?;
        Ok((pkg, tool))
    }

    fn hook(&self, id: &str) -> Result<(&Package, &Hook)> {
        let (package, name) = provider_parts(id)?;
        let pkg = self.package(package)?;
        Ok((
            pkg,
            pkg.hooks
                .get(name)
                .with_context(|| format!("Unknown MCP hook {id}"))?,
        ))
    }

    pub fn grants(&self, id: &str) -> Result<&[String]> {
        Ok(&self.package(provider_parts(id)?.0)?.grants)
    }

    /// Preserve activation across edits. A disabled or removed installation
    /// starts with a new token even when its bytes are later restored.
    pub fn inherit(&mut self, previous: &Self, revision: u64) {
        for (id, pkg) in &mut self.packages {
            pkg.activation = previous
                .packages
                .get(id)
                .filter(|old| old.identity == pkg.identity)
                .map_or(revision, |old| old.activation);
        }
    }

    pub fn activation(&self, id: &str) -> Result<(&str, u64)> {
        let package = self.package(provider_parts(id)?.0)?;
        Ok((&package.identity, package.activation))
    }

    pub fn identity(&self, id: &str) -> Result<&str> {
        Ok(&self.package(provider_parts(id)?.0)?.identity)
    }

    pub fn authorize(&self, id: &str, action: &str) -> Result<()> {
        let grant = permission(action)?;
        ensure!(
            self.grants(id)?.iter().any(|s| s == grant),
            "{id} requires {grant}"
        );
        if grant == "documents.write" {
            ensure!(
                self.grants(id)?.iter().any(|g| g == "documents.read"),
                "{id} requires documents.read"
            );
        }
        Ok(())
    }

    pub fn commands(&self) -> impl Iterator<Item = (&str, &str)> + '_ {
        self.packages.iter().flat_map(|(id, p)| {
            p.tools.iter().filter_map(move |tool| match &tool.target {
                Target::Action(action) => action
                    .strip_prefix("command:")
                    .map(|name| (id.as_str(), name)),
                _ => None,
            })
        })
    }

    pub fn profile_ids(&self) -> impl Iterator<Item = ProfileInfo> + '_ {
        [
            ProfileInfo {
                id: "standard".into(),
                label: "Standard".into(),
            },
            ProfileInfo {
                id: "empty".into(),
                label: "Empty".into(),
            },
        ]
        .into_iter()
        .chain(self.declarations.iter().map(|(id, profile)| ProfileInfo {
            id: id.clone(),
            label: profile.label.clone(),
        }))
    }

    pub fn has_profile(&self, id: &str) -> bool {
        self.profiles.contains_key(id) || matches!(id, "standard" | "empty")
    }

    pub fn call(&self, provider: &str, ctx: Value) -> Result<Decision> {
        let (_, tool) = self.tool(provider)?;
        let result = match &tool.target {
            Target::Action(action) => Decision::Call(action.clone(), ctx["arguments"].clone()),
            Target::Callback(f) => script::invoke(f, ctx)?,
        };
        ensure!(
            !matches!(result, Decision::Next(_) | Decision::Approve(_)),
            "A tool must return a result, rejection or named action"
        );
        Ok(result)
    }

    pub fn formats(&self, provider: &str) -> Result<bool> {
        Ok(self.tool(provider)?.1.formatter.is_some())
    }

    /// A publisher may format the response to its own tool before external
    /// result filters run. This callback cannot dispatch additional effects.
    pub fn format(&self, provider: &str, ctx: Value) -> Result<Value> {
        let callback = self
            .tool(provider)?
            .1
            .formatter
            .as_ref()
            .context("Missing result formatter")?;
        match script::invoke(callback, ctx)? {
            Decision::Reply(value) => Ok(value),
            Decision::Reject(reason) => {
                bail!("MCP formatter {provider} rejected its result. {reason}")
            }
            _ => bail!("Invalid MCP result formatter {provider}"),
        }
    }

    pub fn hook_is_after(&self, provider: &str) -> Result<bool> {
        Ok(self.hook(provider)?.1.after)
    }

    pub fn intercept(&self, provider: &str, ctx: Value) -> Result<Decision> {
        let (_, hook) = self.hook(provider)?;
        let result = script::invoke(&hook.callback, ctx)?;
        let allowed = if hook.after {
            matches!(result, Decision::Reply(_) | Decision::Reject(_))
        } else {
            matches!(
                result,
                Decision::Next(_)
                    | Decision::Approve(_)
                    | Decision::Route(_, _)
                    | Decision::Reject(_)
            )
        };
        ensure!(allowed, "Invalid result from MCP hook {provider}");
        Ok(result)
    }
}
