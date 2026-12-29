use super::*;
use serde_json::json;
use sha2::{Digest, Sha256};

fn push_instructions(s: &mut Selection, text: &str) {
    if !s.instructions.is_empty() {
        s.instructions.push_str("\n\n");
    }
    s.instructions.push_str(text);
    s.instruction_parts.push(text.to_string());
}

/// Values from the user's wiki and application settings are plain data.
/// Expand once so their contents cannot introduce more placeholders.
fn expand(template: &str, values: &[(&str, &str)], limit: usize) -> Result<String> {
    let mut result = String::new();
    let mut rest = template;
    while let Some((before, after)) = rest.split_once('@') {
        result.push_str(before);
        if let Some((token, value)) = values.iter().find(|(token, _)| after.starts_with(token)) {
            ensure!(
                result.len() + value.len() <= limit,
                "MCP metadata expansion exceeds the limit"
            );
            result.push_str(value);
            rest = &after[token.len()..];
        } else {
            result.push('@');
            rest = after;
        }
    }
    ensure!(
        result.len() + rest.len() <= limit,
        "MCP metadata expansion exceeds the limit"
    );
    result.push_str(rest);
    Ok(result)
}

fn unique(s: &Selection, name: &str) -> Result<()> {
    ensure!(
        valid(name) && !s.tools.iter().any(|t| t.name == name),
        "Duplicate or invalid MCP tool {name}"
    );
    Ok(())
}

fn tool<'a>(s: &'a mut Selection, name: &str) -> Result<&'a mut Binding> {
    s.tools
        .iter_mut()
        .find(|t| t.name == name)
        .with_context(|| format!("Unknown MCP tool {name}"))
}

fn validate_routes(
    tools: &[Binding],
    current: &Binding,
    path: &mut BTreeSet<String>,
) -> Result<()> {
    ensure!(
        path.len() < 5 && path.insert(current.name.clone()),
        "Cycle or excess depth routing {}",
        current.name
    );
    for dest in &current.routes {
        let target = tools
            .iter()
            .find(|t| &t.name == dest)
            .with_context(|| format!("Hidden MCP route {dest}"))?;
        validate_routes(tools, target, path)?;
    }
    path.remove(&current.name);
    Ok(())
}

fn fit(s: &Selection) -> Result<()> {
    ensure!(
        s.tools.len() <= 256
            && s.resources.len() <= 128
            && s.prompts.len() <= 128
            && s.instructions.len() <= 65536
            && serde_json::to_vec(s)?.len() <= 2 * 1024 * 1024,
        "MCP catalog exceeds the profile limit"
    );
    Ok(())
}

impl Registry {
    fn binding(&self, id: &str, name: &str) -> Result<Binding> {
        let (pkg, t) = self.tool(id)?;
        Ok(Binding {
            name: name.into(),
            provider: id.into(),
            description: t.description.clone(),
            input_schema: t.schema.clone(),
            action: match &t.target {
                Target::Action(action) => Some(action.clone()),
                Target::Callback(_) => None,
            },
            hooks: vec![],
            routes: vec![],
            grants: pkg.grants.clone(),
            revision: String::new(),
            replaced: false,
        })
    }

    fn include(&self, s: &mut Selection, id: &str) -> Result<()> {
        let package = self.package(id)?;
        for t in &package.tools {
            unique(s, &t.name)?;
            s.tools
                .push(self.binding(&format!("{id}/{}", t.name), &t.name)?);
        }
        for item in &package.resources {
            ensure!(
                !s.resources.iter().any(|r| r.uri == item.uri),
                "Duplicate MCP resource {}",
                item.uri
            );
            s.resources.push(item.clone());
        }
        for item in &package.prompts {
            ensure!(
                !s.prompts.iter().any(|r| r.name == item.name),
                "Duplicate MCP prompt {}",
                item.name
            );
            s.prompts.push(item.clone());
        }
        for text in &package.instructions {
            push_instructions(s, text);
        }
        fit(s)
    }

