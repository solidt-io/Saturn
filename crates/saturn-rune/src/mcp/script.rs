use super::*;
use crate::actions::Data;
use rune::{
    Any, Context, Diagnostics, Module, Sources, Vm,
    runtime::{Function, budget},
    termcolor::Buffer,
};
use serde_json::json;
use std::sync::{Arc, Mutex, Weak};

enum Registration {
    Priority(i64),
    Tool(String, String, Value, Result<Target>),
    Format(String, Option<SyncFunction>),
    Hook(String, bool, Option<SyncFunction>),
    Instructions(String),
    Resource(String, String, String, String),
    Prompt(String, String, String),
    Profile(String, String, String),
    Edit(String, Operation),
}

#[derive(Default)]
struct Staging {
    items: Vec<Registration>,
    bytes: usize,
}
type BufferRef = Arc<Mutex<Staging>>;
type StageRef = Weak<Mutex<Staging>>;
const MAX_BYTES: usize = 512 * 1024;
const MAX_REGISTRATIONS: usize = 512;

fn add(reg: &StageRef, bytes: usize, item: Registration) {
    let Some(reg) = reg.upgrade() else { return };
    let mut staging = reg.lock().unwrap();
    staging.bytes = staging.bytes.saturating_add(bytes);
    if staging.bytes <= MAX_BYTES && staging.items.len() <= MAX_REGISTRATIONS {
        staging.items.push(item);
    }
}

#[derive(Any)]
struct ProfileHandle {
    name: String,
    reg: StageRef,
}

impl ProfileHandle {
    fn edit(&self, bytes: usize, op: Operation) {
        add(
            &self.reg,
            self.name.len() + bytes,
            Registration::Edit(self.name.clone(), op),
        )
    }
}

