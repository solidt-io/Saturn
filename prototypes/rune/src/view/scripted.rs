//! Use the same native items in the workspace, installed bars and the source
//! editor. Preview items have no action handlers and do not consume button IDs.
use super::*;

pub(super) fn item(s: &State, node: &Node, width: f32, buttons: Option<&mut usize>) -> Option<El> {
    let t = &s.theme;
    Some(match node {
        Node::Text(text) => label(text.clone(), t.sidebar_font, 400., t.text)
            .shrink()
            .truncate(),
        Node::Icon(name) => icon(name, t.sidebar_font + 1., t.accent),
        Node::Value(field) | Node::StatusItem { field, .. } => {
            let value = s.field(*field);
            if value.is_empty() {
                return None;
            }
            let tone = if matches!(field, Field::Project | Field::Connection) {
                t.accent
            } else {
                t.muted
            };
            // Let long fields such as the branch give up space before
            // truncating a short machine name or connection state.
            let flexible = value.chars().nth(8).is_some();
            let text = label(value, t.sidebar_font, 500., tone);
            let text = if flexible {
                text.min_w(0.).shrink().truncate()
            } else {
                text
            };
            if let Node::StatusItem {
                icon: glyph,
                min_width,
                ..
            } = node
            {
                if width < *min_width as f32 {
                    return None;
                }
                if !glyph.is_empty() {
                    let pair = row()
                        .center_y()
                        .gap(6.)
                        .child(icon(glyph, t.sidebar_font + 1., t.accent))
                        .child(text);
                    return Some(if flexible {
                        pair.min_w(0.).shrink()
                    } else {
                        pair
                    });
                }
            }
            text
        }
        Node::Spacer => spring(),
        Node::Button {
            label: title,
            action,
        } => {
            let control = row()
                .center()
                .h(28.)
                .radius(15.)
                .px(12.)
                .border(1., c(t.border))
                .child(label(title.clone(), t.small_font, 500., t.text));
            if let Some(counter) = buttons {
                *counter += 1;
                let action = action.clone();
                control
                    .key(format!("script-button-{counter}"))
                    .role("button")
                    .label(title.clone())
                    .focusable(true)
                    .hover(c(t.selected))
                    .on_press(move |s: &mut State, tx: &mut Tx| s.invoke(action.clone(), tx))
            } else {
                control.inert()
            }
        }
        Node::Widget(_) | Node::Slot(_) | Node::Width(..) | Node::Row(_) | Node::Column(_) => return None,
    })
}

pub(crate) fn bar(
    s: &State,
    node: &Node,
    width: f32,
    mut buttons: Option<&mut usize>,
) -> Option<El> {
    let Node::Row(items) = node else { return None };
    let mut bar = row()
        .w_full()
        .h(36.)
        .py(3.)
        .px(12.)
        .gap(8.)
        .center_y()
        .clip_x()
        .fill(c(s.theme.panel));
    let mut visible = false;
    for child in items {
        if let Some(element) = item(s, child, width, buttons.as_deref_mut()) {
            visible |= !matches!(child, Node::Spacer);
            bar = bar.child(element);
        }
    }
    visible.then_some(bar)
}
