//! Pure local editor scripts. The host chooses the document, revision and
//! selection. A callback proposes an operation on that snapshot. It receives
//! no editor handle, connection, filesystem path to the checkout or RPC client.
mod packages;
pub use packages::{Approved, Programs};

use std::{
    collections::{BTreeMap, BTreeSet},
    ops::Range,
    sync::{Arc, Mutex},
};

use anyhow::{Context as _, Result, anyhow, bail, ensure};
use rune::{
    Context, Diagnostics, Module, Source, Sources, Value, Vm,
    runtime::{Function, SyncFunction, budget},
    termcolor::Buffer,
};

pub const MAX_DOCUMENT: usize = 2 * 1024 * 1024;
const MAX_REGISTRATIONS: usize = 128;

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum Call {
    Object(String),
    Motion(String),
    Operator(String),
    Command(String),
    Opened,
    Changed,
    Saved,
    Cursor,
}

impl Call {
    /// These callbacks receive a snapshot and cannot initiate edits, move
    /// the caret, change modes or ask for an external database connection.
    pub fn observer(&self) -> bool {
        matches!(
            self,
            Self::Opened | Self::Changed | Self::Saved | Self::Cursor
        )
    }
}

/// Identity of the reviewed package behind a desktop editor command.
/// Neither release metadata nor authority can be supplied by a Rune button.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Origin {
    package: String,
    checksum: String,
}

impl Origin {
    pub(crate) fn new(release: &crate::package::Release) -> Self {
        Self {
            package: release.manifest.id.clone(),
            checksum: release.checksum.clone(),
        }
    }

    pub(crate) fn owns(&self, id: &str) -> bool {
        id.rsplit_once('.')
            .is_some_and(|(owner, name)| owner == self.package && identifier(name))
    }
}

#[derive(Clone, Debug, Default)]
pub struct Registry {
    pub commands: BTreeMap<String, String>,
    pub origins: BTreeMap<String, Origin>,
    pub objects: BTreeSet<String>,
    pub motions: BTreeSet<String>,
    pub operators: BTreeSet<String>,
    pub bindings: BTreeMap<(String, String), String>,
    pub opened: bool,
    pub changed: bool,
    pub saved: bool,
    pub cursor: bool,
}

impl Registry {
    pub fn contains(&self, call: &Call) -> bool {
        match call {
            Call::Object(k) => self.objects.contains(k),
            Call::Motion(k) => self.motions.contains(k),
            Call::Operator(k) => self.operators.contains(k),
            Call::Command(k) => self.commands.contains_key(k),
            Call::Opened => self.opened,
            Call::Changed => self.changed,
            Call::Saved => self.saved,
            Call::Cursor => self.cursor,
        }
    }

    /// Keep defaults available when a user defines a single new mapping.
    pub fn with_overrides(&self, local: &Self) -> Result<Self> {
        let mut merged = self.clone();
        merged
            .origins
            .retain(|id, _| !local.commands.contains_key(id));
        merged.origins.extend(local.origins.clone());
        merged.commands.extend(local.commands.clone());
        merged.objects.extend(local.objects.clone());
        merged.motions.extend(local.motions.clone());
        merged.operators.extend(local.operators.clone());
        merged.bindings.extend(local.bindings.clone());
        merged.opened |= local.opened;
        merged.changed |= local.changed;
        merged.saved |= local.saved;
        merged.cursor |= local.cursor;
        merged.validate()?;
        Ok(merged)
    }

    fn validate(&self) -> Result<()> {
        // Sorted mappings in each mode must be unambiguous. A shorter
        // complete sequence would otherwise hide every longer continuation.
        let mut previous: Option<(&str, &str)> = None;
        for ((mode, key), id) in &self.bindings {
            ensure!(
                !previous.is_some_and(|(m, k)| m == mode && key.starts_with(k)),
                "Ambiguous editor mapping {mode} {key:?}"
            );
            previous = Some((mode, key));
            ensure!(
                self.commands.contains_key(id),
                "No editor command {id} for {mode} {key}"
            );
            if matches!(mode.as_str(), "normal" | "visual") {
                let first = key
                    .chars()
                    .next()
                    .context("Empty editor mapping")?
                    .to_string();
                ensure!(
                    !self.motions.contains(&first) && !self.operators.contains(&first),
                    "{first} is already registered as a motion or operator"
                );
            }
        }
        ensure!(
            self.motions.is_disjoint(&self.operators),
            "An editor key cannot be both an operator and a motion"
        );
        Ok(())
    }
}

