//! Selection, search and quote drafts belong to a conversation. Markdown
//! maps source bytes to its own shaped text. No flattened transcript or
//! hidden prompt text is exposed to the UI.
use super::*;
use rune_kit_core::markdown::{Case, Highlight, Markdown, Rendered, find_with_transform};
use rune_kit_core::search::Fold;
use rune_ui::{Key, KeyEvent, TextSelection, text::TextHighlight};
use std::ops::Range;

#[path = "citations.rs"]
mod citations;
#[path = "search.rs"]
mod search;

pub(super) use citations::{Citation, compose, drafts, restore, save};
pub(crate) use citations::{Pending, Saved, valid};
pub(super) use search::{Part, bar, decorate, plain, refresh};
pub(crate) use search::{available, key, open};

const CURRENT: &str = "conversation-active";
const ROOT: &str = "chat-conversation";

#[derive(Default)]
pub(super) struct Tools {
    find: Option<search::Search>,
    selection: Option<Selection>,
    spot: Option<Spot>,
}

#[derive(Clone, Debug)]
struct Spot {
    message: String,
    ranges: Vec<Range<usize>>,
}

pub(super) fn reveals(s: &State, id: &str) -> bool {
    if s.chat.range.cursor.as_deref()==Some(id) {return true;}
    s.chat
        .conversation
        .spot
        .as_ref()
        .is_some_and(|spot| spot.message == id)
}

pub(super) fn within(s: &State, items: &[Item]) -> bool {
    if s.chat.range.cursor.as_deref().is_some_and(|id|items.iter().any(|entry|entry.id()==id)) {return true;}
    s.chat
        .conversation
        .spot
        .as_ref()
        .is_some_and(|spot| items.iter().any(|entry| entry.id() == spot.message))
}

fn show(s: &mut State, spot: Option<Spot>, tx: &mut Tx) {
    s.chat.conversation.spot = spot;
    if let Some(spot) = &s.chat.conversation.spot
        && let Some(thread) = current(s)
        && let Some(row) = timeline::row_for(s, thread, &spot.message)
    {
        tx.release_stick_bottom(LOG);
        // A short hit should sit near the top, with the following messages
        // still visible. Long replies and nested tool outputs need the
        // matching occurrence itself revealed in all their viewports.
        let short=thread.items.iter().find(|it|it.id()==spot.message)
            .is_some_and(|it|matches!(it,Item::User{text,..}|Item::Assistant{text,..}|Item::Notice{text,..} if text.len()<240 && text.lines().count()<4));
        if short {
            tx.scroll_key_to(row, 24.);
        } else {
            tx.scroll_center_highlight_in_instant(LOG, row, CURRENT);
        }
    }
    tx.instant();
}

struct Selection {
    id: String,
    text: String,
    cite: Option<citations::Selector>,
    backward: bool,
}

fn select(s: &mut State, id: &str, selection: &TextSelection) -> Option<Selection> {
    let thread = current(s)?;
    let value = selection.text().trim();
    if value.is_empty() || selection.truncated() {
        return None;
    }
    let cite = citations::selector(thread, id, selection);
    Some(Selection {
        id: id.into(),
        text: value.into(),
        cite,
        backward: selection.backward(),
    })
}

pub(super) fn watch(el: El, id: &str) -> El {
    let id = id.to_string();
    el.on_selection_change(move |s: &mut State, change, _| {
        if change.dragging() || change.cleared() {
            if s.chat
                .conversation
                .selection
                .as_ref()
                .is_some_and(|v| v.id == id)
            {
                s.chat.conversation.selection = None;
            }
        } else if let Some(selection) = change.selection() {
            s.chat.conversation.selection = select(s, &id, selection);
        }
    })
}

fn quote(value: &str) -> String {
    value
        .trim()
        .split('\n')
        .map(|line| format!("> {line}"))
        .collect::<Vec<_>>()
        .join("\n")
}

fn pick(s: &mut State, which: &str, tx: &mut Tx) {
    let Some(sel) = s.chat.conversation.selection.take() else {
        return;
    };
    if !current(s).is_some_and(|t| t.items.iter().any(|item| item.id() == sel.id)) {
        return;
    }
    tx.clear_text_selection();
    match which {
        "cite" => {
            if let Some(source) = sel.cite {
                citations::add(s, source, tx);
            }
        }
        "quote" => insert(s, &format!("{}\n", quote(&sel.text)), tx),
        "side" => s.dispatch(&format!("side_chat:{}\n", quote(&sel.text)), tx),
        "copy" => tx.copy(&sel.text),
        _ => {}
    }
}

/// Keep the bar inside the active conversation when a dock, side chat,
/// virtualized row or nested scroll viewport moves. A toolbar press must
/// not release the text selection before the action reads it.
pub(super) fn toolbar(s: &State, cx: &Cx<State>) -> Option<El> {
    let selection = s.chat.conversation.selection.as_ref()?;
    let [left, top, width, height] = cx.layout(ROOT)?;
    let [x, y, w, h] = cx.layout(LOG)?;
    let rects = cx.selection_rects();
    let mut visible = rects
        .iter()
        .filter(|[a, b, c, d]| *a < x + w && *b < y + h && a + c > x && b + d > y);
    let anchor = if selection.backward {
        visible.next()
    } else {
        visible.next_back()
    }?;
    let t = &s.theme;
    let compact = width < 300.;
    let with_cite = selection.cite.is_some();
    let bar_w = if compact {
        140.
    } else if with_cite {
        282.
    } else {
        238.
    };
    let bar_h = 36.;
    let px = (anchor[0] - left - 12.).clamp(0., (width - bar_w).max(0.));
    let above = anchor[1] - top - bar_h - 6.;
    let py = if above > y - top {
        above
    } else {
        (anchor[1] + anchor[3] - top + 6.)
            .min(height - bar_h)
            .max(0.)
    };
    let button = |which: &'static str, name: &'static str, glyph: &str| {
        let key = format!("chat-selection-{which}");
        let button = if compact {
            tool(key, glyph, name, 14., t)
        } else {
            super::button(key, name, t).child(label(name, t.small_font, 500., t.text))
        };
        button.on_press(move |s: &mut State, tx: &mut Tx| pick(s, which, tx))
    };
    let mut bar = row()
        .key("chat-selection")
        .label("Selected text")
        .role("toolbar")
        .keeps_text_selection()
        .absolute(px, py)
        .max_w(width)
        .h(bar_h)
        .padding(4.)
        .radius(9.)
        .center_y()
        .gap(2.)
        .fill(c(t.elevated))
        .border(1., c(t.border));
    if with_cite {
        bar = bar.child(button("cite", "Cite", "pencil"));
    }
    Some(
        bar.child(button("quote", "Quote", "reply"))
            .child(button("side", "Ask in side chat", "chat"))
            .child(button("copy", "Copy", "copy")),
    )
}

pub(super) fn reset(s: &mut State) {
    s.chat.conversation = Tools::default();
}

#[cfg(test)]
fn session() -> State {
    use rune_ui::{Env, Runtime};
    let mut s = State::from_options(crate::Options {
        bundled: true,
        ..Default::default()
    });
    s.chat.setup(std::sync::Arc::new(|| {}));
    let mut app = Runtime::new(
        s,
        |_, _| col(),
        (1080., 800.),
        Env {
            system_dark: true,
            scale: 1.,
        },
    );
    app.poll = Some(State::poll);
    app.frame(0.);
    app.frame(0.02);
    assert_eq!(app.state.active.as_deref(), Some("0"));
    app.state
}
