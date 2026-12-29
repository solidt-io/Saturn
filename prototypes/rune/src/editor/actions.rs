//! Public bridges to the same worker used by modal input. UI actions resolve
//! the approved command at the time of the gesture, never when loading ui.rn.
use super::*;
use saturn_rune::editor::{ACTION_PREFIX, action_id};

pub(crate) fn code_focused(tx: &Tx) -> bool {
    tx.focus_within(CODE) || tx.focus_within(SECONDARY)
}

pub(crate) fn catalog(s: &State) -> impl Iterator<Item = (String, &str)> {
    s.editor
        .scripts
        .iter()
        .flat_map(|host| host.registry.commands.iter())
        .map(|(id, label)| (format!("{ACTION_PREFIX}{id}"), label.as_str()))
}

pub(crate) fn command_label<'a>(s: &'a State, action: &str) -> Option<&'a str> {
    let id = action_id(action)?;
    s.editor
        .scripts
        .as_ref()?
        .registry
        .commands
        .get(id)
        .map(String::as_str)
}

pub(crate) fn enabled(s: &State, action: &str) -> bool {
    if matches!(action, "editor.runQuery" | "editor.connection") {
        return s.editor.query_available();
    }
    action_id(action).is_none() || command_label(s, action).is_some()
}

pub(crate) fn package_action(
    s: &mut State,
    id: &str,
    origin: &saturn_rune::editor::Origin,
    tx: &mut Tx,
) {
    let active = s
        .editor
        .scripts
        .as_ref()
        .and_then(|host| host.registry.origins.get(id));
    if active != Some(origin) {
        s.notice = Some("The editor command provider changed. Use its current controls.".into());
        return;
    }
    invoke(s, id, tx);
}

