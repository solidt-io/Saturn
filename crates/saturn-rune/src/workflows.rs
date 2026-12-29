//! Declarative, bounded workflow scripts. VM values never leave this crate.
//! The daemon grants capabilities and executes the typed plans.

/// Supplied only by an authorized package loader on the owning daemon.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Source {
    pub package: String,
    pub identity: String,
    pub version: String,
    pub file: String,
    pub code: String,
    pub grants: Vec<String>,
}

mod script;
#[cfg(test)]
mod tests;

use anyhow::{Result, bail, ensure};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

/// Keep resource limits independent of which distribution supplies the script.
const MAX_STEPS: usize = 32;
const MAX_CHANGES: usize = 256;
const MAX_WORKFLOWS: usize = 32;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Origin {
    pub package: String,
    /// Host-assigned installation identity. Package display names can be reused.
    pub identity: String,
    pub version: String,
    pub file: String,
    pub line: usize,
}

impl Origin {
    fn diagnostic(&self, detail: impl std::fmt::Display) -> anyhow::Error {
        anyhow::anyhow!(
            "{} {} ({}:{}): {detail}",
            self.package,
            self.version,
            self.file,
            self.line
        )
    }

    fn granted(&self, sources: &[Source], grant: &str) -> bool {
        sources.iter().any(|s| {
            s.identity == self.identity
                && s.package == self.package
                && s.grants.iter().any(|g| g == grant)
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "camelCase")]
pub enum Operation {
    Define {
        label: String,
    },
    Extend,
    Input {
        kind: String,
    },
    Isolate,
    Step {
        id: String,
        action: String,
    },
    InsertBefore {
        anchor: String,
        id: String,
        action: String,
    },
    InsertAfter {
        anchor: String,
        id: String,
        action: String,
    },
    MoveBefore {
        id: String,
        anchor: String,
    },
    MoveAfter {
        id: String,
        anchor: String,
    },
    Requires {
        id: String,
        dependency: String,
    },
    Optional {
        id: String,
    },
    Configure {
        id: String,
        key: String,
        value: String,
    },
    Replace {
        id: String,
        action: String,
    },
    Disable {
        id: String,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Change {
    pub source: Origin,
    #[serde(flatten)]
    pub operation: Operation,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Workflow {
    pub id: String,
    pub label: String,
    pub input: String,
    pub isolated: bool,
    pub steps: Vec<Step>,
    pub changes: Vec<Change>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Step {
    pub id: String,
    pub action: String,
    pub handler_version: u32,
    pub input: String,
    pub output: String,
    pub source: Origin,
    pub options: BTreeMap<String, String>,
    pub requires: Vec<String>,
    pub optional: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Handler<'a> {
    Delegate,
    Review,
    First,
    Selected,
    Suite(&'a str),
    Worker,
}

impl<'a> Handler<'a> {
    fn resolve(action: &'a str) -> Result<Self> {
        match action {
            "agents.delegate" => Ok(Self::Delegate),
            "agents.review" => Ok(Self::Review),
            "workers.enqueue" => Ok(Self::Worker),
            "tests.first" => Ok(Self::First),
            "tests.selected" => Ok(Self::Selected),
            a if a.strip_prefix("checks.").is_some_and(valid_id) => Ok(Self::Suite(&a[7..])),
            _ => bail!("Unknown workflow action {action}"),
        }
    }

    fn signature(&self) -> (&'static str, &'static str) {
        match self {
            Self::Delegate => ("prompt", "change"),
            Self::Review => ("change", "review"),
            Self::First | Self::Selected | Self::Suite(_) => ("checkout", "testReport"),
            Self::Worker => ("prompt", "workerReport"),
        }
    }

    pub fn grant(&self) -> &'static str {
        match self {
            Self::Delegate | Self::Review | Self::Worker => "agents.delegate",
            Self::First | Self::Selected | Self::Suite(_) => "tests.run",
        }
    }

    fn validate_option(&self, key: &str, value: &str) -> Result<()> {
        let valid = match (self, key) {
            (Self::Delegate | Self::Review, "agent" | "model") => plain(value, 256),
            (Self::Delegate | Self::Review | Self::Worker, "instructions") => plain(value, 2048),
            (Self::First | Self::Suite(_) | Self::Selected, "on_failure") => {
                matches!(value, "continue" | "stop")
            }
            (Self::Worker, "machine") => plain(value, 256),
            (Self::Worker, "sameCommit") => matches!(value, "true" | "false"),
            _ => false,
        };
        ensure!(valid, "Unsupported or invalid workflow option {key}");
        Ok(())
    }
}

impl Step {
    pub fn handler(&self) -> Result<Handler<'_>> {
        ensure!(
            self.handler_version == 1,
            "Unsupported workflow handler version"
        );
        let handler = Handler::resolve(&self.action)?;
        ensure!(
            handler.signature() == (&self.input, &self.output),
            "Incompatible input or output for {}",
            self.action
        );
        Ok(handler)
    }
}

fn plain(text: &str, max: usize) -> bool {
    !text.trim().is_empty() && text.len() <= max && !text.contains(char::is_control)
}

fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 96
        && id.as_bytes()[0].is_ascii_alphanumeric()
        && id
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
}

impl Workflow {
    fn index(&self, id: &str) -> Result<usize> {
        self.steps
            .iter()
            .position(|s| s.id == id)
            .ok_or_else(|| anyhow::anyhow!("Missing step {id} in {}", self.id))
    }

    fn apply(&mut self, source: &Source, change: &Change, extending: bool) -> Result<()> {
        use Operation::*;
        let step = |id: &str, action: &str| -> Result<self::Step> {
            ensure!(valid_id(id), "Invalid step ID");
            let handler = Handler::resolve(action)?;
            require(source, handler.grant())?;
            let (input, output) = handler.signature();
            Ok(self::Step {
                id: id.into(),
                action: action.into(),
                handler_version: 1,
                input: input.into(),
                output: output.into(),
                requires: vec![],
                optional: false,
                options: BTreeMap::new(),
                source: change.source.clone(),
            })
        };
        ensure!(self.changes.len() < MAX_CHANGES, "Too many workflow edits");
        match &change.operation {
            Define { .. } | Extend => {}
            Input { kind } => {
                ensure!(
                    !extending && matches!(kind.as_str(), "prompt" | "failure"),
                    "Only a definition can set prompt or failure input"
                );
                self.input = kind.clone();
            }
            Isolate => {
                ensure!(
                    !extending,
                    "Only a definition can require an isolated checkout"
                );
                self.isolated = true;
            }
            op @ (Step { id, action }
            | InsertBefore { id, action, .. }
            | InsertAfter { id, action, .. }) => {
                let position = match op {
                    InsertBefore { anchor, .. } => self.index(anchor)?,
                    InsertAfter { anchor, .. } => self.index(anchor)? + 1,
                    _ => self.steps.len(),
                };
                ensure!(self.steps.len() < MAX_STEPS, "Too many workflow steps");
                ensure!(
                    !self.changes.iter().any(|c| matches!(&c.operation,
                        Step{id: previous,..} | InsertBefore{id: previous,..} | InsertAfter{id: previous,..}
                        if previous == id)) ,
                    "Duplicate step {id}"
                );
                self.steps.insert(position, step(id, action)?);
            }
            op @ (MoveBefore { id, anchor } | MoveAfter { id, anchor }) => {
                ensure!(id != anchor, "Cannot move {id} relative to itself");
                let moving = self.steps.remove(self.index(id)?);
                let position = self.index(anchor)? + usize::from(matches!(op, MoveAfter { .. }));
                self.steps.insert(position, moving);
            }
            Requires { id, dependency } => {
                ensure!(
                    id != dependency && valid_id(dependency),
                    "Invalid dependency {dependency}"
                );
                let index = self.index(id)?;
                let deps = &mut self.steps[index].requires;
                ensure!(
                    !deps.contains(dependency),
                    "Duplicate dependency {dependency}"
                );
                deps.push(dependency.clone());
            }
            Optional { id } => {
                let index = self.index(id)?;
                ensure!(
                    !extending || self.changes.iter().any(|c|
                        c.source.identity == source.identity && matches!(&c.operation,
                            Step{id: declared,..} | InsertBefore{id: declared,..} | InsertAfter{id: declared,..}
                            if declared == id)) ,
                    "An extension cannot make a required step optional"
                );
                self.steps[index].optional = true;
            }
            Disable { id } => {
                let index = self.index(id)?;
                ensure!(
                    self.steps[index].optional,
                    "Cannot disable required step {id}"
                );
                self.steps.remove(index);
            }
            Configure { id, key, value } => {
                let index = self.index(id)?;
                let handler = self.steps[index].handler()?;
                require(source, handler.grant())?;
                handler.validate_option(key, value)?;
                self.steps[index].options.insert(key.clone(), value.clone());
            }
            Replace { id, action } => {
                let index = self.index(id)?;
                let replacement = step(id, action)?;
                let old = &mut self.steps[index];
                ensure!(
                    old.input == replacement.input && old.output == replacement.output,
                    "Incompatible replacement {action} for {}",
                    old.action
                );
                ensure!(
                    !self.changes.iter().any(|c| matches!(&c.operation,
                    Replace{id: previous,..} if previous == id)),
                    "Competing replacements for {id}"
                );
                old.action = replacement.action;
                old.source = replacement.source;
            }
        }
        self.changes.push(change.clone());
        Ok(())
    }

    fn validate(&self) -> Result<()> {
        ensure!(
            !self.steps.is_empty(),
            "{} must have at least one step",
            self.id
        );
        let mut earlier = BTreeSet::new();
        for step in &self.steps {
            if step.handler()? == Handler::Selected && self.input != "failure" {
                return Err(step
                    .source
                    .diagnostic("tests.selected requires a workflow with failure input"));
            }
            for dep in &step.requires {
                if !earlier.contains(dep) {
                    let change = self.changes.iter().rev().find(|c| match &c.operation {
                        Operation::Requires { id, dependency } => {
                            id == &step.id && dependency == dep
                        }
                        Operation::MoveBefore { id, .. }
                        | Operation::MoveAfter { id, .. }
                        | Operation::Disable { id } => id == dep || id == &step.id,
                        _ => false,
                    });
                    let location = change.map(|c| &c.source).unwrap_or(&step.source);
                    return Err(location.diagnostic(format_args!(
                        "Step {} requires {dep} earlier in {}. Check for cycles or disabled steps",
                        step.id, self.id
                    )));
                }
            }
            earlier.insert(step.id.clone());
        }
        Ok(())
    }

    /// The plan is pinned, authorization is live. Recheck before **each** effect.
    /// A disabled package cannot be impersonated by reinstalling the same name.
    pub fn authorize(&self, step: &Step, sources: &[Source]) -> Result<()> {
        let grant = step.handler()?.grant();
        for change in &self.changes {
            let needed = match &change.operation {
                Operation::Define { .. } => "workflows.define",
                Operation::Extend => "workflows.extend",
                Operation::Configure { id, .. } if id == &step.id => grant,
                _ => continue,
            };
            if !change.source.granted(sources, needed) {
                return Err(change
                    .source
                    .diagnostic(format_args!("No current {needed} grant")));
            }
        }
        if !step.source.granted(sources, grant) {
            return Err(step
                .source
                .diagnostic(format_args!("No current {grant} grant")));
        }
        Ok(())
    }
}

fn require(source: &Source, grant: &str) -> Result<()> {
    ensure!(
        source.grants.iter().any(|g| g == grant),
        "Missing {grant} grant"
    );
    Ok(())
}

/// Stages a complete catalog. Source order is the profile's deterministic plugin
/// order. Definitions always resolve before edits, even across package boundaries.
pub fn compose(sources: &[Source]) -> Result<Vec<Workflow>> {
    ensure!(
        sources.len() <= 64 && sources.iter().map(|s| s.code.len()).sum::<usize>() <= 512 * 1024,
        "Workflow sources exceed the profile limit"
    );
    let mut identities = BTreeSet::new();
    let mut packages = BTreeSet::new();
    let mut declarations = Vec::new();
    let mut catalog = BTreeMap::new();
    for source in sources {
        ensure!(
            identities.insert(&source.identity) && packages.insert(&source.package),
            "Duplicate workflow package {}",
            source.package
        );
        ensure!(
            plain(&source.package, 128)
                && plain(&source.identity, 256)
                && plain(&source.version, 128)
                && plain(&source.file, 1024),
            "Invalid workflow package metadata"
        );
        let items = script::evaluate(source).map_err(|e| {
            anyhow::anyhow!(
                "{} {} ({}): {e}",
                source.package,
                source.version,
                source.file
            )
        })?;
        for entry in items {
            ensure!(declarations.len() < 1024, "Too many workflow registrations");
            declarations.push((source, entry));
        }
    }
    for extending in [false, true] {
        for (src, entry) in declarations
            .iter()
            .filter(|(_, e)| e.extending == extending)
        {
            let registration = &entry.change;
            let name = &entry.id;
            let error = |e| registration.source.diagnostic(e);
            match &registration.operation {
                Operation::Define { label } => {
                    require(src, "workflows.define").map_err(error)?;
                    if !valid_id(name) || !plain(label, 128) {
                        return Err(registration
                            .source
                            .diagnostic("Invalid workflow ID or label"));
                    }
                    if catalog.len() >= MAX_WORKFLOWS || catalog.contains_key(name) {
                        return Err(registration
                            .source
                            .diagnostic(format_args!("Duplicate or excess workflow {name}")));
                    }
                    catalog.insert(
                        name.clone(),
                        Workflow {
                            id: name.clone(),
                            label: label.clone(),
                            input: "prompt".into(),
                            isolated: false,
                            steps: vec![],
                            changes: vec![],
                        },
                    );
                }
                Operation::Extend => require(src, "workflows.extend").map_err(error)?,
                _ => {}
            }
            let workflow = catalog.get_mut(name).ok_or_else(|| {
                registration
                    .source
                    .diagnostic(format_args!("Missing workflow {name}"))
            })?;
            workflow
                .apply(src, registration, extending)
                .map_err(error)?;
        }
        for workflow in catalog.values() {
            workflow.validate()?;
        }
    }
    Ok(catalog.into_values().collect())
}
