use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, Weak};

use anyhow::{Result, anyhow, bail, ensure};
use rune::{
    Context, Diagnostics, Module, Source, Sources, Value, Vm,
    runtime::{SyncFunction, budget},
    termcolor::Buffer,
};

use super::{Action, Command, Invocation, Test, Modules, Status, commands, options::{self, OptionValue, Mapping}, actions::Data};
use serde_json::Value as Json;

#[derive(Clone, rune::ToValue)]
struct Input {
    session_id: String,
    tests: Vec<Test>,
    session: super::SessionSummary,
    suites: Vec<String>,
    desktop: bool,
}

enum Definition {
    Command(String, String, Option<SyncFunction>),
    Map(String, String, String),
    Opt(String, String, Json),
    Replace(String,Option<SyncFunction>),
    Finished(String, Option<SyncFunction>),
}

type Setup = Mutex<Vec<Definition>>;

// The compiled functions retain their native module. Give it only a weak
// reference to the staging area, which disappears as soon as setup returns.
fn register(setup: &Weak<Setup>, definition: Definition) {
    if let Some(setup) = setup.upgrade() {
        let mut items = setup.lock().unwrap();
        if items.len() <= 256 {
            items.push(definition);
        }
    }
}

fn context(setup: &Arc<Setup>) -> Result<Context> {
    let mut context = Context::with_config(false)?;
    let mut api = Module::with_crate("saturn")?;
    let commands = Arc::downgrade(setup);
    api.function(
        "command",
        move |id: String, label: String, f: rune::runtime::Function| {
            register(
                &commands,
                Definition::Command(id, label, f.into_sync().ok()),
            )
        },
    )
    .build()?;
    let keys = Arc::downgrade(setup);
    api.function("map", move |key: String, id: String| {
        register(&keys, Definition::Map(key, id, "workspace".into()))
    })
    .build()?;
    let keys = Arc::downgrade(setup);
    api.function("map_for", move |scope: String, key: String, id: String| {
        register(&keys, Definition::Map(key,id,scope))
    }).build()?;
    let opts = Arc::downgrade(setup);
    api.function("opt", move |name:String,value:Data|{
        register(&opts, Definition::Opt(name,"user".into(),value.0))
    }).build()?;
    let opts = Arc::downgrade(setup);
    api.function("opt_for", move |scope:String,name:String,value:Data|{
        register(&opts, Definition::Opt(name,scope,value.0))
    }).build()?;
    let overrides = Arc::downgrade(setup);
    api.function("replace", move |id: String, f: rune::runtime::Function|{
        register(&overrides, Definition::Replace(id,f.into_sync().ok()))
    }).build()?;
    api.function("action",|id:String| (String::from("action"),id)).build()?;
    api.function("sequence",|items:Vec<(String,String)>| items).build()?;
    let hooks = Arc::downgrade(setup);
    api.function("on", move |event: String, f: rune::runtime::Function| {
        register(&hooks, Definition::Finished(event, f.into_sync().ok()))
    })
    .build()?;
    api.function("message", |text: String| (String::from("message"), text))
        .build()?;
    context.install(api)?;
    let mut tests = Module::with_crate_item("saturn", ["tests"])?;
    tests
        .function("run", |name: String| (String::from("run"), name))
        .build()?;
    context.install(tests)?;
    Ok(context)
}

fn limited<T>(f: impl FnOnce() -> T) -> T {
    budget::with(50_000, rune::alloc::limit::with(1 << 20, f)).call()
}

#[derive(Default)]
pub(super) struct Script {
    sources: Sources,
    commands: BTreeMap<String, (Command, SyncFunction)>,
    finished: Option<SyncFunction>,
    mappings:Vec<Mapping>,
    options:Vec<OptionValue>,
    modules:Vec<String>,
    overrides:BTreeMap<String,SyncFunction>,
}

fn valid(text: &str, max: usize) -> bool {
    !text.trim().is_empty() && text.len() <= max && !text.contains(char::is_control)
}

fn vm_error(error: rune::runtime::VmError, sources: &Sources) -> anyhow::Error {
    let mut out = Buffer::no_color();
    if error.emit(&mut out, sources).is_ok() && !out.as_slice().is_empty() {
        let detail = String::from_utf8_lossy(out.as_slice());
        return anyhow!("{}", detail.trim().chars().take(4096).collect::<String>());
    }
    error.into()
}