pub(super) fn invoke(s: &mut State, id: &str, tx: &mut Tx) {
    if !s
        .editor
        .scripts
        .as_ref()
        .is_some_and(|host| host.registry.commands.contains_key(id))
    {
        s.notice = Some(format!(
            "Editor command {id} is unavailable. Check the active editor plugins."
        ));
        return;
    }
    let visible = s.page.is_empty()
        && !s.ui.home
        && !crate::view::overlay_open(s)
        && crate::view::components::wraps(s, "editor")
        && s.editor.owner.as_ref().is_some_and(|(machine, session)| {
            s.active.as_ref() == Some(session) && s.machine(session) == machine
        })
        && crate::view::panel_keys(s)
            .iter()
            .any(|key| key == saturn_client::panes::EDITOR);
    let pane = &mut s.editor.pane;
    if !visible || pane.current().is_none() {
        s.notice = Some("Show a file in the editor to run this command.".into());
        return;
    }
    if pane.picker.is_some()
        || pane.discard.is_some()
        || pane.language.modal()
        || pane.current().is_some_and(Buffer::recovery_pending)
    {
        s.notice = Some("Finish the open editor prompt first.".into());
        return;
    }
    pane.leader = None;
    if let Some(b) = pane.current_mut() {
        if code_focused(tx) {
            b.activate(tx.focus_within(SECONDARY));
        }
        b.vim.clear_chord();
    }
    pane.focus(tx);
    script::submit(s, script::Intent::command(id));
    tx.request_poll();
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        sync::{Arc, mpsc},
        time::Duration,
    };

    #[test]
    fn package_buttons_never_follow_user_overrides_or_an_active_replacement() -> anyhow::Result<()>
    {
        use saturn_rune::{
            editor::Script,
            package::{Snapshot, resolve},
        };
        let id = "query-tools.explain";
        let installed = Snapshot::bundled(
            "query-tools",
            &[
                (
                    "plugin.toml",
                    include_str!("../../../../examples/rune/extensions/query-tools/plugin.toml"),
                ),
                (
                    "editor.rn",
                    include_str!("../../../../examples/rune/extensions/query-tools/editor.rn"),
                ),
                (
                    "ui.rn",
                    include_str!("../../../../examples/rune/extensions/query-tools/ui.rn"),
                ),
            ],
        )?
        .release()?;
        let source = r#"
            pub fn setup(){editor::command("query-tools.explain","Replacement",run);}
            pub fn run(ctx){editor::edit([(0,0,"new")])}
        "#;
        let replacement = Snapshot::bundled(
            "mine",
            &[
                (
                    "plugin.toml",
                    r#"api=1
id="mine"
name="Mine"
version="1.0.0"
replaces=["query-tools"]
grants=["editor.read","editor.write"]
[entry]
editor="editor.rn"
"#,
                ),
                ("editor.rn", source),
            ],
        )?
        .release()?;
        let mut approved = default_packages()?;
        let plan = resolve([
            &approved[0].0.manifest,
            &installed.manifest,
            &replacement.manifest,
        ])?;
        assert_eq!(plan.replaced["query-tools"], "mine");
        approved.push((installed.clone(), installed.manifest.grants.clone()));
        let mut s = State::from_options(crate::Options {
            bundled: true,
            ..Default::default()
        });
        let mut tx = Tx::default();
        s.drain(&mut tx);
        let (wake, ready) = mpsc::channel();
        s.editor.scripts = Some(script::Host::new(
            None,
            Arc::new(move || {
                let _ = wake.send(());
            }),
            approved,
        )?);
        ready.recv_timeout(Duration::from_secs(5))?;
        script::tick(&mut s, 1., &mut tx);
        let reg = &s.editor.scripts.as_ref().unwrap().registry;
        let old = reg.origins[id].clone();
        let personal = Script::compile(source)?;
        let local = reg.with_overrides(personal.registry())?;
        assert!(!local.origins.contains_key(id));
        let before = s.editor.pane.current().unwrap().text.text.clone();
        let mut approved = default_packages()?;
        approved.push((replacement.clone(), replacement.manifest.grants.clone()));
        s.editor.set_packages(approved)?;
        ready.recv_timeout(Duration::from_secs(5))?;
        script::tick(&mut s, 2., &mut tx);
        assert_eq!(
            command_label(&s, "editor.command.query-tools.explain"),
            Some("Replacement")
        );
        package_action(&mut s, id, &old, &mut tx);
        assert!(s.notice.take().unwrap().contains("provider changed"));
        let b = s.editor.pane.current().unwrap();
        assert_eq!(b.text.text, before);
        assert!(!b.vim.awaiting);
        // The global palette can invoke the replacement through its current
        // registry. It carries no authority from the previous package.
        invoke(&mut s, id, &mut tx);
        assert!(
            s.editor.pane.current().unwrap().vim.awaiting,
            "{:?}",
            s.notice
        );
        ready.recv_timeout(Duration::from_secs(5))?;
        script::tick(&mut s, 3., &mut tx);
        assert_eq!(
            s.editor.pane.current().unwrap().text.text,
            format!("new{before}")
        );
        Ok(())
    }

    #[test]
    fn disabled_editor_plugins_disappear_immediately_and_stale_controls_cannot_run()
    -> anyhow::Result<()> {
        let mut s = State::from_options(crate::Options {
            bundled: true,
            ..Default::default()
        });
        let mut tx = Tx::default();
        s.drain(&mut tx);
        let (wake, ready) = mpsc::channel();
        s.editor.scripts = Some(script::Host::new(
            None,
            Arc::new(move || {
                let _ = wake.send(());
            }),
            default_packages()?,
        )?);
        ready.recv_timeout(Duration::from_secs(5))?;
        script::tick(&mut s, 1., &mut tx);
        let action = "editor.command.sql.run";
        assert!(enabled(&s, action));
        assert!(enabled(&s, "editor.runQuery"));
        assert!(!enabled(&s, "editor.command.absent"));
        let named = |s: &State, id: &str| {
            crate::commands::catalog(s)
                .iter()
                .any(|(_, _, key)| key == id)
        };
        assert!(named(&s, action));
        let before = s.editor.pane.current().unwrap().text.text.clone();
        let owner = s.editor.owner.take();
        invoke(&mut s, "sql.run", &mut tx);
        assert!(s.notice.take().unwrap().contains("Show a file"));
        s.editor.owner = owner;
        assert!(!s.editor.pane.current().unwrap().vim.awaiting);
        s.editor.pane.discard = Some(0);
        invoke(&mut s, "sql.run", &mut tx);
        assert!(!s.editor.pane.current().unwrap().vim.awaiting);
        s.editor.pane.discard = None;
        s.editor.set_packages(vec![])?;
        assert!(!enabled(&s, action));
        assert!(!named(&s, action) && !named(&s, "editor.runQuery"));
        assert!(!named(&s, "editor.connection"));
        assert!(super::super::action(&mut s, action, &mut tx));
        assert!(s.notice.take().unwrap().contains("unavailable"));
        assert_eq!(s.editor.pane.current().unwrap().text.text, before);
        assert!(!s.editor.pane.database.visible);
        Ok(())
    }
}
