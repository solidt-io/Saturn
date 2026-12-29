//! The UI submits snapshots on demand. Compilation and execution stay on one
//! bounded worker. Reload changes future commands, never the active document.
mod events;
use super::*;
use anyhow::{Context, Result, ensure};
pub(super) use events::Events;
use rune_ui::Waker;
use saturn_rune::{
    ScriptChanges,
    editor::{Approved, Call, Effect, MAX_DOCUMENT, Programs, Registry, Script, Snapshot},
};
use std::{
    io::{ErrorKind, Read},
    ops::Range,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        mpsc::{self, Receiver, SyncSender},
    },
    time::{Duration, Instant},
};

const UPDATE: Duration = Duration::from_millis(100);

#[derive(Debug)]
pub(super) struct Intent {
    pub call: Call,
    pub operator: String,
    pub range: Option<Range<usize>>,
    pub count: usize,
    pub around: bool,
}

impl Intent {
    pub fn new(call: Call) -> Self {
        Self {
            call,
            operator: String::new(),
            range: None,
            count: 1,
            around: false,
        }
    }
    pub fn command(name: &str) -> Self {
        Self::new(Call::Command(name.into()))
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Stamp {
    generation: u64,
    document: u64,
    version: u64,
    model: u64,
    input_revision: u64,
    anchor: usize,
    focus: usize,
}

impl Stamp {
    fn new(generation: u64, b: &Buffer) -> Self {
        Self {
            generation,
            document: b.doc.id,
            version: b.doc.version,
            model: b.text.model_id(),
            input_revision: b.vim.input_revision,
            anchor: b.text.anchor,
            focus: b.text.focus,
        }
    }

    /// A mouse selection or a programmatic edit can supersede input without
    /// a keyboard event. Retire only this invocation, never its successor.
    fn retire_stale(&self, generation: u64, b: &mut Buffer, call: &Call) {
        if !call.observer()
            && b.vim.awaiting
            && generation == self.generation
            && b.doc.id == self.document
            && b.text.model_id() == self.model
            && b.vim.input_revision == self.input_revision
        {
            b.vim.supersede();
        }
    }

    fn accepts(&self, generation: u64, b: &Buffer, call: &Call) -> bool {
        self.generation == generation
            && self.document == b.doc.id
            && self.version == b.doc.version
            && if call.observer() {
                !b.composing() && self.event_key(call) == Self::new(generation, b).event_key(call)
            } else {
                !b.composing() && *self == Self::new(generation, b)
            }
    }
}

struct Job {
    stamp: Stamp,
    intent: Intent,
    snapshot: Snapshot,
}

enum Message {
    Registry(u64, Arc<Registry>, database::Providers),
    Diagnostic(String),
    Result(Stamp, Intent, Result<Effect, String>),
}

type Profiles = Arc<Mutex<Option<(u64, Vec<Approved>)>>>;

#[derive(Default)]
struct Worker {
    defaults: Programs,
    local: Option<Script>,
    generation: u64,
    package_errors: Vec<String>,
    local_error: Option<String>,
}

impl Worker {
    fn replace(&mut self, local: Option<Script>) -> Result<Message> {
        let reg = match local.as_ref() {
            Some(script) => self.defaults.registry().with_overrides(script.registry())?,
            None => self.defaults.registry().clone(),
        };
        let providers = reg
            .commands
            .keys()
            .filter_map(|id| {
                let origin = if local
                    .as_ref()
                    .is_some_and(|s| s.registry().commands.contains_key(id))
                {
                    database::Provider::Personal
                } else {
                    let source = self.defaults.query_provider(id)?;
                    database::Provider::Package {
                        id: source.manifest.id.clone(),
                        checksum: source.checksum.clone(),
                    }
                };
                Some((id.clone(), origin))
            })
            .collect();
        self.local = local;
        self.generation += 1;
        Ok(Message::Registry(self.generation, Arc::new(reg), providers))
    }

    fn packages(&mut self, packages: Vec<Approved>) -> Message {
        self.package_errors = self.defaults.replace(packages);
        let local = self.local.take();
        match self.replace(local) {
            Ok(msg) => msg,
            Err(error) => {
                self.local_error = Some(format!("{error:#}"));
                self.replace(None)
                    .expect("validated editor package registry")
            }
        }
    }

    fn diagnostic(&self) -> Option<Message> {
        let errors = self
            .package_errors
            .iter()
            .chain(self.local_error.iter())
            .map(String::as_str)
            .collect::<Vec<_>>()
            .join("\n");
        if errors.is_empty() {
            None
        } else {
            Some(Message::Diagnostic(errors.chars().take(4096).collect()))
        }
    }

    fn run(&self, call: &Call, snapshot: Snapshot) -> Result<Effect> {
        if let Some(script) = self.local.as_ref().filter(|s| s.registry().contains(call)) {
            if call.observer() {
                let mut marks = vec![];
                if let Effect::Decorate(items) = self.defaults.run(call, snapshot.clone())? {
                    marks.extend(items);
                }
                if let Effect::Decorate(items) = script.run(call, snapshot)? {
                    marks.extend(items);
                }
                ensure!(marks.len() <= 512, "Too many editor decorations");
                return Ok(Effect::Decorate(marks));
            }
            return script.run(call, snapshot);
        }
        self.defaults.run(call, snapshot)
    }

    fn poll(
        path: Option<PathBuf>,
        profiles: Profiles,
        requests: Receiver<Job>,
        responses: SyncSender<(u64, Message)>,
        wake: Waker,
    ) {
        let send = |epoch, result| {
            let sent = responses.send((epoch, result)).is_ok();
            if sent {
                wake()
            }
            sent
        };
        let mut worker = Self::default();
        let mut file = ScriptChanges::default();
        let mut force = true;
        let mut due = Instant::now();
        let mut epoch = 0;
        loop {
            let pending = profiles.lock().unwrap().take();
            if let Some((id, packages)) = pending {
                epoch = id;
                // Revalidate personal mappings when their providers change.
                force = true;
                due = Instant::now();
                if !send(epoch, worker.packages(packages)) {
                    return;
                }
                if let Some(msg) = worker.diagnostic()
                    && !send(epoch, msg)
                {
                    return;
                }
            }
            if Instant::now() >= due {
                if let Some(path) = &path
                    && let Some(result) = file.poll(
                        force,
                        || read_script(path),
                        |src| Script::compile_for(src, worker.defaults.registry()),
                    )
                {
                    match result.and_then(|candidate| worker.replace(candidate)) {
                        Ok(msg) => {
                            worker.local_error = None;
                            if !send(epoch, msg) {
                                return;
                            }
                        }
                        Err(e) => worker.local_error = Some(format!("{} · {e:#}", path.display())),
                    }
                    if let Some(msg) = worker.diagnostic()
                        && !send(epoch, msg)
                    {
                        return;
                    }
                }
                force = false;
                due = Instant::now() + UPDATE;
            }
            let Job {
                stamp,
                intent,
                snapshot,
            } = match requests.recv_timeout(due.saturating_duration_since(Instant::now())) {
                Ok(job) => job,
                Err(mpsc::RecvTimeoutError::Disconnected) => return,
                Err(mpsc::RecvTimeoutError::Timeout) => continue,
            };
            let result =
                if stamp.generation == worker.generation && profiles.lock().unwrap().is_none() {
                    worker
                        .run(&intent.call, snapshot)
                        .map_err(|e| format!("{e:#}").chars().take(4096).collect())
                } else {
                    Err("Editor script changed, run this command again".into())
                };
            if !send(epoch, Message::Result(stamp, intent, result)) {
                return;
            }
        }
    }
}

fn read_script(path: &Path) -> Result<Option<String>> {
    let source = (|| -> Result<String> {
        let folder = path.parent().context("Missing editor config directory")?;
        ensure!(
            folder.symlink_metadata()?.is_dir(),
            "rune must be a local directory"
        );
        ensure!(
            path.symlink_metadata()?.is_file(),
            "editor.rn must be a regular file"
        );
        let mut code = String::new();
        std::fs::File::open(path)?
            .take(65_537)
            .read_to_string(&mut code)?;
        ensure!(code.len() <= 65_536, "editor.rn exceeds 64 KiB");
        Ok(code)
    })();
    match source {
        Err(e)
            if e.downcast_ref::<std::io::Error>()
                .is_some_and(|e| e.kind() == ErrorKind::NotFound) =>
        {
            Ok(None)
        }
        result => result.map(Some),
    }
}

pub(super) struct Host {
    tx: SyncSender<Job>,
    rx: Receiver<(u64, Message)>,
    profiles: Profiles,
    epoch: u64,
    generation: u64,
    pub registry: Arc<Registry>,
    pub providers: database::Providers,
    pub diagnostic: Option<String>,
    events: events::Scheduler,
}

impl Host {
    pub fn new(path: Option<PathBuf>, wake: Waker, packages: Vec<Approved>) -> Result<Self> {
        let profiles = Arc::new(Mutex::new(Some((1, packages))));
        let worker = profiles.clone();
        let (tx, requests) = mpsc::sync_channel(4);
        let (responses, rx) = mpsc::sync_channel(8);
        std::thread::Builder::new()
            .name("saturn-editor-rune".into())
            .spawn(move || Worker::poll(path, worker, requests, responses, wake))?;
        Ok(Self {
            tx,
            rx,
            profiles,
            epoch: 1,
            registry: Arc::default(),
            providers: database::Providers::default(),
            generation: 0,
            diagnostic: None,
            events: events::Scheduler::default(),
        })
    }

    pub fn set_packages(&mut self, packages: Vec<Approved>) {
        self.epoch = self.epoch.wrapping_add(1);
        self.registry = Arc::default();
        self.providers.clear();
        self.generation = 0;
        self.events = events::Scheduler::default();
        *self.profiles.lock().unwrap() = Some((self.epoch, packages));
    }

    fn next_message(&self) -> Option<Message> {
        self.rx
            .try_iter()
            .find_map(|(id, m)| (id == self.epoch).then_some(m))
    }

    fn submit(&self, b: &mut Buffer, intent: Intent) -> Result<()> {
        ensure!(
            self.registry.contains(&intent.call),
            "Unknown editor action {:?}",
            intent.call
        );
        ensure!(
            !b.composing(),
            "Finish text composition before running a command"
        );
        ensure!(
            b.text.text.len() <= MAX_DOCUMENT,
            "Document exceeds the 2 MiB script limit"
        );
        b.sync();
        let foreground = !intent.call.observer();
        if foreground && b.vim.awaiting {
            b.vim.supersede();
        }
        let stamp = Stamp::new(self.generation, b);
        let (start, end) = intent
            .range
            .clone()
            .map(|r| (r.start, r.end))
            .unwrap_or_else(|| b.text.range());
        let snapshot = Snapshot {
            path: b.path.clone(),
            text: b.text.text.clone(),
            revision: b.doc.version,
            cursor: b.modal_cursor(),
            start,
            end,
            count: intent.count.max(1),
            around: intent.around,
            mode: b.vim.mode_name().into(),
        };
        self.tx
            .try_send(Job {
                stamp,
                intent,
                snapshot,
            })
            .map_err(|e| anyhow::anyhow!("Editor worker busy · {e}"))?;
        b.vim.awaiting |= foreground;
        Ok(())
    }
}

pub(super) fn submit(s: &mut State, intent: Intent) {
    let editor = &mut s.editor;
    let Some(b) = editor.pane.current_mut() else {
        return;
    };
    let result = editor
        .scripts
        .as_ref()
        .context("Editor worker is unavailable")
        .and_then(|host| host.submit(b, intent));
    if let Err(e) = result {
        b.vim.recorder.abort();
        editor.pane.error = Some(format!("{e:#}"));
    }
}

pub(super) fn tick(s: &mut State, now: f64, tx: &mut Tx) -> bool {
    let mut dirty = false;
    while let Some(message) = s.editor.scripts.as_ref().and_then(Host::next_message) {
        dirty = true;
        let editor = &mut s.editor;
        let host = editor.scripts.as_mut().unwrap();
        match message {
            Message::Registry(generation, registry, providers) => {
                host.providers = providers;
                host.generation = generation;
                host.registry = registry;
                host.diagnostic = None;
                host.events = events::Scheduler::default();
                for pane in editor
                    .parked
                    .values_mut()
                    .chain(std::iter::once(&mut editor.pane))
                {
                    pane.database.revoke_removed(&host.providers);
                    for b in &mut pane.tabs {
                        b.doc.marks.clear();
                        b.doc.events = Events::default();
                        b.vim.supersede();
                        b.vim.rebind(&host.registry);
                        if let Some(other) = b.doc.other.as_mut() {
                            other.vim.supersede();
                            other.vim.rebind(&host.registry);
                        }
                    }
                }
            }
            Message::Diagnostic(error) => host.diagnostic = Some(error),
            Message::Result(stamp, intent, result) => {
                host.events.finish(stamp, &intent.call);
                let Some(b) = editor.pane.current_mut() else {
                    continue;
                };
                b.sync();
                if !stamp.accepts(host.generation, b, &intent.call) {
                    stamp.retire_stale(host.generation, b, &intent.call);
                    continue;
                }
                if intent.call.observer() {
                    b.doc.events.received(&intent.call, stamp);
                } else {
                    b.vim.awaiting = false;
                    if result.is_err() {
                        b.vim.recorder.abort();
                    }
                }
                match result {
                    Ok(Effect::Query(range)) => {
                        if b.vim.recorder.started.is_some() {
                            b.vim.recorder.abort();
                            editor.pane.error = Some("A macro cannot run a database query.".into());
                            continue;
                        }
                        b.vim.recorder.complete(false);
                        if let Call::Command(id) = &intent.call
                            && let Some(provider) = host.providers.get(id).cloned()
                        {
                            database::run(s, provider, range, tx);
                        }
                    }
                    Ok(effect) => {
                        if let Err(e) = b.apply_effect(intent, effect) {
                            b.vim.recorder.abort();
                            editor.pane.error = Some(format!("{e:#}"));
                        } else if let Some(intent) = b.vim.intent.take() {
                            submit(s, intent);
                        }
                    }
                    Err(e) => editor.pane.error = Some(e),
                }
            }
        }
    }
    let editor = &mut s.editor;
    if let Some(host) = editor.scripts.as_mut()
        && let Some(b) = editor.pane.current_mut()
        && let Err(e) = host.observe(b, now, tx)
    {
        editor.pane.error = Some(format!("{e:#}"));
        dirty = true;
    }
    dirty
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn statement_from_rune_is_shared_by_the_query_and_editor() -> Result<()> {
        let mut worker = Worker::default();
        worker.packages(default_packages()?);
        let source = "select 1;\n select 'å;';\nselect 3;";
        let selected = Snapshot {
            text: source.into(),
            cursor: 13,
            count: 1,
            ..Default::default()
        };
        let Effect::Select(range) = worker.run(&Call::Object("s".into()), selected.clone())? else {
            panic!()
        };
        assert_eq!(&source[range.clone()], "select 'å;';");
        assert_eq!(
            worker.run(&Call::Command("sql.run".into()), selected.clone())?,
            Effect::Query(range)
        );
        let highlight = Snapshot {
            start: 0,
            end: 9,
            ..selected
        };
        assert_eq!(
            worker.run(&Call::Command("sql.run".into()), highlight)?,
            Effect::Query(0..9)
        );
        Ok(())
    }

    #[test]
    fn worker_reloads_a_local_object_and_keeps_good_generation_on_error() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("editor.rn");
        let script = r#"pub fn setup(){ editor::text_object("a", obj); }
        pub fn obj(ctx) { (0,1) }"#;
        std::fs::write(&path, script)?;
        let host = Host::new(Some(path.clone()), Arc::new(|| {}), default_packages()?)?;
        let receive = || host.rx.recv_timeout(Duration::from_secs(5)).map(|(_, m)| m);
        assert!(matches!(receive()?, Message::Registry(1, _, _)));
        let Message::Registry(2, reg, _) = receive()? else {
            panic!()
        };
        assert!(reg.objects.contains("s") && reg.objects.contains("a"));
        std::fs::write(&path, "pub fn setup(")?;
        assert!(matches!(receive()?, Message::Diagnostic(_)));
        let b = Buffer::new("x".into(), "ab", String::new());
        host.tx
            .send(Job {
                stamp: Stamp::new(2, &b),
                intent: Intent::new(Call::Object("a".into())),
                snapshot: Snapshot {
                    text: "ab".into(),
                    ..Default::default()
                },
            })
            .ok()
            .unwrap();
        assert!(matches!(receive()?, Message::Result(_,_,Ok(Effect::Select(r))) if r==(0..1)));
        std::fs::remove_file(path)?;
        let Message::Registry(3, reg, _) = receive()? else {
            panic!()
        };
        assert!(!reg.objects.contains("a") && reg.objects.contains("s"));
        Ok(())
    }

    #[test]
    fn disable_drops_old_replies_and_another_release_can_replace_sql() -> Result<()> {
        let (wake, ready) = mpsc::channel();
        let mut host = Host::new(
            None,
            Arc::new(move || {
                let _ = wake.send(());
            }),
            default_packages()?,
        )?;
        let load = |host: &mut Host| -> Result<()> {
            ready.recv_timeout(Duration::from_secs(5))?;
            let Some(Message::Registry(generation, registry, sources)) = host.next_message() else {
                anyhow::bail!("Unexpected worker dispatch")
            };
            host.registry = registry;
            host.generation = generation;
            host.providers = sources;
            Ok(())
        };
        load(&mut host)?;
        let original = host.providers["sql.run"].clone();
        let mut buffer = Buffer::new("file.sql".into(), "select 1;", String::new());
        host.submit(&mut buffer, Intent::command("sql.run"))?;
        // An old command has already completed and is queued for UI dispatch.
        ready.recv_timeout(Duration::from_secs(5))?;
        host.set_packages(vec![]);
        assert!(
            host.submit(&mut buffer, Intent::command("sql.run"))
                .is_err()
        );
        load(&mut host)?;
        assert!(host.providers.is_empty() && host.registry.objects.is_empty());
        let manifest = include_str!("../../../../packages/rune/saturn.sql/plugin.toml")
            .replace("saturn.sql", "user.sql");
        let code = include_str!("../../../../packages/rune/saturn.sql/editor.rn");
        let release = saturn_rune::package::Snapshot::bundled(
            "user.sql",
            &[("plugin.toml", &manifest), ("editor.rn", code)],
        )?
        .release()?;
        let grants = release.manifest.grants.clone();
        host.set_packages(vec![(release, grants)]);
        load(&mut host)?;
        assert_ne!(original, host.providers["sql.run"]);
        let mut browser = database::Browser::default();
        assert!(browser.request(original));
        browser.revoke_removed(&host.providers);
        assert!(!browser.visible);
        assert!(host.registry.objects.contains("s"));
        host.submit(&mut buffer, Intent::command("sql.run"))?;
        let (_, reply) = host.rx.recv_timeout(Duration::from_secs(5))?;
        assert!(matches!(reply, Message::Result(_,_,Ok(Effect::Query(range))) if range == (0..9)));
        Ok(())
    }

    #[test]
    fn selection_supersedes_one_callback_without_stalling_observers_or_a_later_command() {
        let mut b = Buffer::new("x".into(), "abc", String::new());
        let call = Call::Command("mark".into());
        let old = Stamp::new(1, &b);
        b.vim.awaiting = true;
        b.text.set_selection(1, 2);
        assert!(!old.accepts(1, &b, &call));
        old.retire_stale(1, &mut b, &call);
        assert!(!b.vim.awaiting);
        b.vim.awaiting = true;
        old.retire_stale(1, &mut b, &call);
        assert!(b.vim.awaiting);
        b.toggle_split();
        b.activate(true);
        assert!(!b.doc.other.as_ref().unwrap().vim.awaiting);
    }

    #[test]
    fn stale_reply_cannot_retarget_a_different_view_or_document() {
        let mut b = Buffer::new("x".into(), "abc", String::new());
        let call = Call::Command("upper".into());
        let stamp = Stamp::new(1, &b);
        assert!(stamp.accepts(1, &b, &call));
        assert!(!stamp.accepts(2, &b, &call));
        b.vim.supersede();
        assert!(!stamp.accepts(1, &b, &call));
        assert!(stamp.accepts(1, &b, &Call::Changed));
        let stamp = Stamp::new(1, &b);
        b.toggle_split();
        b.activate(true);
        assert!(!stamp.accepts(1, &b, &call));
        b.activate(false);
        b.text.insert("new");
        b.sync();
        assert!(!stamp.accepts(1, &b, &call));
        let other = Buffer::new("x".into(), "abc", String::new());
        assert!(!stamp.accepts(1, &other, &call));
    }
}
