//! Saturn and standalone Spaces share Rune UI's native Markdown renderer.
//! All callbacks that know about sessions and files live in the host adapter.
//! The portable path cannot start a process, dereference an image or load HTML.
use super::{
    Appearance, El, State, TextStyle, Tx, c, col, el, icon, label, markdown_host as host, mono,
    row, tool,
};
use rune_kit_core::markdown::{
    Block, Dialect, Markdown, MarkdownStyle, MissingImage, parse_cached_with_transform,
};
use rune_ui::{Cx, PointerPress, ScrollSpec};
use std::collections::{HashMap, HashSet, VecDeque};
use std::rc::Rc;

#[path = "markdown/code.rs"]
mod code;
pub(super) use code::unsafe_char;
#[path = "markdown/copy.rs"]
mod copy;
#[path = "markdown/popup.rs"]
mod popup;
#[path = "markdown/source.rs"]
mod source;
#[path = "markdown/table.rs"]
mod table;
pub(super) use source::transform;

use popup::Panel;
pub(crate) use popup::modal;
pub(super) use popup::{Action, action};

#[derive(Default, Clone)]
struct Presentation {
    details: HashMap<usize, bool>,
    wrapped: HashSet<usize>,
    source: HashSet<usize>,
}

fn toggle(flags: &mut HashSet<usize>, index: usize) {
    if !flags.remove(&index) {
        flags.insert(index);
    }
}

/// Retain only user overrides, scoped per document. No transcript or rendered
/// nodes survive here. The native sandbox wakes the UI after typesetting.
#[derive(Default)]
pub(crate) struct Interaction {
    docs: VecDeque<(String, Rc<Presentation>)>,
    panel: Option<Panel>,
    copied: Option<(String, f64)>,
    math: rune_kit_core::math::Client,
    #[cfg(target_arch = "wasm32")]
    diagrams: u64,
}

impl Interaction {
    pub(crate) fn setup(&self, wake: rune_ui::Waker) {
        #[cfg(target_arch = "wasm32")]
        {
            // Fixed, same-origin paths served by the compiled Spaces binary.
            rune_kit_core::math::set_web_math_base_url("/math/");
            rune_kit_core::mermaid::set_web_mermaid_url("/mermaid.wasm");
            let redraw = wake.clone();
            rune_kit_core::mermaid::set_web_waker(move || redraw());
        }
        self.math.set_waker(wake);
    }

    pub(crate) fn poll(&mut self, now: f64, tx: &mut Tx) -> bool {
        let changed = self.math.changed();
        #[cfg(target_arch = "wasm32")]
        let changed = {
            let ready = rune_kit_core::mermaid::web_ready_generation();
            std::mem::replace(&mut self.diagrams, ready) != ready || changed
        };
        if let Some((_, until)) = &mut self.copied {
            if *until == 0. {
                *until = now + 1.4;
                tx.wake_at(*until);
            } else if now >= *until {
                self.copied = None;
                return true;
            }
        }
        changed
    }

    pub(crate) fn visible(&self) -> bool {
        self.panel.is_some()
    }

    pub(crate) fn clear(&mut self) {
        self.panel = None;
        self.copied = None;
        self.docs.clear();
    }

    fn view(&self, key: &str) -> Rc<Presentation> {
        self.docs
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, view)| view.clone())
            .unwrap_or_default()
    }

    fn change(&mut self, key: &str) -> &mut Presentation {
        let entry = self
            .docs
            .iter()
            .position(|(k, _)| k == key)
            .and_then(|i| self.docs.remove(i))
            .unwrap_or_else(|| (key.to_owned(), Rc::default()));
        if self.docs.len() >= 96 {
            self.docs.pop_front();
        }
        self.docs.push_back(entry);
        Rc::make_mut(&mut self.docs.back_mut().unwrap().1)
    }
}

