//! Reuse the native Markdown renderer, including page links and copy
//! controls. No remote images, HTML execution or chat transport.
use crate::{
    Appearance, State,
    style::{c, icon, label, mono},
};
use rune_ui::{El, TextStyle, Tx, col, el, row};

#[path = "../../../prototypes/rune/src/chat/markdown.rs"]
#[allow(dead_code, unused_imports)]
pub(super) mod markdown;
pub(crate) fn markdown(value: &str, key: &str, s: &State) -> El {
    markdown::render(value, key, s)
}

fn tool(key: impl Into<String>, name: &str, title: &str, size: f32, t: &Appearance) -> El {
    row()
        .key(key.into())
        .label(title.to_owned())
        .role("button")
        .focusable(true)
        .size(28., 28.)
        .center()
        .radius(14.)
        .hover(c(t.hover))
        .child(icon(name, size, t.muted))
}

// Deliberately limited host. A member can follow public web and page
// links, never read checkout files or execute a command from a document.
mod markdown_host {
    use super::*;
    use markdown::{Interaction, Runner};
    use rune_kit_core::Markdown;

    pub(super) fn interaction(s: &State) -> &Interaction {
        &s.markdown
    }
    pub(super) fn interaction_mut(s: &mut State) -> &mut Interaction {
        &mut s.markdown
    }
    pub(super) fn scope(_: &State, key: &str) -> String {
        key.to_owned()
    }
    pub(super) fn runner(_: &State, _: &str, _: &str) -> Option<Runner> {
        None
    }

    pub(super) fn reveal(_: &State, _: &str) -> bool {
        false
    }

    fn page(href: &str) -> Option<u64> {
        href.strip_prefix("#page-")?.parse().ok()
    }

    pub(super) fn customize(s: &State, doc: Markdown, _: &str, _: &str, _: bool) -> Markdown {
        let t = s.theme.clone();
        doc.link_targets(|url| markdown::web(url) || page(url).is_some())
            .on_link_tx(|s: &mut State, url, tx| {
                if let Some(id) = page(url) {
                    crate::pages::open_link(s, id, tx);
                } else if markdown::web(url) {
                    crate::browser::link(s, url, tx);
                }
            })
            .image_fallback(move |url, alt| markdown::image_fallback(&t, url, alt))
    }
}