/// Byte offsets refer to one LF-normalized UTF-8 snapshot. The range is
/// half-open and ordered, cursor carries the active end independently.
#[derive(Clone, Debug, Default, rune::ToValue)]
pub struct Snapshot {
    pub path: String,
    pub text: String,
    pub revision: u64,
    pub cursor: usize,
    pub start: usize,
    pub end: usize,
    pub count: usize,
    pub around: bool,
    pub mode: String,
}

pub type Change = (usize, usize, String);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Effect {
    Select(Range<usize>),
    Move(usize),
    Edit(Vec<Change>),
    Decorate(Vec<Change>),
    Mode(String),
    Query(Range<usize>),
    None,
}

#[derive(rune::Any)]
#[rune(item = ::editor)]
struct Proposal(Effect);

enum Registration {
    Handler(Call, String, Option<SyncFunction>),
    Bind(String, String, String),
}

impl Registration {
    fn handler(call: Call, label: String, f: Function) -> Self {
        Self::Handler(call, label, f.into_sync().ok())
    }
}

fn context(defs: &Arc<Mutex<Vec<Registration>>>) -> Result<Context> {
    let mut context = Context::with_config(false)?;
    let mut api = Module::with_crate("editor")?;
    api.ty::<Proposal>()?;
    macro_rules! register {
        ($name:literal, |$($arg:ident : $ty:ty),*| $body:expr) => {{
            let defs = Arc::downgrade(defs);
            api.function($name, move |$($arg: $ty),*| {
                if let Some(defs) = defs.upgrade() {
                    let mut defs = defs.lock().unwrap();
                    if defs.len() <= MAX_REGISTRATIONS {
                        defs.push($body);
                    }
                }
            }).build()?;
        }};
    }
    register!("text_object", |key: String, f: Function| {
        Registration::handler(Call::Object(key), String::new(), f)
    });
    register!("motion", |key: String, f: Function| Registration::handler(
        Call::Motion(key),
        String::new(),
        f
    ));
    register!(
        "operator",
        |key: String, f: Function| Registration::handler(Call::Operator(key), String::new(), f)
    );
    register!("command", |id: String, label: String, f: Function| {
        Registration::handler(Call::Command(id), label, f)
    });
    register!("on_open", |f: Function| Registration::handler(
        Call::Opened,
        String::new(),
        f
    ));
    register!("on_change", |f: Function| Registration::handler(
        Call::Changed,
        String::new(),
        f
    ));
    register!("on_save", |f: Function| Registration::handler(
        Call::Saved,
        String::new(),
        f
    ));
    register!("on_cursor", |f: Function| Registration::handler(
        Call::Cursor,
        String::new(),
        f
    ));
    register!("map", |mode: String, key: String, id: String| {
        Registration::Bind(mode, key, id)
    });

    api.function("range", |start: usize, end: usize| (start, end))
        .build()?;
    api.function("delimited", delimited).build()?;
    api.function("select", |(a, b): (usize, usize)| {
        Proposal(Effect::Select(a..b))
    })
    .build()?;
    api.function("move_to", |pos: usize| Proposal(Effect::Move(pos)))
        .build()?;
    api.function("mode", |mode: String| Proposal(Effect::Mode(mode)))
        .build()?;
    api.function("edit", |edits: Vec<Change>| Proposal(Effect::Edit(edits)))
        .build()?;
    api.function("decorate", |ranges: Vec<Change>| {
        Proposal(Effect::Decorate(ranges))
    })
    .build()?;
    api.function("query", |(a, b): (usize, usize)| {
        Proposal(Effect::Query(a..b))
    })
    .build()?;
    context.install(api)?;
    Ok(context)
}