impl Script {
    pub(super) fn defaults() -> Self {
        Self::compile(include_str!("../../../packages/rune/standard/test-first.rn"), &mut Modules::default())
            .expect("Bundled test.first policy")
    }

    pub fn compile(code: &str, modules: &mut Modules) -> Result<Self> {
        let setup = Arc::new(Setup::default());
        let context = context(&setup)?;
        let mut sources = Sources::new();
        sources.insert(Source::with_path("init.rn", code, "init.rn")?)?;
        let mut diagnostics = Diagnostics::new();
        let unit = rune::prepare(&mut sources)
            .with_context(&context)
            .with_source_loader(modules)
            .with_diagnostics(&mut diagnostics)
            .build();
        if diagnostics.has_error() {
            let mut out = Buffer::no_color();
            diagnostics.emit(&mut out, &sources)?;
            bail!("{}", String::from_utf8_lossy(out.as_slice()).trim());
        }
        let mut vm = Vm::new(Arc::new(context.runtime()?), Arc::new(unit?));
        limited(|| vm.call(["setup"], ())).map_err(|e| vm_error(e, &sources))?;
        let items = std::mem::take(&mut *setup.lock().unwrap());
        ensure!(items.len() <= 256, "Too many registrations");
        let mut script = Script {
            sources,
            modules:modules.paths().map(|name|format!("rune/{name}")).collect(),
            ..Self::default()
        };
        let locate=|key:&str| modules.location("init.rn",code,&format!("\"{key}\"")).unwrap_or_else(||"init.rn".to_string());
        let mut maps = BTreeMap::new();
        for item in items {
            match item {
                Definition::Command(id, label, f) => {
                    ensure!(
                        id.starts_with("user.")
                            && id.len() > 5
                            && id.len() <= 96
                            && id
                                .bytes()
                                .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c)),
                        "Invalid user command id"
                    );
                    ensure!(valid(&label, 128), "Invalid command label");
                    let cmd = Command {
                        id: id.clone(),
                        label,
                        keys: None,
                        source: locate(&id),
                    };
                    let f = f.ok_or_else(|| anyhow!("Invalid command callback"))?;
                    ensure!(
                        script.commands.insert(id.clone(), (cmd, f)).is_none(),
                        "Duplicate command {id}"
                    );
                }
                Definition::Map(key, id, scope) => {
                    let source=locate(&key);
                    ensure!(options::valid_shortcut(&key) && options::valid_pane(&scope), "{source}: Invalid shortcut or scope {scope} {key}");
                    let id = commands::canonical(&id).to_owned();
                    let scope = if crate::editor::action_id(&id).is_some() {
                        ensure!(matches!(scope.as_str(), "workspace" | "editor"),
                            "{source}: Editor commands require editor focus");
                        "editor".to_owned()
                    } else { scope };
                    let item=Mapping {keys:key.clone(),id:id.clone(),scope:scope.clone(),source:source.clone()};
                    if let Some(other)=maps.insert((scope,key.to_ascii_lowercase()), item) {
                        bail!("{source}: Duplicate shortcut {key} for {id}, owned by {} in {}",other.id,other.source);
                    }
                }
                Definition::Opt(name,scope,value) => {
                    let source=locate(&name);
                    options::validate(&name,&scope,&value).map_err(|e|anyhow!("{source}: {e}"))?;
                    ensure!(!script.options.iter().any(|o|o.name==name && o.scope==scope),"{source}: Duplicate option {name} in {scope}");
                    script.options.push(OptionValue{name,scope,value,source});
                }
                Definition::Replace(id,f) => {
                    ensure!(id=="test.first","Unsupported replacement {id}");
                    ensure!(script.overrides.insert(id.clone(),f.ok_or_else(||anyhow!("Invalid replacement callback"))?).is_none(),"Duplicate replacement {id}");
                }
                Definition::Finished(event, f) => {
                    ensure!(event == "test.finished", "Unknown Rune event");
                    let f = f.ok_or_else(|| anyhow!("Invalid event callback"))?;
                    ensure!(
                        script.finished.replace(f).is_none(),
                        "Duplicate test.finished hook"
                    );
                }
            }
        }
        for mapping in maps.into_values() {
            if let Some((cmd,_))=script.commands.get_mut(&mapping.id) {
                if mapping.scope=="workspace" {
                    ensure!(cmd.keys.replace(mapping.keys.clone()).is_none(),"Duplicate mapping for {}",mapping.id);
                }
            } else {
                // Resolve approved client-only commands in the local window.
                // No editor grant, command implementation or text crosses RPC.
                ensure!(commands::find(&mapping.id).is_some()
                    || commands::focus_key(&mapping.id).is_some()
                    || crate::editor::action_id(&mapping.id).is_some(),
                    "{}: Unknown command {} for shortcut",mapping.source,mapping.id);
            }
            ensure!(!mapping.keys.starts_with("<leader>") || script.options.iter().any(|v|v.name=="keys.leader"),
                "{}: Set keys.leader to use {}",mapping.source,mapping.keys);
            script.mappings.push(mapping);
        }
        Ok(script)
    }

    pub fn describe(&self) -> Status {
        Status {
            commands:self.commands.values().map(|(cmd,_)|cmd.clone()).collect(),
            mappings:self.mappings.clone(),
            options:self.options.clone(),
            modules:self.modules.clone(),
            overrides:self.overrides.keys().cloned().collect(),
            ..Status::default()
        }
    }

    pub fn run(&self, defaults:&Script,id:&str,ctx:Invocation, mut details:super::Context) -> Result<Action> {
        details.session.id=ctx.session_id.clone();
        let input=Input {session_id:ctx.session_id,tests:ctx.tests,session:details.session,suites:details.suites,desktop:details.desktop};
        let mut steps=Vec::new();
        self.expand(defaults,id,&input,&mut Vec::new(),&mut steps,&mut 0)?;
        ensure!(!steps.is_empty(),"An action sequence cannot be empty");
        ensure!(steps.iter().filter(|a|matches!(a,Action::RunTest(_))).count()<=1,"Use a workflow to run multiple suites");
        ensure!(steps.iter().filter(|a|matches!(a,Action::ShowResults)).count()<=1,"Repeated test.results action");
        Ok(if steps.len()==1 {steps.pop().unwrap()} else {Action::Sequence(steps)})
    }

    fn expand(&self, defaults:&Script,id:&str,ctx:&Input,stack:&mut Vec<String>,steps:&mut Vec<Action>,calls:&mut usize) -> Result<()> {
        *calls+=1;
        ensure!(*calls<=16 && stack.len()<8 && !stack.iter().any(|s|s==id),"Recursive or oversized action sequence at {id}");
        if id=="test.results" {
            ensure!(ctx.desktop,"test.results requires an invoking desktop window");
            steps.push(Action::ShowResults);
            return Ok(());
        }
        let current=if self.overrides.contains_key(id) || id.starts_with("user.") {self} else {defaults};
        let f=current.commands.get(id).map(|(_,f)|f).or_else(||current.overrides.get(id))
            .ok_or_else(||anyhow!("Unknown Rune command {id}"))?;
        let value=limited(|| f.call::<Value>((ctx.clone(),))).into_result().map_err(|e|vm_error(e,&current.sources))?;
        let results=if let Ok(one)=rune::from_value::<(String,String)>(value.clone()) {vec![one]} else {rune::from_value::<Vec<(String,String)>>(value)?};
        ensure!(results.len()<=8,"Action sequence exceeds eight steps");
        stack.push(id.to_owned());
        for (kind,text) in results {
            if kind=="action" {self.expand(defaults,&text,ctx,stack,steps,calls)?}
            else {steps.push(effect(kind,text)?);}
            ensure!(steps.len()<=8,"Action sequence exceeds eight steps");
        }
        stack.pop();
        Ok(())
    }

    pub fn finished(&self, test: Test) -> Result<Option<String>> {
        let Some(f) = &self.finished else {
            return Ok(None);
        };
        let value = limited(|| f.call::<Value>((test,)))
            .into_result()
            .map_err(|e| vm_error(e, &self.sources))?;
        if rune::from_value::<()>(value.clone()).is_ok() {
            return Ok(None);
        }
        match action(value)? {
            Action::Message(text) => Ok(Some(text)),
            _ => bail!("test.finished can only return a message"),
        }
    }
}

fn action(value: Value) -> Result<Action> {
    let (kind, text): (String, String) = rune::from_value(value)?;
    effect(kind,text)
}

fn effect(kind:String,text:String)->Result<Action> {
    match kind.as_str() {
        "message" if valid(&text, 2048) => Ok(Action::Message(text)),
        "run" if valid(&text, 256) => Ok(Action::RunTest(text)),
        _ => bail!("Invalid Rune action or oversized result"),
    }
}