fn style(t: &Appearance) -> MarkdownStyle {
    let body = TextStyle::new(t.chat_font, 400.).lh(t.chat_font * 1.65);
    let code_size = (t.code_font - 1.).max(8.);
    let code = TextStyle::new(code_size, 400.).mono().lh(code_size * 1.5);
    let dark = ((t.background >> 8) & 255) < 128;
    let mut style = MarkdownStyle::neutral(dark)
        .body_font(body)
        .text(c(t.text))
        .muted(c(t.muted))
        .strong_weight(700.)
        .strong_color(c(t.text))
        .emphasis_color(c(t.text))
        .link(c(t.working))
        .link_underline(c(t.working).alpha(0.55))
        .link_hover(c(t.accent))
        .paragraph_margin(0., 10.)
        .image_margin(0., 10.)
        .code_margin(0., 10.)
        .rule(c(t.divider))
        .list(22., 2.)
        .list_margin(0., 10.)
        .list_item_line_height(t.chat_font * 1.65)
        .list_bullet_color(c(t.text))
        .list_number_color(c(t.text))
        .quote(c(t.border), 2., 10., c(t.muted))
        .heading_color(c(t.text))
        .inline_code_font(0.9, 400.)
        .inline_code_bg(c(t.button))
        .inline_code_pad(4.)
        .inline_code_text(c(t.text))
        .code_block_font(code)
        .code_block_text(c(t.text))
        .plain_code_text(c(t.text))
        .code_block_padding(12., 10.)
        .code_block_radius(6.)
        .code_block(c(t.code), c(t.code))
        .syntax_highlight(true)
        .table(c(t.divider), c(t.elevated))
        .table_column_rules(Some(c(t.divider)))
        .table_header_weight(700.)
        .table_header_text(c(t.text))
        .table_row_hover(Some(c(t.hover)))
        .table_margin(0., 10.)
        .table_font(TextStyle::new(13., 400.).lh(21.45))
        .table_cell_padding(10., 4.125)
        .table_header_pad(10., 4.5)
        .table_radius(0.)
        .table_column_align(true)
        .table_full_width(false)
        .table_min_column(84.)
        .table_shrink(rune_kit_core::markdown::TableShrink::WidestFirst)
        .diagram_surface(c(t.code), c(t.divider), c(t.side))
        .diagram(c(t.selected), c(t.accent), c(t.muted))
        .diagram_note(c(t.panel), c(t.border))
        .diagram_hover(c(t.accent), true)
        .diagram_font(TextStyle::new(t.chat_font, 500.))
        .diagram_max_width(t.message_width.max(240.))
        .diagram_min_scale(0.7)
        .selection(c(t.accent).alpha(0.35))
        .highlight_bg(c(t.waiting).alpha(0.25))
        .highlight_current_bg(c(t.waiting).alpha(0.68))
        .highlight_current_fg(Some(c(t.background)));
    for level in 1..=6u8 {
        let size = t.chat_font + f32::from(3u8.saturating_sub(level)) * 2.;
        style = style
            .heading_font(level, TextStyle::new(size, 600.).lh(size * 1.65))
            .heading_margin(level, 14., 6.);
    }
    style
}

fn control(key: impl Into<String>, title: &str, t: &Appearance) -> El {
    row()
        .key(key.into())
        .label(title.to_owned())
        .role("button")
        .focusable(true)
        .h(26.)
        .px(8.)
        .radius(6.)
        .hover(c(t.hover))
        .center()
        .child(label(title, 12., 510., t.accent))
}

pub(super) fn web(href: &str) -> bool {
    href.get(..8)
        .is_some_and(|v| v.eq_ignore_ascii_case("https://"))
        || href
            .get(..7)
            .is_some_and(|v| v.eq_ignore_ascii_case("http://"))
}

pub(super) fn image_fallback(t: &Appearance, src: &str, alt: &str) -> Option<El> {
    web(src).then(|| {
        let title = if alt.is_empty() { src } else { alt };
        let href = src.to_owned();
        row()
            .role("link")
            .label(title.to_owned())
            .focusable(true)
            .gap(7.)
            .center_y()
            .child(icon("image", 14., t.working))
            .child(
                label(title, t.chat_font, 450., t.working)
                    .wrap_anywhere()
                    .shrink(),
            )
            .on_press(move |s: &mut State, tx: &mut Tx| crate::browser::link(s, &href, tx))
    })
}