/// Select delimiter-separated segments. Skip quoted identifiers, strings with
/// doubled escapes and comments so punctuation in SQL data is ordinary text.
/// Return both the raw bounds and their trimmed counterpart. Scripts choose
/// the delimiter and how to interpret the resulting ranges.
fn delimited(
    text: &str,
    pos: usize,
    count: usize,
    separator: char,
) -> (usize, usize, usize, usize) {
    if !separator.is_ascii() || text.len() > MAX_DOCUMENT || !text.is_char_boundary(pos) {
        return (0, 0, 0, 0);
    }
    let bytes = text.as_bytes();
    let significant_end = text.trim_end().len();
    let mut start = 0;
    let mut end = bytes.len();
    let mut n = count.max(1);
    let mut i = 0;
    while i < bytes.len() {
        let ch = bytes[i];
        let next = bytes.get(i + 1);
        if matches!(ch, b'\'' | b'"' | b'[' | b'`') {
            let close = if ch == b'[' { b']' } else { ch };
            i += 1;
            while i < bytes.len() {
                let b = bytes[i];
                i += 1;
                if b == close {
                    if close == b']' || bytes.get(i) != Some(&close) {
                        break;
                    }
                    i += 1;
                }
            }
        } else if ch == b'-' && next == Some(&b'-') {
            i += 2;
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
        } else if ch == b'/' && next == Some(&b'*') {
            i += 2;
            while i < bytes.len() && bytes.get(i..i + 2) != Some(b"*/") {
                i += 1;
            }
            i += 2;
        } else {
            i += 1;
            if ch == separator as u8 {
                if pos >= i && i < significant_end {
                    start = i;
                } else {
                    n -= 1;
                    if n == 0 {
                        end = i;
                        break;
                    }
                }
            }
        }
    }
    let inner_start = end - text[start..end].trim_start().len();
    let inner_end = inner_start + text[inner_start..end].trim_end().len();
    (start, end, inner_start, inner_end)
}

fn bounded<T>(f: impl FnOnce() -> T) -> T {
    budget::with(75_000, rune::alloc::limit::with(8 * 1024 * 1024, f)).call()
}

/// Local editor commands live in a disjoint namespace from daemon and panel
/// actions. Resolution is deferred to the current authorized editor registry.
pub const ACTION_PREFIX: &str = "editor.command.";

pub fn action_id(action: &str) -> Option<&str> {
    action
        .strip_prefix(ACTION_PREFIX)
        .filter(|id| identifier(id))
}

fn identifier(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 96
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
}

fn key(k: &str, protect: bool) -> Result<()> {
    ensure!(
        k.chars().count() == 1
            && k.chars()
                .all(|ch| !ch.is_whitespace() && !ch.is_control() && !ch.is_ascii_digit()),
        "Expected one printable editor key"
    );
    ensure!(
        !protect || !r#"dcyivrgaq@.:/?"uV"#.contains(k),
        "{k} is reserved for modal editing"
    );
    Ok(())
}

fn mapping(mode: &str, keys: &str) -> Result<String> {
    let leader = keys.starts_with("<leader>");
    let keys = keys.strip_prefix("<leader>").unwrap_or(keys);
    ensure!(
        (1..=8).contains(&keys.chars().count())
            && !keys.chars().any(|ch| ch.is_control() || ch.is_whitespace()),
        "An editor mapping needs one to eight printable keys"
    );
    if leader {
        Ok(format!(" {keys}"))
    } else {
        key(
            &keys.chars().next().unwrap().to_string(),
            matches!(mode, "normal" | "visual"),
        )?;
        Ok(keys.to_owned())
    }
}

pub struct Script {
    sources: Sources,
    handlers: BTreeMap<Call, SyncFunction>,
    registry: Registry,
}

impl Script {
    pub fn compile(source: &str) -> Result<Self> {
        Self::compile_for(source, &Registry::default())
    }

    /// The personal profile can bind a command registered by an approved
    /// package. The callback remains owned by the package and its grants.
    pub fn compile_for(source: &str, available: &Registry) -> Result<Self> {
        let script = Self::setup(source)?;
        available.with_overrides(script.registry())?;
        Ok(script)
    }

    /// Validate UI ownership even before key mappings to dependencies have
    /// been linked. The generation loader still validates every dependency.
    pub(crate) fn declared_commands(source: &str) -> Result<BTreeSet<String>> {
        Ok(Self::setup(source)?.registry.commands.into_keys().collect())
    }

