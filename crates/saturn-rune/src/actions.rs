//! Public command bindings for independently installed packages. A callback runs
//! against an immutable invocation and can request only host-mediated operations.
//! No application handle, database path or general-purpose RPC reaches the VM.
use anyhow::{Context as _, Result, bail, ensure};
use rune::{
    Context, Diagnostics, FromValue, Module, Source, Sources, ToValue, Value, Vm,
    runtime::{RuntimeError, SyncFunction, budget},
    termcolor::Buffer,
};
use serde::Serialize;
use serde_json::{Value as Json, json};
use std::{
    collections::BTreeMap,
    future::Future,
    io::{self, Write},
    pin::Pin,
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};

const MAX_JSON: usize = 256 * 1024;
const MAX_REQUESTS: usize = 32;

/// The daemon checks the action and final arguments against live grants before
/// every host operation. The desktop can supply its own device-local host.
#[derive(Clone, Debug)]
pub enum Request {
    Transaction { database: String, statements: Json },
    Invoke { action: String, args: Json },
}
pub type Response = Pin<Box<dyn Future<Output = Result<Json>> + Send>>;
pub type Handler = Arc<dyn Fn(Request) -> Response + Send + Sync>;

struct Invocation {
    calls: AtomicUsize,
    handler: Handler,
}

tokio::task_local! { static INVOCATION: Invocation; }

async fn dispatch(request: Request) -> Result<Json, String> {
    let call = INVOCATION
        .try_with(|invocation| {
            if invocation.calls.fetch_add(1, Ordering::Relaxed) >= MAX_REQUESTS {
                return Err("Too many host operations".to_string());
            }
            Ok((invocation.handler)(request))
        })
        .map_err(|_| "Host operations are unavailable during setup".to_string())??;
    call.await
        .map_err(|e| format!("{e:#}").chars().take(2048).collect())
}