pub(super) fn dialect() -> Dialect {
    Dialect::new().html_as_text(true).alerts(true).details(true)
}

pub(super) type Runner = Rc<dyn Fn(&mut State, &str, &mut Tx)>;

struct Document {
    id: String,
    scope: String,
    theme: Appearance,
    view: Rc<Presentation>,
    copied: Option<String>,
    blocks: Rc<Vec<Block>>,
    fences: Vec<source::Fence>,
    bar: Option<String>,
    run: Option<Runner>,
}

impl Document {
    fn copy(&self, id: &str, title: &str, text: &str) -> El {
        let key = format!("{id}-copy");
        let done = self.copied.as_ref() == Some(&key);
        let text = text.to_owned();
        tool(
            key.clone(),
            if done { "check" } else { "copy" },
            title,
            14.,
            &self.theme,
        )
        .on_press(move |s: &mut State, tx: &mut Tx| {
            tx.copy(&text);
            host::interaction_mut(s).copied = Some((key.clone(), 0.));
            tx.request_poll();
        })
    }
}

pub(super) fn render(value: &str, key: &str, s: &State) -> El {
    blocks(s, value, key, false)
}
pub(super) fn reply(s: &State, value: &str, key: &str) -> El {
    blocks(s, value, key, true)
}

fn blocks(s: &State, value: &str, key: &str, reply: bool) -> El {
    let t = &s.theme;
    let ui = host::interaction(s);
    let scope = host::scope(s, key);
    let view = ui.view(&scope);
    let transform = source::transform();
    let content = value;
    let options = dialect();
    let blocks = parse_cached_with_transform(content, options, &transform);
    let headers = source::fences(content);
    let run = if reply && !headers.is_empty() {
        host::runner(s, key, value)
    } else {
        None
    };
    let d = Rc::new(Document {
        id: key.to_owned(),
        scope: scope.clone(),
        theme: t.clone(),
        view: view.clone(),
        copied: ui.copied.as_ref().map(|(key, _)| key.clone()),
        blocks,
        fences: headers,
        bar: source::bar(value),
        run,
    });

    let reveal = host::reveal(s, key);
    let mut doc = Markdown::new(content)
        .dialect(options)
        .input_transform(transform)
        .selectable(true)
        .copy_source(true)
        .copy_html(true)
        .scroll_wide(true)
        .wrap_anywhere(true)
        .streaming_motion(false)
        .tasks_read_only()
        .missing_image(MissingImage::AltText)
        .details(
            move |i, open| reveal || view.details.get(&i).copied().unwrap_or(open),
            move |s: &mut State, i, open, tx| {
                host::interaction_mut(s)
                    .change(&scope)
                    .details
                    .insert(i, open);
                tx.instant();
            },
        );
    doc = code::frames(doc, &d);
    doc = table::frames(doc, &d);
    doc = copy::install(doc, content);
    doc = host::customize(s, doc, key, content, reply);
    doc.render(&style(t))
        .key(format!("chat-markdown-{key}"))
        .w_full()
        .min_w(0.)
}

pub(super) fn confirm(
    s: &mut State,
    cwd: &str,
    command: &str,
    f: impl Fn(&mut State, &mut Tx) + 'static,
    tx: &mut Tx,
) {
    popup::open(
        s,
        Panel::Confirm {
            cwd: cwd.into(),
            command: command.into(),
            run: action(f),
        },
        tx,
    );
}

pub(super) fn link_menu(
    s: &mut State,
    at: PointerPress,
    title: &'static str,
    items: Vec<(&'static str, Action)>,
    tx: &mut Tx,
) {
    popup::open(
        s,
        Panel::Menu {
            title,
            at: Some(at),
            items,
        },
        tx,
    )
}

#[cfg(test)]
#[path = "markdown/tests.rs"]
mod tests;