    fn resolve(&mut self, id: &str, path: &mut BTreeSet<String>) -> Result<()> {
        ensure!(
            path.len() < 8 && path.insert(id.to_string()),
            "MCP profile cycle or depth exceeded at {id}"
        );
        let mut selection = Selection::default();
        if id == "standard" {
            for pkg in &self.order {
                if self.packages[pkg].granted("mcp.standard") {
                    self.include(&mut selection, pkg)?;
                }
            }
        } else if id != "empty" {
            let base = self
                .declarations
                .get(id)
                .with_context(|| format!("Missing MCP profile {id}"))?
                .base
                .clone();
            if !self.profiles.contains_key(&base) {
                self.resolve(&base, path)?;
            }
            selection = self.profiles[&base].clone();
            for op in &self.declarations[id].operations {
                use Operation::*;
                match op {
                    Include(pkg) => self.include(&mut selection, pkg)?,
                    Publish(provider, name) => {
                        unique(&selection, name)?;
                        selection.tools.push(self.binding(provider, name)?);
                    }
                    Hide(name) => {
                        tool(&mut selection, name)?;
                        selection.tools.retain(|t| &t.name != name);
                    }
                    Rename(name, new) => {
                        unique(&selection, new)?;
                        tool(&mut selection, name)?.name = new.clone();
                        for t in &mut selection.tools {
                            for target in &mut t.routes {
                                if target == name {
                                    target.clone_from(new);
                                }
                            }
                        }
                    }
                    Describe(name, description) => {
                        ensure!(
                            !description.trim().is_empty() && description.len() <= 4096,
                            "Invalid MCP description"
                        );
                        tool(&mut selection, name)?.description = description.clone();
                    }
                    Replace(name, provider) => {
                        let current = tool(&mut selection, name)?;
                        ensure!(
                            !current.replaced && current.provider != *provider,
                            "Competing replacements for {name}"
                        );
                        let mut replacement = self.binding(provider, name)?;
                        replacement.hooks = std::mem::take(&mut current.hooks);
                        replacement.routes = std::mem::take(&mut current.routes);
                        replacement.replaced = true;
                        *current = replacement;
                    }
                    Wrap(name, hook) => {
                        self.hook(hook)?;
                        let current = tool(&mut selection, name)?;
                        ensure!(
                            !current.hooks.contains(hook) && current.hooks.len() < 8,
                            "Duplicate or excess hook {hook}"
                        );
                        current.hooks.push(hook.clone());
                    }
                    Route(name, dest) => {
                        let current = tool(&mut selection, name)?;
                        ensure!(
                            !current.routes.contains(dest) && current.routes.len() < 8,
                            "Duplicate or excess route {dest}"
                        );
                        current.routes.push(dest.clone());
                    }
                    Instructions(text) => push_instructions(&mut selection, text),
                    ClearInstructions => {
                        selection.instructions.clear();
                        selection.instruction_parts.clear();
                    }
                }
                ensure!(selection.tools.len() <= 256, "Too many MCP tools");
            }
        }
        for item in &selection.tools {
            validate_routes(&selection.tools, item, &mut BTreeSet::new())?;
        }
        fit(&selection)?;
        self.profiles.insert(id.to_owned(), selection);
        path.remove(id);
        Ok(())
    }

    pub(super) fn compose(&mut self) -> Result<()> {
        ensure!(self.declarations.len() <= 64, "Too many MCP profiles");
        self.resolve("empty", &mut BTreeSet::new())?;
        self.resolve("standard", &mut BTreeSet::new())?;
        for id in self.declarations.keys().cloned().collect::<Vec<_>>() {
            if !self.profiles.contains_key(&id) {
                self.resolve(&id, &mut BTreeSet::new())
                    .map_err(|e| anyhow::anyhow!("Profile {id}: {e}"))?;
            }
        }
        Ok(())
    }

    pub fn needs_guide(&self, id: &str) -> bool {
        self.profiles.get(id).is_some_and(|p| {
            p.instructions.contains("@wiki-guide")
                || p.instructions.contains("@wiki-skills")
                || p.tools.iter().any(|t| {
                    t.action.as_deref() == Some("wiki.skill")
                        || t.description.contains("@skills")
                        || t.input_schema["properties"]
                            .as_object()
                            .is_some_and(|p| p.values().any(|v| v["enum"] == json!(["@skills"])))
                })
        })
    }

