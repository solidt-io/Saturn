//! The document tree is shared by the standalone app and Saturn. Navigate
//! the displayed order, including collapsed branches and server-side filters.
use super::*;

fn reveal(d: &mut Library, id: u64, tx: &mut Tx) {
    d.sidebar = true;
    tx.focus_when_shown_and_reveal(format!("doc-open-{id}"), true);
}

pub(super) fn focus_first(d: &mut Library, tx: &mut Tx) {
    if let Some((entry, _, _)) = ui::visible(d).first() {
        let id = entry.id;
        reveal(d, id, tx);
    }
}

pub(super) fn submit_search(s: &mut State, tx: &mut Tx) {
    if current(s).search.is_composing() {
        return;
    }
    let d = current(s);
    if d.search.text.trim().is_empty() {
        d.reset_search();
        focus_first(d, tx);
    } else if d.results.is_some() && d.pending.is_none() {
        focus_first(d, tx);
    } else if !d.pending_write {
        d.focus_results = d.search.text.trim().len() <= 512;
        search(s, tx);
    }
}

pub(super) fn command(s: &mut State, action: &str, tx: &mut Tx) -> bool {
    let d = current(s);
    if d.dialog.is_some() || d.pending_write {
        return false;
    }
    match action {
        "doc.create" => navigate(s, Target::Create(Page::default()), tx),
        "doc.tasks" => navigate(s, Target::Back(None), tx),
        "doc.search" | "nav.search" => {
            d.sidebar = true;
            tx.focus_when_shown_and_reveal("doc-search", false);
        }
        "doc.edit" | "nav.insert" => {
            if d.page.is_some() && (!d.historical() || d.mode != Mode::Read) {
                d.sidebar = false;
                d.mode = Mode::Write;
                tx.focus_when_shown_and_reveal("doc-body", false);
            } else if d.page.is_none() {
                focus_first(d, tx);
            }
        }
        "nav.first" | "nav.last" | "nav.next" | "nav.previous" | "nav.left" | "nav.right"
        | "nav.open" => {
            let rows = ui::visible(d);
            if rows.is_empty() {
                return true;
            }
            let cursor = tx
                .focused()
                .and_then(|k| k.strip_prefix("doc-open-"))
                .and_then(|k| k.parse().ok())
                .or_else(|| d.page.as_ref().map(|p| p.id));
            let pos = rows
                .iter()
                .position(|(entry, _, _)| Some(entry.id) == cursor);
            let end = rows.len() - 1;
            let index = match action {
                "nav.first" => 0,
                "nav.last" => end,
                "nav.previous" => pos.map_or(end, |i| i.saturating_sub(1)),
                "nav.next" => pos.map_or(0, |i| (i + 1).min(end)),
                _ => pos.unwrap_or(0),
            };
            let (entry, _, children) = rows[index];
            let mut id = entry.id;
            if action == "nav.open" {
                navigate(s, Target::Read(id, None), tx);
                return true;
            }
            let parent = entry
                .parent
                .filter(|parent| rows.iter().any(|(e, _, _)| e.id == *parent));
            let child = rows
                .get(index + 1)
                .map(|(e, _, _)| *e)
                .filter(|e| e.parent == Some(id))
                .map(|e| e.id);
            if action == "nav.left" {
                if !children || !d.folded.insert(id) {
                    id = parent.unwrap_or(id);
                }
            } else if action == "nav.right" && children && !d.folded.remove(&id) {
                id = child.unwrap_or(id);
            }
            reveal(d, id, tx);
        }
        _ => return false,
    }
    true
}

pub(super) fn key(s: &mut State, event: &KeyEvent, tx: &mut Tx) -> bool {
    let mods = event.mods;
    if mods.ctrl
        || mods.alt
        || mods.cmd
        || mods.logo
        || tx.text_focused()
        || tx.text_selection().is_some()
    {
        return false;
    }
    let first = current(s).first_g.take();
    let Key::Text(text) = &event.key else {
        return false;
    };
    let action = match text.as_str() {
        "/" => "doc.search",
        "i" => "doc.edit",
        "c" => "doc.create",
        "t" => "doc.tasks",
        "j" => "nav.next",
        "k" => "nav.previous",
        "h" => "nav.left",
        "l" => "nav.right",
        "G" => "nav.last",
        "g" if mods.shift => "nav.last",
        "g" if first.is_some_and(|deadline| tx.clock() < deadline) => "nav.first",
        "g" => {
            current(s).first_g = Some(tx.clock() + 1.);
            return true;
        }
        _ => return false,
    };
    command(s, action, tx)
}