    fn setup(source: &str) -> Result<Self> {
        ensure!(source.len() <= 65_536, "editor.rn exceeds 64 KiB");
        let defs = Arc::new(Mutex::new(Vec::new()));
        let context = context(&defs)?;
        let mut sources = Sources::new();
        sources.insert(Source::new("editor.rn", source)?)?;
        let mut diagnostics = Diagnostics::new();
        let unit = rune::prepare(&mut sources)
            .with_context(&context)
            .with_source_loader(&mut rune::compile::NoopSourceLoader::default())
            .with_diagnostics(&mut diagnostics)
            .build();
        if diagnostics.has_error() {
            let mut out = Buffer::no_color();
            diagnostics.emit(&mut out, &sources)?;
            bail!("{}", String::from_utf8_lossy(out.as_slice()).trim());
        }
        let mut vm = Vm::new(Arc::new(context.runtime()?), Arc::new(unit?));
        bounded(|| vm.call(["setup"], ())).map_err(|e| vm_error(e, &sources))?;
        let defs = std::mem::take(&mut *defs.lock().unwrap());
        ensure!(
            defs.len() <= MAX_REGISTRATIONS,
            "Too many editor definitions"
        );
        let mut registry = Registry::default();
        let mut handlers = BTreeMap::new();
        for entry in defs {
            match entry {
                Registration::Handler(call, label, f) => {
                    let f = f.ok_or_else(|| anyhow!("Editor callbacks must be named functions"))?;
                    ensure!(
                        handlers.insert(call.clone(), f).is_none(),
                        "Duplicate editor definition {call:?}"
                    );
                    match call {
                        Call::Object(k) => {
                            key(&k, false)?;
                            registry.objects.insert(k);
                        }
                        Call::Motion(k) => {
                            key(&k, true)?;
                            registry.motions.insert(k);
                        }
                        Call::Operator(k) => {
                            key(&k, true)?;
                            registry.operators.insert(k);
                        }
                        Call::Command(id) => {
                            ensure!(
                                identifier(&id)
                                    && !label.trim().is_empty()
                                    && label.len() <= 120
                                    && !label.contains(char::is_control),
                                "Bad editor command ID or label"
                            );
                            registry.commands.insert(id, label);
                        }
                        Call::Opened => registry.opened = true,
                        Call::Changed => registry.changed = true,
                        Call::Saved => registry.saved = true,
                        Call::Cursor => registry.cursor = true,
                    }
                }
                Registration::Bind(mode, k, id) => {
                    let k = mapping(&mode, &k)?;
                    ensure!(
                        identifier(&mode) && !matches!(mode.as_str(), "insert" | "command"),
                        "Invalid editor mode"
                    );
                    ensure!(
                        registry.bindings.insert((mode, k), id).is_none(),
                        "Duplicate editor mapping"
                    );
                }
            }
        }
        Ok(Self {
            sources,
            handlers,
            registry,
        })
    }

    pub fn registry(&self) -> &Registry {
        &self.registry
    }

    pub fn run(&self, call: &Call, mut snapshot: Snapshot) -> Result<Effect> {
        let f = self.handlers.get(call).context("Unknown editor callback")?;
        ensure!(
            snapshot.text.len() <= MAX_DOCUMENT
                && snapshot.start <= snapshot.end
                && [snapshot.cursor, snapshot.start, snapshot.end]
                    .iter()
                    .all(|i| snapshot.text.is_char_boundary(*i)),
            "Invalid editor input"
        );
        snapshot.count = snapshot.count.clamp(1, 100_000);
        let source = snapshot.text.clone();
        let value = bounded(|| f.call::<Value>((snapshot,)))
            .into_result()
            .map_err(|e| vm_error(e, &self.sources))?;
        let effect = match call {
            Call::Object(_) => {
                let (start, end) = rune::from_value::<(usize, usize)>(value)
                    .context("A text object returns (start, end)")?;
                Effect::Select(start..end)
            }
            Call::Motion(_) => {
                Effect::Move(rune::from_value(value).context("A motion returns a byte offset")?)
            }
            _ if rune::from_value::<()>(value.clone()).is_ok() => Effect::None,
            _ => {
                rune::from_value::<Proposal>(value)
                    .context("Expected an editor action")?
                    .0
            }
        };
        ensure!(
            !call.observer() || matches!(effect, Effect::Decorate(_) | Effect::None),
            "Editor events can only return decorations"
        );
        ensure!(
            !matches!(effect, Effect::Query(_)) || matches!(call, Call::Command(_)),
            "Only an explicit editor command can request a query"
        );
        match &effect {
            Effect::Edit(changes) => validate_edits(&source, changes)?,
            Effect::Select(range) | Effect::Query(range) => {
                ensure!(source.get(range.clone()).is_some(), "Invalid editor range");
            }
            Effect::Move(at) => ensure!(source.is_char_boundary(*at), "Invalid editor position"),
            Effect::Mode(mode) => ensure!(
                matches!(mode.as_str(), "normal" | "insert" | "visual")
                    || self.registry.bindings.keys().any(|(m, _)| m == mode),
                "Unknown editor mode {mode}"
            ),
            Effect::Decorate(spans) => {
                ensure!(
                    spans.len() <= 512
                        && spans
                            .iter()
                            .all(|(start, end, style)| source.get(*start..*end).is_some()
                                && matches!(style.as_str(), "accent" | "error" | "note")),
                    "Invalid editor decorations"
                );
            }
            Effect::None => (),
        }
        Ok(effect)
    }
}

