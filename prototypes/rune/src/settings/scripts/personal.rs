//! Desktop-only consent for the local ui.rn. A live window with an
//! explicit layout (or --bundled) never offers or consults this preference.
use super::*;

fn switch(s: &mut State, enable: bool, tx: &mut Tx) -> Result<()> {
    let path = s
        .settings
        .personal
        .as_ref()
        .context("No personal layout in this window")?;
    let target = enable.then(|| path.clone());
    let source = target.as_deref().map(read).transpose()?.flatten();
    let watcher = if let Some(path) = &target {
        let wake = s
            .settings
            .layout_wake
            .clone()
            .context("Layout watcher unavailable")?;
        Some(Watcher::new(
            path.clone(),
            ProjectFile::new(path.clone()),
            wake,
        )?)
    } else {
        None
    };
    // Update the working window only after persistence succeeds. The layout
    // file itself is written only through the usual explicit save operation.
    s.extensions.prefer_layout(target.as_deref())?;
    s.settings.path = target;
    s.watcher = watcher;
    let draft = &mut s.settings.script;
    if enable && source.is_none() && draft.is_dirty() {
        // The user may already be previewing a custom draft. Leave it ready
        // to save, and never overwrite a file created by another editor.
        draft.original = None;
        draft.error = None;
    } else {
        draft.set_source(source);
        reload(s, tx);
    }
    tx.focus_when_shown("settings-source", false);
    Ok(())
}

pub(super) fn panel(s: &State, path: &Path, compact: bool) -> El {
    let t = &s.theme;
    let personal = s.settings.path.is_some();
    let mut summary = col()
        .gap(4.)
        .child(label("Personal layout", 14., 600., t.text))
        .child(mono(paths::tildify(&path.to_string_lossy()), 12., t.muted).wrap_anywhere());
    let action = controls::pill(
        t,
        "script-personal",
        if personal {
            "Use bundled"
        } else {
            "Use personal file"
        },
        !personal,
    )
    .radius(8.)
    .on_press(move |s: &mut State, tx: &mut Tx| {
        if let Err(e) = switch(s, !personal, tx) {
            s.settings.script.error = Some(format!("Couldn’t switch layout. {e:#}"));
        }
    });
    let text = if personal {
        "Saturn watches this file in live mode. Switching back keeps the file on disk."
    } else {
        "Trust this layout and future edits in live mode. Save layout creates the file. Daemon scripts stay unchanged."
    };
    let mut head = if compact {
        summary = summary.w_full();
        col().gap(9.)
    } else {
        summary = summary.w(0.).min_w(0.).grow(1.);
        row().gap(12.).center_y()
    };
    head = head.w_full().child(summary).child(action);
    controls::group(t)
        .key("script-personal-panel")
        .child(head)
        .child(label(text, 13., 400., t.muted).wrap())
}