fn context(reg: &BufferRef) -> Result<Context> {
    let mut ctx = Context::with_config(false)?;
    let mut module = Module::with_crate("mcp")?;
    let list = Arc::downgrade(reg);
    module
        .function("priority", move |n: i64| {
            add(&list, 8, Registration::Priority(n))
        })
        .build()?;
    let list = Arc::downgrade(reg);
    module
        .function("instructions", move |text: String| {
            add(&list, text.len(), Registration::Instructions(text))
        })
        .build()?;
    let list = Arc::downgrade(reg);
    module
        .function(
            "bind",
            move |id: String, action: String, description: String, schema: Data| {
                let size = id.len() + description.len() + action.len() + schema.0.to_string().len();
                add(
                    &list,
                    size,
                    Registration::Tool(id, description, schema.0, Ok(Target::Action(action))),
                );
            },
        )
        .build()?;
    let list = Arc::downgrade(reg);
    module
        .function(
            "tool",
            move |id: String, description: String, schema: Data, handler: Function| {
                let size = id.len() + description.len() + schema.0.to_string().len();
                let target = handler
                    .into_sync()
                    .map(Target::Callback)
                    .map_err(|_| anyhow::anyhow!("Invalid MCP callback"));
                add(
                    &list,
                    size,
                    Registration::Tool(id, description, schema.0, target),
                );
            },
        )
        .build()?;
    let list = Arc::downgrade(reg);
    module
        .function("format", move |id: String, handler: Function| {
            add(
                &list,
                id.len(),
                Registration::Format(id, handler.into_sync().ok()),
            )
        })
        .build()?;
    for (name, after) in [("before", false), ("after", true)] {
        let list = Arc::downgrade(reg);
        module
            .function(name, move |id: String, handler: Function| {
                add(
                    &list,
                    id.len(),
                    Registration::Hook(id, after, handler.into_sync().ok()),
                )
            })
            .build()?;
    }
    let list = Arc::downgrade(reg);
    module
        .function(
            "resource",
            move |name: String, uri: String, mime: String, text: String| {
                add(
                    &list,
                    name.len() + uri.len() + mime.len() + text.len(),
                    Registration::Resource(name, uri, mime, text),
                )
            },
        )
        .build()?;
    let list = Arc::downgrade(reg);
    module
        .function(
            "prompt",
            move |name: String, description: String, template: String| {
                add(
                    &list,
                    name.len() + description.len() + template.len(),
                    Registration::Prompt(name, description, template),
                )
            },
        )
        .build()?;
    let list = Arc::downgrade(reg);
    module.ty::<ProfileHandle>()?;
    module
        .function(
            "profile",
            move |name: String, label: String, base: String| {
                add(
                    &list,
                    name.len() + label.len() + base.len(),
                    Registration::Profile(name.clone(), label, base),
                );
                ProfileHandle {
                    name,
                    reg: list.clone(),
                }
            },
        )
        .build()?;
    module.associated_function("include", |p: &ProfileHandle, id: String| {
        p.edit(id.len(), Operation::Include(id))
    })?;
    module.associated_function("publish", |p: &ProfileHandle, id: String, name: String| {
        p.edit(id.len() + name.len(), Operation::Publish(id, name))
    })?;
    module.associated_function("hide", |p: &ProfileHandle, name: String| {
        p.edit(name.len(), Operation::Hide(name))
    })?;
    module.associated_function("rename", |p: &ProfileHandle, from: String, to: String| {
        p.edit(from.len() + to.len(), Operation::Rename(from, to))
    })?;
    module.associated_function(
        "describe",
        |p: &ProfileHandle, name: String, text: String| {
            p.edit(name.len() + text.len(), Operation::Describe(name, text))
        },
    )?;
    module.associated_function("replace", |p: &ProfileHandle, name: String, id: String| {
        p.edit(name.len() + id.len(), Operation::Replace(name, id))
    })?;
    module.associated_function("wrap", |p: &ProfileHandle, name: String, id: String| {
        p.edit(name.len() + id.len(), Operation::Wrap(name, id))
    })?;
    module.associated_function(
        "allow_route",
        |p: &ProfileHandle, name: String, to: String| {
            p.edit(name.len() + to.len(), Operation::Route(name, to))
        },
    )?;
    module.associated_function("instructions", |p: &ProfileHandle, text: String| {
        p.edit(text.len(), Operation::Instructions(text))
    })?;
    module.associated_function("clear_instructions", |p: &ProfileHandle| {
        p.edit(0, Operation::ClearInstructions)
    })?;
    module
        .function("next", |data: Data| Data(json!({"next":data.0})))
        .build()?;
    module
        .function("approve", |data: Data| Data(json!({"approve":data.0})))
        .build()?;
    module
        .function("reject", |text: String| Data(json!({"reject":text})))
        .build()?;
    module
        .function("reply", |data: Data| Data(json!({"reply":data.0})))
        .build()?;
    module
        .function("route", |tool: String, data: Data| {
            Data(json!({"route":tool,"arguments":data.0}))
        })
        .build()?;
    module
        .function("call", |action: String, data: Data| {
            Data(json!({"call":action,"arguments":data.0}))
        })
        .build()?;
    ctx.install(module)?;
    Ok(ctx)
}