    pub fn select(&self, id: &str, facts: &Facts) -> Result<Selection> {
        if self.profiles.is_empty() && matches!(id, "standard" | "empty") {
            return Ok(Selection::default());
        }
        let mut out = self
            .profiles
            .get(id)
            .with_context(|| format!("MCP profile {id} is disabled"))?
            .clone();
        out.tools.retain(|b| match b.action.as_deref() {
            Some(action) if action.starts_with("orchestrator.") => facts.orchestrator,
            Some("wiki.skill") => !facts.skills.is_empty(),
            _ => true,
        });
        let published: BTreeSet<_> = out.tools.iter().map(|t| t.name.clone()).collect();
        let mut budget = 2 * 1024 * 1024_usize;
        let agent_bytes = serde_json::to_vec(&facts.agents)?.len();
        let skill_bytes = serde_json::to_vec(&facts.skills)?.len();
        for entry in &mut out.tools {
            entry.routes.retain(|k| published.contains(k));
            entry.description = expand(
                &entry.description,
                &[
                    ("agents", &facts.agent_summary),
                    ("skills", &facts.skill_summary),
                ],
                32 * 1024,
            )?;
            budget = budget
                .checked_sub(entry.description.len())
                .context("Excessive MCP description expansion")?;
            if let Some(map) = entry.input_schema["properties"].as_object_mut() {
                for schema in map.values_mut() {
                    if schema["enum"] == json!(["@agents"]) {
                        budget = budget
                            .checked_sub(agent_bytes)
                            .context("Excessive agent schema expansion")?;
                        schema["enum"] = json!(facts.agents);
                    }
                    if schema["enum"] == json!(["@skills"]) {
                        budget = budget
                            .checked_sub(skill_bytes)
                            .context("Excessive skill schema expansion")?;
                        schema["enum"] = json!(facts.skills);
                    }
                }
            }
            let mut hash = Sha256::new();
            entry.revision.clear();
            hash.update(serde_json::to_vec(&entry)?);
            if id.contains('/') {
                hash.update(serde_json::to_vec(&self.activation(id)?)?);
            }
            for reference in std::iter::once(&entry.provider).chain(&entry.hooks) {
                let package = self.package(provider_parts(reference)?.0)?;
                hash.update(serde_json::to_vec(&(
                    &package.identity,
                    package.activation,
                    &package.version,
                    &package.checksum,
                ))?);
            }
            entry.revision = format!("{:x}", hash.finalize());
        }
        out.instructions.clear();
        for part in std::mem::take(&mut out.instruction_parts) {
            if (part.contains("@wiki-guide") && facts.guide.is_empty())
                || (part.contains("@wiki-skills") && facts.skill_summary.is_empty())
            {
                continue;
            }
            if !out.instructions.is_empty() {
                out.instructions.push_str("\n\n")
            }
            let expanded = expand(
                &part,
                &[
                    ("wiki-guide", &facts.guide),
                    ("wiki-skills", &facts.skill_summary),
                ],
                65536usize.saturating_sub(out.instructions.len()),
            )?;
            out.instructions.push_str(&expanded);
        }
        fit(&out)?;
        Ok(out)
    }
}

impl Binding {
    pub fn validate(&self, args: &Value) -> Result<()> {
        ensure!(
            serde_json::to_vec(args)?.len() <= 256 * 1024,
            "MCP arguments exceed 256 KiB"
        );
        super::schema::validate(&self.input_schema, args)
    }
}

pub(super) fn arguments(template: &str) -> Result<Vec<String>> {
    let mut args = Vec::new();
    let mut tail = template;
    while let Some((_, after)) = tail.split_once("{{") {
        let (name, rest) = after
            .split_once("}}")
            .context("Unclosed MCP prompt placeholder")?;
        ensure!(valid(name), "Invalid prompt placeholder");
        if !args.iter().any(|v| v == name) {
            args.push(name.into());
        }
        tail = rest;
    }
    ensure!(args.len() <= 32, "Too many prompt arguments");
    Ok(args)
}

impl Prompt {
    pub fn render(&self, args: &Value) -> Result<String> {
        let map = args.as_object().context("Expected prompt arguments")?;
        ensure!(
            map.keys().all(|k| self.arguments.contains(k)),
            "Unknown prompt argument"
        );
        let mut result = String::new();
        let mut tail = self.template.as_str();
        while let Some((text, after)) = tail.split_once("{{") {
            let (name, rest) = after
                .split_once("}}")
                .context("Unclosed prompt placeholder")?;
            let value = args[name]
                .as_str()
                .with_context(|| format!("Missing prompt argument {name}"))?;
            ensure!(
                result.len() + text.len() + value.len() <= 128 * 1024,
                "Prompt too long"
            );
            result.push_str(text);
            result.push_str(value);
            tail = rest;
        }
        result.push_str(tail);
        Ok(result)
    }
}