// Rune values may contain cycles and shared subtrees. Bound both recursion and
// expanded byte count while encoding, before allocating a JSON result tree.
struct Bytes(Vec<u8>, usize);
impl Write for Bytes {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if self.0.len() + buf.len() > self.1 {
            return Err(io::Error::other(format!("Rune value exceeds {} KiB",self.1 / 1024)));
        }
        self.0.extend_from_slice(buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

struct Depth(usize);
impl Depth {
    fn descend(&mut self) -> io::Result<()> {
        self.0 += 1;
        if self.0 > 32 {
            return Err(io::Error::other("Rune data nesting exceeds 32"));
        }
        Ok(())
    }
}
impl serde_json::ser::Formatter for Depth {
    fn begin_array<W: Write + ?Sized>(&mut self, w: &mut W) -> io::Result<()> {
        self.descend()?;
        w.write_all(b"[")
    }
    fn begin_object<W: Write + ?Sized>(&mut self, w: &mut W) -> io::Result<()> {
        self.descend()?;
        w.write_all(b"{")
    }
    fn end_array<W: Write + ?Sized>(&mut self, w: &mut W) -> io::Result<()> {
        self.0 -= 1;
        w.write_all(b"]")
    }
    fn end_object<W: Write + ?Sized>(&mut self, w: &mut W) -> io::Result<()> {
        self.0 -= 1;
        w.write_all(b"}")
    }
}

fn bytes(value: &impl Serialize) -> Result<Vec<u8>> {
    bounded_json(value, MAX_JSON)
}

pub(crate) fn bounded_json(value: &impl Serialize, limit: usize) -> Result<Vec<u8>> {
    let mut writer = Bytes(Vec::new(),limit);
    value.serialize(&mut serde_json::Serializer::with_formatter(
        &mut writer,
        Depth(0),
    ))?;
    Ok(writer.0)
}

pub(crate) struct Data(pub(crate) Json);
impl rune::runtime::MaybeTypeOf for Data {
    fn maybe_type_of() -> rune::alloc::Result<rune::compile::meta::DocType> {
        Value::maybe_type_of()
    }
}
impl FromValue for Data {
    fn from_value(value: Value) -> Result<Self, RuntimeError> {
        let value = match rune::from_value::<Result<Value, String>>(value.clone()) {
            Ok(Ok(v)) => v,
            Ok(Err(message)) => return Err(RuntimeError::panic(message)),
            Err(_) => value,
        };
        let raw = bytes(&value).map_err(|e| RuntimeError::panic(e.to_string()))?;
        serde_json::from_slice(&raw)
            .map(Self)
            .map_err(|e| RuntimeError::panic(e.to_string()))
    }
}

impl ToValue for Data {
    fn to_value(self) -> Result<Value, RuntimeError> {
        let raw = bytes(&self.0).map_err(|e| RuntimeError::panic(e.to_string()))?;
        serde_json::from_slice(&raw).map_err(|e| RuntimeError::panic(e.to_string()))
    }
}

struct Registration(String, String, Option<SyncFunction>);

fn context(registrations: &Arc<Mutex<Vec<Registration>>>) -> Result<Context> {
    let weak = Arc::downgrade(registrations);
    let mut context = Context::with_config(false)?;
    let mut commands = Module::with_crate("saturn")?;
    commands
        .function(
            "command",
            move |id: String, label: String, callback: rune::runtime::Function| {
                if let Some(registry) = weak.upgrade() {
                    let mut list = registry.lock().unwrap();
                    if list.len() <= 128 {
                        list.push(Registration(id, label, callback.into_sync().ok()));
                    }
                }
            },
        )
        .build()?;
    context.install(commands)?;
    let mut sql = Module::with_crate("sql")?;
    sql.function(
        "query",
        |database: String, sql: String, params: Data| async move {
            let reply = dispatch(Request::Transaction {
                database,
                statements: json!([{"sql":sql,"params":params.0}]),
            })
            .await?;
            Ok::<Data, String>(Data(reply[0].clone()))
        },
    )
    .build()?;
    sql.function(
        "transaction",
        |database: String, statements: Data| async move {
            dispatch(Request::Transaction {
                database,
                statements: statements.0,
            })
            .await
            .map(Data)
        },
    )
    .build()?;
    context.install(sql)?;
    let mut actions = Module::with_crate("actions")?;
    actions
        .function("invoke", |action: String, args: Data| async move {
            dispatch(Request::Invoke {
                action,
                args: args.0,
            })
            .await
            .map(Data)
        })
        .build()?;
    context.install(actions)?;
    Ok(context)
}

pub struct Commands {
    file: String,
    code: String,
    commands: BTreeMap<String, (String, SyncFunction)>,
}

impl Commands {
    pub fn compile(file: &str, code: &str) -> Result<Self> {
        ensure!(
            code.len() <= crate::package::MAX_FILE,
            "Command file exceeds 64 KiB"
        );
        let registrations = Arc::new(Mutex::new(Vec::new()));
        let context = context(&registrations)?;
        let mut sources = Sources::new();
        sources.insert(Source::new(file, code)?)?;
        let mut diagnostics = Diagnostics::new();
        let unit = rune::prepare(&mut sources)
            .with_context(&context)
            .with_source_loader(&mut rune::compile::NoopSourceLoader::default())
            .with_diagnostics(&mut diagnostics)
            .build();
        if diagnostics.has_error() {
            let mut out = Buffer::no_color();
            diagnostics.emit(&mut out, &sources)?;
            bail!(
                "{}",
                String::from_utf8_lossy(out.as_slice())
                    .trim()
                    .chars()
                    .take(4096)
                    .collect::<String>()
            );
        }
        let mut vm = Vm::new(Arc::new(context.runtime()?), Arc::new(unit?));
        let result = budget::with(
            50_000,
            rune::alloc::limit::with(2 << 20, || vm.call(["setup"], ())),
        )
        .call()?;
        rune::from_value::<()>(result).context("setup must register commands synchronously")?;
        let mut commands = BTreeMap::new();
        let items = std::mem::take(&mut *registrations.lock().unwrap());
        ensure!(
            !items.is_empty() && items.len() <= 128,
            "Register between 1 and 128 commands"
        );
        for Registration(id, label, callback) in items {
            ensure!(
                crate::package::id(&id)
                    && !label.trim().is_empty()
                    && label.len() <= 128
                    && !label.contains(char::is_control),
                "Invalid package command"
            );
            ensure!(
                commands
                    .insert(
                        id.clone(),
                        (label, callback.context("Invalid command callback")?)
                    )
                    .is_none(),
                "Duplicate command {id}"
            );
        }
        Ok(Self {
            commands,
            file: file.into(),
            code: code.into(),
        })
    }

    pub fn list(&self) -> impl Iterator<Item = (&str, &str)> {
        self.commands
            .iter()
            .map(|(id, (label, _))| (id.as_str(), label.as_str()))
    }

    pub async fn run(&self, id: &str, ctx: Json, handler: Handler) -> Result<Json> {
        bytes(&ctx)?;
        let (_, f) = self.commands.get(id).context("Unknown package command")?;
        let call = f.async_send_call::<Data>((Data(ctx),));
        let execution = budget::with(100_000, rune::alloc::limit::with(4 << 20, call));
        let inv = Invocation {
            handler,
            calls: AtomicUsize::new(0),
        };
        let output =
            tokio::time::timeout(Duration::from_secs(8), INVOCATION.scope(inv, execution)).await?;
        match output.into_result() {
            Ok(data) => Ok(data.0),
            Err(error) => {
                let mut sources = Sources::new();
                sources.insert(Source::new(&self.file, &self.code)?)?;
                let mut out = Buffer::no_color();
                if error.emit(&mut out, &sources).is_ok() && !out.as_slice().is_empty() {
                    bail!(
                        "{}",
                        String::from_utf8_lossy(out.as_slice())
                            .trim()
                            .chars()
                            .take(4096)
                            .collect::<String>()
                    );
                }
                bail!("{error}")
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn asynchronous_values_cross_only_the_invocation_boundary() -> Result<()> {
        let commands = Commands::compile(
            "actions.rn",
            r#"
            pub fn setup(){saturn::command("find", "Find a card", find);}
            pub async fn find(ctx) {
                let found = sql::query("demo", "SELECT ?", [ctx.args.title]).await?;
                Ok(#{ title: found.rows[0][0] })
            }
        "#,
        )?;
        let run = commands
            .run(
                "find",
                json!({"args":{"title":"æøå"}}),
                Arc::new(|r| {
                    Box::pin(async move {
                        let Request::Transaction {
                            database,
                            statements,
                        } = r
                        else {
                            panic!()
                        };
                        assert_eq!(database, "demo");
                        assert_eq!(statements[0]["params"], json!(["æøå"]));
                        Ok(json!([{"rows":[["æøå"]]}]))
                    })
                }),
            )
            .await?;
        assert_eq!(run, json!({"title":"æøå"}));
        Ok(())
    }
    #[tokio::test]
    async fn registration_and_results_are_bounded() -> Result<()> {
        let host: Handler = Arc::new(|_| panic!());
        let registry = Commands::compile(
            "actions.rn",
            r#"
            pub fn setup() {
                saturn::command("cycle","Cycle",cycle);
                saturn::command("looping","Loop",looping);
                saturn::command("ok","Ready",ready);
            }
            pub fn cycle(ctx) {let x=[]; x.push(x); x}
            pub fn looping(ctx) {loop {}}
            pub fn ready(ctx) {ctx.number}
        "#,
        )?;
        for id in ["looping", "cycle"] {
            assert!(registry.run(id, json!({}), host.clone()).await.is_err());
        }
        assert_eq!(registry.run("ok", json!({"number":42}), host).await?, 42);
        Ok(())
    }
}