pub(super) fn compile(source: &Source<'_>) -> Result<(Package, BTreeMap<String, Profile>)> {
    ensure!(source.code.len() <= 65536, "MCP module exceeds 64 KiB");
    let staging = BufferRef::default();
    let ctx = context(&staging)?;
    let mut sources = Sources::new();
    sources.insert(rune::Source::new(source.file, source.code)?)?;
    let mut diagnostics = Diagnostics::new();
    let unit = rune::prepare(&mut sources)
        .with_context(&ctx)
        .with_source_loader(&mut rune::compile::NoopSourceLoader::default())
        .with_diagnostics(&mut diagnostics)
        .build();
    if diagnostics.has_error() {
        let mut buf = Buffer::no_color();
        diagnostics.emit(&mut buf, &sources)?;
        bail!(
            "{}",
            String::from_utf8_lossy(buf.as_slice())
                .trim()
                .chars()
                .take(4096)
                .collect::<String>()
        );
    }
    let mut vm = Vm::new(Arc::new(ctx.runtime()?), Arc::new(unit?));
    let value = budget::with(
        50_000,
        rune::alloc::limit::with(2 << 20, || vm.call(["setup"], ())),
    )
    .call()?;
    rune::from_value::<()>(value).context("setup must register synchronously")?;
    let Staging { items, bytes } = std::mem::take(&mut *staging.lock().unwrap());
    ensure!(
        items.len() <= MAX_REGISTRATIONS && bytes <= MAX_BYTES,
        "MCP registration limit exceeded"
    );
    let mut package = Package {
        activation: 0,
        priority: 0,
        identity: source.identity.into(),
        version: source.version.into(),
        checksum: source.checksum.into(),
        grants: source.grants.to_vec(),
        tools: vec![],
        hooks: BTreeMap::new(),
        instructions: vec![],
        resources: vec![],
        prompts: vec![],
    };
    let mut profiles = BTreeMap::new();
    let prefix = source.package;
    let mut seen = BTreeSet::new();
    for item in items {
        match item {
            Registration::Priority(n) => {
                ensure!((-1000..=1000).contains(&n), "Invalid MCP priority");
                package.priority = n;
            }
            Registration::Tool(name, description, schema, target) => {
                ensure!(package.granted("mcp.publish"), "Missing mcp.publish grant");
                ensure!(
                    valid(&name) && seen.insert(name.clone()),
                    "Duplicate or invalid MCP provider {name}"
                );
                ensure!(
                    description.len() <= 4096 && !description.trim().is_empty(),
                    "Invalid description for {name}"
                );
                super::schema::check(&schema)
                    .with_context(|| format!("Invalid schema for {name}"))?;
                if description.contains("@skills") || schema.to_string().contains("@skills") {
                    ensure!(
                        package.granted("wiki.read"),
                        "Skill metadata requires wiki.read"
                    );
                }
                let target = target?;
                if let Target::Action(action) = &target {
                    let grant = permission(action)?;
                    if grant == "documents.write" {
                        ensure!(
                            package.granted("documents.read"),
                            "MCP provider {name} requires documents.read"
                        );
                    }
                    ensure!(
                        package.granted(grant),
                        "MCP provider {name} requires {grant}"
                    );
                }
                package.tools.push(Tool {
                    name,
                    description,
                    schema,
                    target,
                    formatter: None,
                });
            }
            Registration::Format(id, callback) => {
                let tool = package
                    .tools
                    .iter_mut()
                    .find(|t| t.name == id)
                    .with_context(|| format!("Declare tool {id} before attaching a formatter"))?;
                ensure!(tool.formatter.is_none(), "Duplicate formatter for {id}");
                tool.formatter = Some(callback.context("Invalid MCP result formatter")?);
            }
            Registration::Hook(id, after, callback) => {
                ensure!(
                    package.granted("mcp.intercept"),
                    "Missing mcp.intercept grant"
                );
                ensure!(
                    valid(&id) && seen.insert(id.clone()),
                    "Duplicate or invalid MCP hook {id}"
                );
                package.hooks.insert(
                    id,
                    Hook {
                        after,
                        callback: callback.context("Invalid MCP hook")?,
                    },
                );
            }
            Registration::Instructions(text) => {
                ensure!(
                    package.granted("mcp.instructions"),
                    "Missing mcp.instructions grant"
                );
                ensure!(text.len() <= 32768, "MCP instructions exceed 32 KiB");
                if text.contains("@wiki-guide") || text.contains("@wiki-skills") {
                    ensure!(
                        package.granted("wiki.read"),
                        "Wiki instructions require wiki.read"
                    );
                }
                package.instructions.push(text);
            }
            Registration::Resource(name, uri, mime_type, text) => {
                ensure!(package.granted("mcp.publish"), "Missing mcp.publish grant");
                ensure!(
                    valid(&name)
                        && seen.insert(name.clone())
                        && uri.len() <= 512
                        && uri.contains("://")
                        && !uri.contains(char::is_whitespace)
                        && mime_type.len() <= 128
                        && text.len() <= 65536,
                    "Invalid MCP resource {name}"
                );
                package.resources.push(Resource {
                    provider: format!("{prefix}/{name}"),
                    name,
                    uri,
                    mime_type,
                    text,
                });
            }
            Registration::Prompt(name, description, template) => {
                ensure!(package.granted("mcp.publish"), "Missing mcp.publish grant");
                ensure!(
                    valid(&name)
                        && seen.insert(name.clone())
                        && description.len() <= 2048
                        && template.len() <= 65536,
                    "Invalid MCP prompt {name}"
                );
                let arguments = super::catalog::arguments(&template)?;
                package.prompts.push(Prompt {
                    provider: format!("{prefix}/{name}"),
                    name,
                    description,
                    template,
                    arguments,
                });
            }
            Registration::Profile(name, label, base) => {
                ensure!(package.granted("mcp.publish"), "Missing mcp.publish grant");
                ensure!(
                    valid(&name) && !label.trim().is_empty() && label.len() <= 128,
                    "Invalid profile {name}"
                );
                ensure!(
                    profiles
                        .insert(
                            format!("{prefix}/{name}"),
                            Profile {
                                label,
                                base,
                                operations: vec![]
                            }
                        )
                        .is_none(),
                    "Duplicate MCP profile {name}"
                );
            }
            Registration::Edit(name, edit) => {
                if let Operation::Describe(_, text) = &edit {
                    ensure!(
                        !text.contains("@skills") || package.granted("wiki.read"),
                        "Skill metadata requires wiki.read"
                    );
                }
                if let Operation::Instructions(text) = &edit {
                    ensure!(
                        package.granted("mcp.instructions") && text.len() <= 32768,
                        "Invalid or unauthorized profile instructions"
                    );
                    if text.contains("@wiki-guide") || text.contains("@wiki-skills") {
                        ensure!(
                            package.granted("wiki.read"),
                            "Wiki instructions require wiki.read"
                        );
                    }
                }
                profiles
                    .get_mut(&format!("{prefix}/{name}"))
                    .context("Missing profile")?
                    .operations
                    .push(edit);
            }
        }
    }
    Ok((package, profiles))
}

