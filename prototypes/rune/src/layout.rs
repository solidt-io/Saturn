//! Compile user scripts outside the renderer. Only a complete validated
//! tree and its presentation values cross to the window thread.
use crate::{Appearance, commands::Binding, icons};
use anyhow::{Context as _, Result, anyhow, ensure};
use rune_ui::Waker;
use saturn_rune::{
    ProjectFile,
    ui::{self, Control, Node},
};
use std::{
    path::PathBuf,
    sync::mpsc::{self, Receiver, RecvTimeoutError, Sender},
    thread,
    time::Duration,
};

pub const DEFAULT: &str = include_str!("../ui.rn");
pub const MINIMAL:&str=include_str!("../../../examples/rune/profiles/minimal/ui.rn");

#[derive(Debug, PartialEq)]
pub struct Scene {
    pub root: Node,
    pub components:std::collections::BTreeMap<String,ui::Component>,
    pub fallbacks:Vec<String>,
    pub theme: Appearance,
    pub nav: Vec<Control>,
    pub tools: Vec<Control>,
    pub bindings: Vec<Binding>,
}

pub(crate) fn validate_icons(node: &Node) -> Result<()> {
    match node {
        Node::Row(nodes) | Node::Column(nodes) => {
            for child in nodes {
                validate_icons(child)?;
            }
        }
        Node::Width(_, child) => validate_icons(child)?,
        Node::Widget(w)=>{for child in w.children(){validate_icons(child)?;}}
        Node::Icon(name) | Node::StatusItem { icon: name, .. } if !name.is_empty() => ensure!(
            icons::lookup(name).is_some(),
            "ui.rn: Unknown icon {name:?}"
        ),
        _ => {}
    }
    Ok(())
}

impl Scene {
    pub fn compile(source: &str) -> Result<Self> {
        Self::compile_with(source,&mut saturn_rune::Modules::default())
    }
    pub fn compile_with(source:&str, modules:&mut saturn_rune::Modules)->Result<Self> {
        let layout = ui::compile_with(source,modules)?;
        validate_icons(&layout.root)?;
        for component in layout.components.values(){
            if let Some(node)=&component.content{validate_icons(node)?;}
        }
        for (icon, _, _) in layout.nav.iter().chain(&layout.tools) {
            ensure!(
                icons::lookup(icon).is_some(),
                "ui.rn: Unknown icon {icon:?}"
            );
        }
        let bindings = layout
            .bindings
            .iter()
            .map(|(key, action)| {
                let b=Binding::parse(key,action)?;
                let origin=if source==DEFAULT {"Bundled ui.rn".to_string()} else {
                    let line=source.lines().position(|l|l.to_ascii_lowercase().contains(&format!("\"{key}\"").to_ascii_lowercase()));
                    line.map_or_else(||"ui.rn".into(),|n|format!("ui.rn:{}",n+1))
                };
                Ok(b.origin(&origin))
            })
            .collect::<Result<Vec<_>>>()?;
        for (index, binding) in bindings.iter().enumerate() {
            if let Some(first) = bindings[..index]
                .iter()
                .find(|other| other.conflicts(binding))
            {
                anyhow::bail!(
                    "ui.rn: {} conflicts with {} on this platform",
                    binding.hint,
                    first.hint
                );
            }
        }
        let theme = Appearance::default()
            .with_overrides(layout.colors, layout.sizes, layout.labels)
            .map_err(|e| anyhow!("ui.rn: {e}"))?;
        Ok(Self {
            root: layout.root,
            components:layout.components,
            fallbacks:layout.fallbacks,
            theme,
            nav: layout.nav,
            tools: layout.tools,
            bindings,
        })
    }

    pub fn bundled() -> Self {
        Self::from_snapshot(DEFAULT)
    }