/// All edits refer to the same input revision. Apply from right to left
/// only after validating the complete, ordered transaction.
pub fn validate_edits(source: &str, changes: &[Change]) -> Result<()> {
    ensure!(changes.len() <= 512, "Too many edits in one transaction");
    let mut previous_end = 0;
    let mut length = source.len();
    for (a, b, insert) in changes {
        ensure!(
            previous_end <= *a && source.get(*a..*b).is_some(),
            "Invalid or overlapping editor edits"
        );
        ensure!(!insert.contains('\0'), "Editor transactions require text");
        previous_end = *b;
        length = (length - (b - a)).saturating_add(insert.len());
    }
    ensure!(length <= MAX_DOCUMENT, "Edit exceeds 2 MiB");
    Ok(())
}

fn vm_error(error: rune::runtime::VmError, sources: &Sources) -> anyhow::Error {
    let mut out = Buffer::no_color();
    if error.emit(&mut out, sources).is_ok() && !out.as_slice().is_empty() {
        let detail = String::from_utf8_lossy(out.as_slice());
        return anyhow!("{}", detail.trim().chars().take(4096).collect::<String>());
    }
    error.into()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snapshot() -> Snapshot {
        Snapshot {
            text: "åbC".into(),
            start: 2,
            end: 3,
            cursor: 2,
            ..Default::default()
        }
    }

    #[test]
    fn validates_transactions_before_returning_effects() -> Result<()> {
        let script = Script::compile(
            r#"
            pub fn setup() {
                editor::operator("U", upper);
                editor::motion("J", jump);
                editor::text_object("r", region);
                editor::command("go", "Select", go);
                editor::map("review", "h", "go");
                editor::on_change(mark);
            }
            pub fn upper(ctx) { editor::edit([(ctx.start, ctx.end, "B")]) }
            pub fn jump(ctx) { ctx.cursor + 1 }
            pub fn region(ctx) { (ctx.cursor, ctx.end) }
            pub fn go(ctx) { editor::mode("review") }
            pub fn mark(ctx) { editor::decorate([(ctx.start, ctx.end, "accent")]) }
        "#,
        )?;
        for (call, expected) in [
            (
                Call::Operator("U".into()),
                Effect::Edit(vec![(2, 3, "B".into())]),
            ),
            (Call::Motion("J".into()), Effect::Move(3)),
            (Call::Object("r".into()), Effect::Select(2..3)),
            (Call::Command("go".into()), Effect::Mode("review".into())),
            (
                Call::Changed,
                Effect::Decorate(vec![(2, 3, "accent".into())]),
            ),
        ] {
            assert!(script.registry().contains(&call));
            assert_eq!(script.run(&call, snapshot())?, expected);
        }
        Ok(())
    }

    #[test]
    fn lifecycle_hooks_are_read_only_and_compose_with_local_subscriptions() -> Result<()> {
        let defaults = Script::compile(
            r#"
            pub fn setup() {editor::on_open(mark);editor::on_save(mark);}
            pub fn mark(ctx) {editor::decorate([(ctx.start,ctx.end,"note")])}
        "#,
        )?;
        let local = Script::compile_for(
            r#"
            pub fn setup(){editor::on_change(mark);editor::on_cursor(mark);}
            pub fn mark(ctx) {editor::decorate([(ctx.start,ctx.end,"note")])}
        "#,
            defaults.registry(),
        )?;
        let merged = defaults.registry().with_overrides(local.registry())?;
        let invalid = Script::compile(
            r#"
            pub fn setup() {
                editor::on_open(bad_edit);
                editor::on_change(bad_move);
                editor::on_cursor(bad_mode);
                editor::on_save(bad_query);
            }
            pub fn bad_edit(ctx) { editor::edit([(0,0,"oops")]) }
            pub fn bad_move(ctx) { editor::move_to(0) }
            pub fn bad_mode(ctx) { editor::mode("insert") }
            pub fn bad_query(ctx) { editor::query((0,ctx.end)) }
        "#,
        )?;
        for call in [Call::Opened, Call::Changed, Call::Cursor, Call::Saved] {
            assert!(merged.contains(&call) && call.observer());
            let script = if local.registry().contains(&call) {
                &local
            } else {
                &defaults
            };
            assert_eq!(
                script.run(&call, snapshot())?,
                Effect::Decorate(vec![(2, 3, "note".into())])
            );
            assert!(
                invalid
                    .run(&call, snapshot())
                    .unwrap_err()
                    .to_string()
                    .contains("only return decorations")
            );
        }
        Ok(())
    }

    #[test]
    fn read_only_events_invalid_ranges_and_stalled_callbacks_are_rejected() -> Result<()> {
        let script = Script::compile(
            r#"
            pub fn setup() {
                editor::on_change(bad);
                editor::operator("U", bad);
                editor::text_object("s", split);
                editor::motion("J", stalled);
            }
            pub fn bad(ctx) { editor::query((0, ctx.cursor)) }
            pub fn split(ctx) { (1, ctx.end) }
            pub fn stalled(ctx) { loop {} }
        "#,
        )?;
        for call in [
            Call::Operator("U".into()),
            Call::Changed,
            Call::Object("s".into()),
            Call::Motion("J".into()),
        ] {
            assert!(script.run(&call, snapshot()).is_err());
        }
        assert!(validate_edits("a", &[(0, 1, "".into()), (0, 0, "".into())]).is_err());
        assert!(validate_edits("æ", &[(0, 1, "".into())]).is_err());
        assert!(validate_edits("a", &[(1, 1, "\0".into())]).is_err());
        assert!(validate_edits("a", &[(1, 1, "x".repeat(MAX_DOCUMENT))]).is_err());
        Ok(())
    }

    #[test]
    fn quoted_delimiters_and_counts() {
        let txt = "  select 'x;''å'; \n--;\nselect [;]; /* ; */ select 1;   ";
        let sql = |at, count| {
            let (_, _, a, b) = delimited(txt, at, count, ';');
            &txt[a..b]
        };
        assert_eq!(sql(0, 1), "select 'x;''å';");
        assert_eq!(sql(0, 2), "select 'x;''å'; \n--;\nselect [;];");
        assert_eq!(sql(txt.len(), 1), "/* ; */ select 1;");
        assert_eq!(sql(1, 1), sql(0, 1));
        assert_eq!(delimited(" ", 0, 1, ';'), (0, 1, 1, 1));
    }

    #[test]
    fn personal_key_sequences_use_existing_commands_only_when_available() -> Result<()> {
        let provider = Script::compile(
            r#"pub fn setup(){editor::command("sql.run","Execute",run);}
            pub fn run(ctx){editor::query((ctx.start,ctx.end))}"#,
        )?;
        let keys = r#"pub fn setup(){
            editor::map("normal","<leader>sq","sql.run");
            editor::map("normal","Ør","sql.run");
            editor::map("visual","Qx","sql.run");
        }"#;
        assert!(Script::compile(keys).is_err());
        let local = Script::compile_for(keys, provider.registry())?;
        let merged = provider.registry().with_overrides(local.registry())?;
        assert_eq!(merged.bindings[&("normal".into(), " sq".into())], "sql.run");
        assert!(!local.registry().contains(&Call::Command("sql.run".into())));
        for invalid in ["Q", "Qx2", "<leader>", "9z", "123456789", "Qi\n"] {
            let code = format!(
                r#"pub fn setup(){{
                editor::map("normal","Qx","sql.run");
                editor::map("normal",{invalid:?},"sql.run");
            }}"#
            );
            assert!(Script::compile_for(&code, provider.registry()).is_err());
        }
        Ok(())
    }

    #[test]
    fn competing_hooks_unknown_commands_and_duplicate_keys_are_diagnostics() {
        for setup in [
            r#"editor::map("normal", "I", "unknown");"#,
            r#"editor::motion("r", x);"#,
            r#"editor::motion("J", x); editor::operator("J", x);"#,
            r#"editor::text_object("s", x); editor::text_object("s", x);"#,
        ] {
            let code = format!("pub fn setup() {{ {setup} }} pub fn x(c) {{ 0 }}");
            assert!(Script::compile(&code).is_err());
        }
    }
}