pub(super) fn invoke(callback: &SyncFunction, ctx: Value) -> Result<Decision> {
    let Data(data) = budget::with(
        50_000,
        rune::alloc::limit::with(2 << 20, || callback.call::<Data>((Data(ctx),))),
    )
    .call()
    .into_result()?;
    let map = data
        .as_object()
        .context("MCP callback must return one decision")?;
    if map.len() == 1 {
        if let Some(value) = map.get("next").filter(|v| v.is_object()) {
            return Ok(Decision::Next(value.clone()));
        }
        if let Some(value) = map.get("approve").filter(|v| v.is_object()) {
            return Ok(Decision::Approve(value.clone()));
        }
        if let Some(value) = map.get("reply") {
            return Ok(Decision::Reply(value.clone()));
        }
        if let Some(value) = map.get("reject").and_then(Value::as_str) {
            return Ok(Decision::Reject(value.chars().take(2048).collect()));
        }
    }
    if map.len() == 2
        && let Some(args) = map.get("arguments").filter(|v| v.is_object())
    {
        if let Some(key) = map.get("route").and_then(Value::as_str) {
            return Ok(Decision::Route(key.into(), args.clone()));
        }
        if let Some(key) = map.get("call").and_then(Value::as_str) {
            return Ok(Decision::Call(key.into(), args.clone()));
        }
    }
    bail!("Expected mcp::next, approve, route, call, reply or reject")
}
