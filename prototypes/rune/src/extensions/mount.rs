use super::{BUNDLED, Package, catalog};
use anyhow::{Context, Result};
use rune_ui::Waker;
use saturn_rune::{ScriptChanges, ui::Node};
use std::{path::Path, sync::mpsc, time::Duration};

struct Watch {
    // Drop this sender when disabling a bar, even if its script never changes.
    _stop: mpsc::Sender<()>,
    updates: mpsc::Receiver<Update>,
}

enum Update {
    Valid(Node),
    Invalid(String),
    Unavailable(String),
}

pub(super) struct Mount {
    pub package: Package,
    pub node: Option<Node>,
    pub issue: Option<String>,
    watch: Option<Watch>,
}

pub(crate) fn compile_bar(code: &str) -> Result<Node> {
    let node = saturn_rune::ui::compile_bar(code)?;
    crate::layout::validate_icons(&node)?;
    Ok(node)
}

fn read(changes: &mut ScriptChanges, root: &Path, pkg: &Package, force: bool) -> Option<Update> {
    let source = || catalog::source(root, BUNDLED, pkg).map(Some);
    // A syntax error keeps the previous bar. When a package disappears or
    // changes identity, stop displaying it until its approval matches again.
    let result = changes.poll(force, source, |code| Ok(compile_bar(code)))?;
    Some(match result {
        Ok(Some(Ok(node))) => Update::Valid(node),
        Ok(Some(Err(e))) => Update::Invalid(format!("{e:#}")),
        Err(e) => Update::Unavailable(format!("{e:#}")),
        Ok(None) => Update::Unavailable("Missing ui.rn".into()),
    })
}

impl Mount {
    pub fn new(package: &Package, root: &Path, wake: Option<&Waker>) -> Result<Self> {
        let mut mount = Self {
            package: package.clone(),
            node: None,
            issue: None,
            watch: None,
        };
        if package.builtin {
            let code = BUNDLED
                .iter()
                .find(|(id, _, _)| *id == package.id)
                .context("Missing bundled extension")?
                .2;
            mount.node = Some(compile_bar(code)?);
            return Ok(mount);
        }
        let mut changes = ScriptChanges::default();
        let initial = read(&mut changes, root, package, true)
            .context("The plugin changed during activation. Try again.")?;
        mount.apply(initial);
        if let Some(wake) = wake {
            let (wake, root, package) = (wake.clone(), root.to_owned(), package.clone());
            let (stop, closed) = mpsc::channel();
            let (send, updates) = mpsc::sync_channel(1);
            std::thread::Builder::new()
                .name(format!("saturn-ui-{}", package.id))
                .spawn(move || {
                    while closed.recv_timeout(Duration::from_millis(160))
                        == Err(mpsc::RecvTimeoutError::Timeout)
                    {
                        if let Some(update) = read(&mut changes, &root, &package, false) {
                            if send.send(update).is_err() {
                                break;
                            }
                            wake();
                        }
                    }
                })?;
            mount.watch = Some(Watch {
                _stop: stop,
                updates,
            });
        }
        Ok(mount)
    }

    fn apply(&mut self, update: Update) {
        match update {
            Update::Valid(node) => {
                self.node = Some(node);
                self.issue = None;
            }
            Update::Invalid(error) => self.issue = Some(error),
            Update::Unavailable(error) => {
                self.node = None;
                self.issue = Some(error);
            }
        }
    }

    pub fn poll(&mut self) -> bool {
        let Some(update) = self
            .watch
            .as_ref()
            .and_then(|watch| watch.updates.try_recv().ok())
        else {
            return false;
        };
        self.apply(update);
        true
    }
}
