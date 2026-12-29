use anyhow::{Result, bail, ensure};
use rune_script::{
    Context, Diagnostics, Module, Source, Sources, Vm, runtime::budget, termcolor::Buffer,
};
use std::sync::Arc;

#[derive(Debug, Copy, Clone)]
pub enum Action {
    Swap,
    New,
    Reset,
}

#[derive(Debug)]
pub struct Layout {
    pub action: Action,
    pub right: bool,
    pub width: f32,
    pub accent: u32,
    pub label: String,
}

pub struct Script {
    pub layouts: [Layout; 2],
    replies: Vm,
}

fn compile(name: &str, code: &str) -> Result<Vm> {
    ensure!(code.len() <= 16_384, "Script is larger than 16 KiB");
    let mut context = Context::with_config(false)?;
    let mut ui = Module::with_crate("ui")?;
    ui.function("sidebar", |width: i64| (String::from("sidebar"), width))
        .build()?;
    ui.function("chat", || (String::from("chat"), 0_i64))
        .build()?;
    ui.function("heading", |label: String| {
        (String::from("heading"), label, String::new())
    })
    .build()?;
    ui.function("text", |label: String| {
        (String::from("text"), label, String::new())
    })
    .build()?;
    ui.function("prompt", |label: String, prompt: String| {
        (String::from("prompt"), label, prompt)
    })
    .build()?;
    ui.function("button", |label: String, action: String| {
        (String::from("button"), label, action)
    })
    .build()?;
    context.install(ui)?;
    let mut sources = Sources::new();
    sources.insert(Source::new(name, code)?)?;
    let mut diagnostics = Diagnostics::new();
    let result = rune_script::prepare(&mut sources)
        .with_context(&context)
        .with_diagnostics(&mut diagnostics)
        .build();
    if diagnostics.has_error() {
        let mut out = Buffer::no_color();
        diagnostics.emit(&mut out, &sources)?;
        bail!("{}", String::from_utf8_lossy(out.as_slice()).trim());
    }
    Ok(Vm::new(Arc::new(context.runtime()?), Arc::new(result?)))
}

fn layout(vm: &mut Vm, swapped: bool) -> Result<Layout> {
    let result = budget::with(
        20_000,
        rune_script::alloc::limit::with(1 << 20, || vm.call(["layout"], (swapped,))),
    )
    .call()?;
    type View = (Vec<(String, i64)>, u32, (String, String, String));
    let (row, accent, (kind, label, action)): View = rune_script::from_value(result)?;
    let [(a, x), (b, y)] = row.as_slice() else {
        bail!("Expected two panels")
    };
    let (right, width) = match (a.as_str(), b.as_str()) {
        ("sidebar", "chat") => (false, *x),
        ("chat", "sidebar") => (true, *y),
        _ => bail!("Expected a sidebar and chat"),
    };
    ensure!(
        (210..=360).contains(&width),
        "Sidebar width must be 210–360"
    );
    ensure!(accent <= 0xffffff, "Expected an RGB color");
    ensure!(kind == "button", "Expected an action button");
    let action = Action::parse(&action)?;
    ensure!(
        (1..=24).contains(&label.chars().count()),
        "Button needs 1–24 characters"
    );
    Ok(Layout {
        action,
        right,
        width: width as f32,
        accent,
        label,
    })
}

impl Script {
    pub fn load(ui: &str, replies: &str) -> Result<Self> {
        let mut vm = compile("ui.rn", ui)?;
        let layouts = [layout(&mut vm, false)?, layout(&mut vm, true)?];
        let replies = compile("replies.rn", replies)?;
        let mut script = Self { layouts, replies };
        script.reply("test")?;
        Ok(script)
    }

    pub fn reply(&mut self, input: &str) -> Result<String> {
        let value = budget::with(
            20_000,
            rune_script::alloc::limit::with(1 << 20, || {
                self.replies.call(["reply"], (input.to_owned(),))
            }),
        )
        .call()?;
        let text: String = rune_script::from_value(value)?;
        ensure!(text.len() <= 8192, "Reply is larger than 8 KiB");
        Ok(text)
    }
}

pub enum Widget {
    Heading(String),
    Text(String),
    Button(String, Action),
    Prompt(String, String),
}

impl Action {
    fn parse(name: &str) -> Result<Self> {
        Ok(match name {
            "swap" => Self::Swap,
            "new" => Self::New,
            "reset" => Self::Reset,
            _ => bail!("Unknown action: {name}"),
        })
    }
}

fn panel(name: &str, code: &str) -> Result<Vec<Widget>> {
    let mut vm = compile(name, code)?;
    let value = budget::with(
        20_000,
        rune_script::alloc::limit::with(1 << 20, || vm.call(["panel"], ())),
    )
    .call()?;
    let items: Vec<(String, String, String)> = rune_script::from_value(value)?;
    ensure!(items.len() <= 16, "Too many widgets in {name}");
    items
        .into_iter()
        .map(|(kind, label, arg)| {
            ensure!(
                label.len() <= 128 && arg.len() <= 512,
                "Panel text too long"
            );
            Ok(match kind.as_str() {
                "text" => Widget::Text(label),
                "heading" => Widget::Heading(label),
                "prompt" => Widget::Prompt(label, arg),
                "button" => Widget::Button(label, Action::parse(&arg)?),
                _ => bail!("Unknown widget: {kind}"),
            })
        })
        .collect()
}

#[derive(Default)]
pub struct Panels {
    pub views: std::collections::BTreeMap<String, Vec<Widget>>,
    sources: Option<std::collections::BTreeMap<String, String>>,
    pub error: Option<String>,
}

impl Panels {
    pub fn refresh(&mut self, dir: &std::path::Path) -> bool {
        let files = match Self::read(dir) {
            Ok(files) => files,
            Err(e) => {
                self.sources = None;
                let error = Some(e.to_string());
                let changed = self.error != error;
                self.error = error;
                return changed;
            }
        };
        // Cache failed inputs too. Retry when the next edit arrives.
        if self.sources.as_ref() == Some(&files) {
            return false;
        }
        let mut views = std::collections::BTreeMap::new();
        for (name, code) in &files {
            match panel(name, code) {
                Ok(items) => {
                    views.insert(name.clone(), items);
                }
                Err(e) => {
                    self.error = Some(format!("{name}: {e:#}"));
                    self.sources = Some(files);
                    return true;
                }
            }
        }
        self.sources = Some(files);
        self.views = views;
        self.error = None;
        true
    }

    fn read(dir: &std::path::Path) -> Result<std::collections::BTreeMap<String, String>> {
        let mut files = std::collections::BTreeMap::new();
        if dir.try_exists()? {
            for entry in std::fs::read_dir(dir)? {
                let entry = entry?;
                let path = entry.path();
                if path.extension().is_none_or(|e| e != "rn") || !entry.file_type()?.is_file() {
                    continue;
                }
                let name = entry
                    .file_name()
                    .into_string()
                    .map_err(|_| anyhow::anyhow!("Expected UTF-8 panel name"))?;
                ensure!(entry.metadata()?.len() <= 16_384, "{name} exceeds 16 KiB");
                files.insert(name, std::fs::read_to_string(path)?);
            }
        }
        Ok(files)
    }
}
