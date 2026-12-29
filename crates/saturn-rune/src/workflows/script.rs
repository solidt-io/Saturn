//! Execute setup once and retain declarations, never callbacks. A single-step VM
//! exposes each declaration's real call site, including calls inside user helpers.
use super::{Change, MAX_CHANGES, Operation, Origin, Source};
use anyhow::{Result, bail, ensure};
use rune::{Any, Context, Diagnostics, Module, Sources, Vm, termcolor::Buffer};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicUsize, Ordering},
};

pub(super) struct Entry {
    pub id: String,
    pub extending: bool,
    pub change: Change,
}

#[derive(Default)]
struct Recorder {
    ip: AtomicUsize,
    bytes: AtomicUsize,
    registrations: Mutex<Vec<(usize, String, bool, Operation)>>,
}

#[derive(Any)]
struct Flow {
    id: String,
    extending: bool,
    recorder: Arc<Recorder>,
}

impl Flow {
    fn new(recorder: &Arc<Recorder>, id: String, operation: Operation) -> Self {
        let flow = Self {
            id,
            extending: matches!(operation, Operation::Extend),
            recorder: recorder.clone(),
        };
        flow.record(operation);
        flow
    }

    fn record(&self, operation: Operation) {
        let mut registrations = self.recorder.registrations.lock().unwrap();
        // Rune's allocation guard covers VM memory. Owned strings kept by a
        // native registration must also fit a per-package output allowance.
        let prior = self.recorder.bytes.load(Ordering::Relaxed);
        if prior > MAX_DECLARATION_BYTES || registrations.len() > MAX_CHANGES {
            return;
        }
        let bytes = prior
            + self.id.len()
            + serde_json::to_vec(&operation).map_or(MAX_DECLARATION_BYTES + 1, |b| b.len());
        self.recorder.bytes.store(bytes, Ordering::Relaxed);
        if bytes <= MAX_DECLARATION_BYTES {
            registrations.push((
                self.recorder.ip.load(Ordering::Relaxed),
                self.id.clone(),
                self.extending,
                operation,
            ));
        }
    }
}

fn context(recorder: &Arc<Recorder>) -> Result<Context> {
    use Operation::*;
    let mut context = Context::with_config(false)?;
    let mut module = Module::with_crate("workflows")?;
    module.ty::<Flow>()?;
    let definitions = recorder.clone();
    module
        .function("define", move |id: String, label: String| {
            Flow::new(&definitions, id, Define { label })
        })
        .build()?;
    let edits = recorder.clone();
    module
        .function("extend", move |id: String| Flow::new(&edits, id, Extend))
        .build()?;
    module.associated_function("input", |f: &Flow, kind: String| f.record(Input { kind }))?;
    module.associated_function("isolate", |f: &Flow| f.record(Isolate))?;
    module.associated_function("step", |f: &Flow, id: String, action: String| {
        f.record(Step { id, action })
    })?;
    module.associated_function("requires", |f: &Flow, id: String, dependency: String| {
        f.record(Requires { id, dependency })
    })?;
    module.associated_function("optional", |f: &Flow, id: String| f.record(Optional { id }))?;
    module.associated_function("disable", |f: &Flow, id: String| f.record(Disable { id }))?;
    module.associated_function(
        "configure",
        |f: &Flow, id: String, key: String, value: String| f.record(Configure { id, key, value }),
    )?;
    module.associated_function(
        "insert_before",
        |f: &Flow, anchor: String, id: String, action: String| {
            f.record(InsertBefore { anchor, id, action })
        },
    )?;
    module.associated_function(
        "insert_after",
        |f: &Flow, anchor: String, id: String, action: String| {
            f.record(InsertAfter { anchor, id, action })
        },
    )?;
    module.associated_function("move_before", |f: &Flow, id: String, anchor: String| {
        f.record(MoveBefore { id, anchor })
    })?;
    module.associated_function("move_after", |f: &Flow, id: String, anchor: String| {
        f.record(MoveAfter { id, anchor })
    })?;
    module.associated_function("replace", |f: &Flow, id: String, action: String| {
        f.record(Replace { id, action })
    })?;
    context.install(module)?;
    Ok(context)
}

const MAX_INSTRUCTIONS: usize = 50_000;
const MAX_DECLARATION_BYTES: usize = 128 * 1024;

pub(super) fn evaluate(source: &Source) -> Result<Vec<Entry>> {
    ensure!(source.code.len() <= 65536, "Workflow script exceeds 64 KiB");
    let recorder = Arc::new(Recorder::default());
    let context = context(&recorder)?;
    let mut sources = Sources::new();
    sources.insert(rune::Source::new(&source.file, &source.code)?)?;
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
    let unit = Arc::new(unit?);
    let mut vm = Vm::new(Arc::new(context.runtime()?), unit.clone());
    let mut execution = vm.execute(["setup"], ())?;
    rune::alloc::limit::with(1 << 20, || -> Result<()> {
        for _ in 0..MAX_INSTRUCTIONS {
            recorder.ip.store(execution.vm().ip(), Ordering::Relaxed);
            if execution.step().into_result()?.is_some() {
                return Ok(());
            }
        }
        bail!("Workflow setup exceeded its instruction budget")
    })
    .call()?;
    ensure!(
        recorder.bytes.load(Ordering::Relaxed) <= MAX_DECLARATION_BYTES,
        "Workflow declarations exceed 128 KiB"
    );
    let registrations = std::mem::take(&mut *recorder.registrations.lock().unwrap());
    ensure!(
        registrations.len() <= MAX_CHANGES,
        "Too many workflow declarations"
    );
    let mut entries = Vec::new();
    for (ip, id, extending, operation) in registrations {
        let line = unit
            .debug_info()
            .and_then(|d| d.instruction_at(ip))
            .and_then(|i| {
                sources
                    .get(i.source_id)
                    .map(|s| s.pos_to_utf8_linecol(i.span.start.into_usize()).0 + 1)
            })
            .unwrap_or(1);
        let location = Origin {
            package: source.package.clone(),
            identity: source.identity.clone(),
            version: source.version.clone(),
            file: source.file.clone(),
            line,
        };
        entries.push(Entry {
            id,
            extending,
            change: Change {
                source: location,
                operation,
            },
        });
    }
    Ok(entries)
}
