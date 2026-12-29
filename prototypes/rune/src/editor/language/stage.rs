//! Fetch unopened targets through the normal editor read path. Nothing gets
//! written until the complete proposal is validated and the user applies it.
use super::*;

pub(super) struct Staged {
    changes: Changes,
    missing: BTreeSet<String>,
    files: Vec<FileEdits>,
    token: u64,
}

fn translate(pane: &Pane, path: &str, raw: &edits::RawEdits) -> Result<FileEdits> {
    let b = pane
        .tabs
        .iter()
        .find(|b| b.path == path)
        .context("A target file was closed")?;
    ensure!(
        !b.recovery_pending(),
        "Resolve the unsaved draft in {path} before applying changes"
    );
    if let Some(requested) = raw.version {
        let version = pane
            .language
            .server
            .as_ref()
            .and_then(|server| server.open.get(path))
            .context("The referenced document is not open in the language server")?;
        ensure!(
            version.server_version == requested
                && version.document == b.doc.id
                && version.version == b.doc.version,
            "Stale edit for {path}"
        );
    }
    let changes = Lines::new(&b.text.text).translate(&raw.edits)?;
    Ok(FileEdits::for_buffer(b, changes))
}

pub(super) fn start(s: &mut State, changes: Changes, tx: &mut Tx) -> Result<()> {
    let token = s.sequence;
    let journal = journal_owner(s);
    let pane = &mut s.editor.pane;
    ensure!(
        pane.language.staged.is_none() && !pane.busy,
        "An editor request is already in progress"
    );
    let mut missing = BTreeSet::new();
    let mut files = vec![];
    for (path, raw) in &changes {
        if pane.tabs.iter().any(|b| &b.path == path) {
            files.push(translate(pane, path, raw)?);
        } else {
            ensure!(
                raw.version.is_none(),
                "Cannot edit a closed version of {path}"
            );
            missing.insert(path.clone());
        }
    }
    if missing.is_empty() {
        return preview(pane, files, tx);
    }
    pane.language.staged = Some(Staged {
        changes,
        missing: missing.clone(),
        files,
        token,
    });
    for path in missing {
        let journal = journal.clone();
        request(
            s,
            "editor.read",
            json!({"path":path}),
            tx,
            move |pane, response, live, tx| {
                if !pane
                    .language
                    .staged
                    .as_ref()
                    .is_some_and(|stage| stage.token == token)
                {
                    return;
                }
                let mut stage = pane.language.staged.take().unwrap();
                let result = (|| -> Result<()> {
                    ensure!(live, "Session changed while loading the preview");
                    let value = response.map_err(anyhow::Error::msg)?;
                    pane.add_buffer(path.clone(), &value, journal.as_ref())
                        .context("Unable to load edit target")?;
                    stage
                        .files
                        .push(translate(pane, &path, &stage.changes[&path])?);
                    stage.missing.remove(&path);
                    if stage.missing.is_empty() {
                        preview(pane, stage.files, tx)?;
                    } else {
                        pane.language.staged = Some(stage);
                    }
                    Ok(())
                })();
                if let Err(e) = result {
                    pane.error = Some(format!("{e:#}"));
                }
            },
        );
    }
    Ok(())
}