    fn from_snapshot(source: &str) -> Self {
        // A developer can rebuild while the checkout's ui.rn is midway
        // through an edit. Always keep a way to repair it from the window.
        Self::compile(source).unwrap_or_else(|error| {
            eprintln!("Failed to load the embedded ui.rn: {error:#}");
            Self::compile(
                r#"pub fn layout() {
                ui::bind("mod+shift+r", "reload");
                ui::column([
                    ui::row([
                        ui::text("Recovery layout"),
                        ui::button("Edit ui.rn", "settings:layout"),
                        ui::button("Reload", "reload"),
                    ]),
                    ui::row([ui::width(270, ui::slot("sidebar")), ui::slot("chat")]),
                ])
            }"#,
            )
            .expect("built-in recovery layout")
        })
    }
}

/// Keep the editor and rendered layout on the same validated file revision.
pub struct Snapshot {
    pub scene: Scene,
    pub source: Option<String>,
}

impl Snapshot {
    pub fn bundled() -> Self {
        Self {
            scene: Scene::bundled(),
            source: None,
        }
    }

    pub fn profile(name:Option<&str>)->Result<Self>{
        if name==Some("minimal"){
            Ok(Self{scene:Scene::compile(MINIMAL)?,source:Some(MINIMAL.to_owned())})
        }else{Ok(Self::bundled())}
    }

    pub fn poll(file: &mut ProjectFile, force: bool) -> Option<Result<Self>> {
        file.poll(force, |code,modules| {
            Ok(Self {
                scene: Scene::compile_with(code,modules)?,
                source: Some(code.to_owned()),
            })
        })
        .map(|r| r.map(|snapshot| snapshot.unwrap_or_else(Self::bundled)))
    }
}

pub struct Watcher {
    force: Sender<u64>,
    generation: u64,
    changes: Receiver<(u64, Result<Snapshot>)>,
}

impl Watcher {
    pub fn new(path: PathBuf, mut file: ProjectFile, wake: Waker) -> Result<Self> {
        let (force, requests) = mpsc::channel();
        let (tx, changes) = mpsc::sync_channel(1);
        thread::Builder::new()
            .name("saturn-ui-rune".into())
            .spawn(move || {
                let mut generation = 0;
                loop {
                    let force = match requests.recv_timeout(Duration::from_millis(55)) {
                        Ok(id) => {
                            generation = requests.try_iter().last().unwrap_or(id);
                            true
                        }
                        Err(RecvTimeoutError::Disconnected) => return,
                        Err(RecvTimeoutError::Timeout) => false,
                    };
                    if let Some(result) = Snapshot::poll(&mut file, force) {
                        let result = result.with_context(|| path.display().to_string());
                        if tx.send((generation, result)).is_err() {
                            return;
                        }
                        wake();
                    }
                }
            })?;
        Ok(Self {
            force,
            generation: 0,
            changes,
        })
    }

    /// A preview, save or explicit restore supersedes builds still in flight.
    pub fn reload(&mut self) -> bool {
        self.generation = self.generation.wrapping_add(1);
        self.force.send(self.generation).is_ok()
    }

    pub fn next_change(&self) -> Option<Result<Snapshot>> {
        self.changes
            .try_iter()
            .find_map(|(generation, result)| (generation == self.generation).then_some(result))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use saturn_rune::ui::{Action, Slot};

    #[test]
    fn a_queued_failure_cannot_override_a_newer_restore() {
        let (force, requests) = mpsc::channel();
        let (tx, changes) = mpsc::channel();
        let mut watcher = Watcher {
            force,
            generation: 0,
            changes,
        };
        tx.send((0, Err(anyhow!("obsolete build")))).unwrap();
        assert!(watcher.reload());
        let generation = requests.try_recv().unwrap();
        tx.send((generation, Ok(Snapshot::bundled()))).unwrap();
        assert!(watcher.next_change().unwrap().is_ok());
        assert!(watcher.next_change().is_none());
    }

    #[test]
    fn embedded_snapshot_errors_still_leave_an_editor_and_reload_button() {
        let scene = Scene::from_snapshot("pub fn layout() {");
        assert!(scene.root.has_slot(Slot::Chat));
        assert!(
            scene
                .root
                .has_action(Action::Workspace("settings:layout".into()))
        );
        assert!(scene.root.has_action(Action::Reload));
        assert!(Scene::compile(DEFAULT).is_ok());
    }
}
