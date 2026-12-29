//! Window capture runs before a modal traps keyboard events. Move focus only
//! within a known, active dialog. Individual dialogs still own every action,
//! including Return, save, Escape and destructive confirmations.
use super::*;

#[derive(Default)]
pub(super) struct Dialog {
    input: Option<(String, String)>,
    first: Option<(String, f64)>,
}

fn scope(tx: &Tx) -> Option<&str> {
    // The palette, recent switcher, code pickers and drawing canvases have
    // their own keyboard models. Don't capture their input.
    tx.focused_path()?.rsplit('/').find(|k| {
        matches!(
            *k,
            "dialog"
                | "action-menu"
                | "task-edit"
                | "task-history-view"
                | "issue-edit"
                | "doc-dialog"
                | "reviewer-dialog"
                | "review-repositories"
                | "review-confirm"
                | "bot-editor"
                | "bot-confirm"
                | "wiki-confirm"
                | "placement-review"
                | "compare-review"
                | "environments-dialog"
                | "rail-dialog"
                | "rail-row-layout"
                | "workers-dialog"
                | "usage-chooser"
                | "thread-link-review"
                | "checkpoint-review"
                | "handoff-review"
                | "prompt-stash"
                | "markdown-run-dialog"
                | "browser-menu"
                | "browser-review"
                | "editor-recovery"
                | "editor-discard"
                | "editor-language-dialog"
        )
    })
}

enum Destination {
    Move(Motion),
    Input(Option<String>),
    Search,
}

pub(in crate::commands) fn capture(s: &mut State, ev: &KeyEvent, tx: &mut Tx) -> bool {
    let Some(scope) = scope(tx) else {
        s.commands.navigation.dialog = Dialog::default();
        if s.commands.navigation.help == Some(KeyArea::Dialog) {
            s.commands.navigation.help = None;
        }
        return false;
    };
    let leave = s.commands.binding(ev, tx) == Some("nav.normal");
    let nav = &mut s.commands.navigation;
    if nav.help == Some(KeyArea::Dialog) {
        nav.help = None;
        if ev.key == Key::Escape || ev.key == Key::Text("?".into()) {
            return true;
        }
    }
    let prior = nav.dialog.first.take();
    let resume = |d: &mut Dialog| {
        Destination::Input(
            d.input
                .take()
                .filter(|(k, _)| k == scope)
                .map(|(_, key)| key),
        )
    };
    let destination = if leave && tx.text_focused() {
        nav.dialog.input = tx.focused().map(|key| (scope.to_owned(), key.to_owned()));
        Destination::Move(Motion::First)
    } else if leave {
        resume(&mut nav.dialog)
    } else {
        if tx.text_focused()
            || !s.commands.normal_keys
            || tx.text_selection().is_some()
            || ev.mods.ctrl
            || ev.mods.cmd
            || ev.mods.alt
            || ev.mods.logo
        {
            return false;
        }
        let Key::Text(key) = &ev.key else {
            return false;
        };
        match key.as_str() {
            "?" => {
                nav.help = Some(KeyArea::Dialog);
                return true;
            }
            "i" => resume(&mut nav.dialog),
            "/" => Destination::Search,
            "j" | "l" if !ev.mods.shift => Destination::Move(Motion::Next),
            "k" | "h" if !ev.mods.shift => Destination::Move(Motion::Previous),
            "G" | "g" if ev.mods.shift || key == "G" => Destination::Move(Motion::Last),
            "g" if prior.is_some_and(|(k, t)| k == scope && t > tx.clock()) => {
                Destination::Move(Motion::First)
            }
            "g" => {
                nav.dialog.first = Some((scope.into(), tx.clock() + 1.));
                return true;
            }
            _ => return false,
        }
    };
    let scope = scope.to_owned();
    tx.read_elements(move |_: &mut State, elements, tx| {
        let Some(host) = elements.iter().find(|e| {
            e.key.as_ref() == Some(&scope)
                && !e.inert
                && !e.disabled
                && !e.exiting
                && matches!(e.role, "dialog" | "menu" | "alertdialog")
        }) else {
            return;
        };
        let prefix = format!("{}/", host.path);
        let mut rows = elements.iter().filter(|e| {
            e.focusable
                && e.key.is_some()
                && !e.inert
                && !e.disabled
                && !e.exiting
                && e.path.starts_with(&prefix)
        });
        let input = |role: &str| matches!(role, "textbox" | "searchbox" | "combobox" | "input");
        let target = match destination {
            Destination::Move(motion) => {
                let buttons: Vec<_> = rows.filter(|e| !input(e.role)).collect();
                let active = buttons.iter().position(|e| e.focused);
                motion.index(active, buttons.len()).map(|i| buttons[i])
            }
            Destination::Input(last) => {
                rows.filter(|e| input(e.role)).min_by_key(|e| e.key != last)
            }
            Destination::Search => rows.find(|e| {
                input(e.role)
                    && (e.role == "searchbox"
                        || e.key
                            .as_ref()
                            .is_some_and(|k| k.contains("search") || k.contains("filter")))
            }),
        };
        if let Some(e) = target
            && let Some(key) = &e.key
        {
            tx.focus_in_and_reveal(scope, key, !input(e.role));
        }
    });
    true
}
