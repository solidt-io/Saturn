//! Search rendered text, including code, nested lists, tables and closed
//! details. Match coordinates always refer to the unmodified source.
use super::*;

const QUERY: &str = "chat-find";
const LIMIT: usize = 10_000;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::chat) enum Part {
    Markdown,
    Text,
    Title,
    Summary,
    Detail,
    Output,
}

#[derive(Default)]
pub(super) struct Search {
    query: TextEdit,
    hits: Vec<Hit>,
    spans: HashMap<String, Range<usize>>,
    at: usize,
    limited: bool,
}

struct Hit {
    spot: Spot,
    part: Part,
}

impl Search {
    fn push(&mut self, id: &str, part: Part, results: impl IntoIterator<Item = Vec<Range<usize>>>) {
        for ranges in results {
            if self.hits.len() >= LIMIT {
                self.limited = true;
                break;
            }
            if ranges.is_empty() {
                continue;
            }
            let n = self.hits.len();
            self.spans.entry(id.into()).or_insert(n..n).end = n + 1;
            self.hits.push(Hit {
                spot: Spot {
                    message: id.into(),
                    ranges,
                },
                part,
            });
        }
    }

    fn plain(&mut self, id: &str, part: Part, text: &str) {
        let matches = Fold::default().find(text, &self.query.text);
        self.push(id, part, matches.into_iter().map(|r| vec![r]));
    }

    fn rich(&mut self, id: &str, text: &str) {
        let matches = find_with_transform(
            text,
            &self.query.text,
            Case::Folded(Fold::default()),
            markdown::dialect(),
            &markdown::transform(),
        );
        self.push(id, Part::Markdown, matches);
    }

    fn rebuild(&mut self, s: &State) {
        self.hits.clear();
        self.at = 0;
        self.spans.clear();
        self.limited = false;
        if self.query.text.trim().is_empty() {
            return;
        }
        let Some(thread) = current(s) else {
            return;
        };
        let thoughts = s.preference("reasoning") != "hidden";
        let tools = s.preference("tool_calls") != "hidden";
        let entries = timeline::entries(thread);
        let cards = crate::inspector::tasks::delegations(s, &entries);
        for it in &thread.items {
            if self.limited {
                break;
            }
            match it {
                Item::User { id, text, .. } => self.plain(id, Part::Text, visible_prompt(text)),
                Item::Assistant { id, text } => {
                    if thread.turns.get(id).is_some_and(|r| r["plan"] == true) {
                        let (title, body) = plan::searchable(text);
                        self.plain(id, Part::Title, &title);
                        self.rich(id, &body);
                    } else {
                        self.rich(id, text);
                    }
                }
                Item::Reasoning { id, text } if thoughts => self.rich(id, text),
                Item::Notice { id, text, .. } => self.plain(id, Part::Text, text),
                Item::Tool {
                    id,
                    name,
                    summary,
                    detail,
                    output,
                    status,
                    ..
                } if (tools || *status != ToolStatus::Done) && !cards.contains_key(id.as_str()) => {
                    self.plain(id, Part::Title, timeline::tool_title(name, summary));
                    self.plain(id, Part::Summary, summary);
                    if !detail.is_empty() && detail != summary {
                        self.plain(id, Part::Detail, detail);
                    }
                    if let Some(value) = output {
                        self.plain(id, Part::Output, value);
                    }
                }
                _ => {}
            }
        }
    }

    fn active(&self) -> Option<Spot> {
        self.hits.get(self.at).map(|h| h.spot.clone())
    }

    fn advance(&mut self, back: bool) {
        let n = self.hits.len();
        if n > 0 {
            self.at = if back {
                (self.at + n - 1) % n
            } else {
                (self.at + 1) % n
            };
        }
    }
}

fn update(s: &mut State, preserve: bool, tx: &mut Tx) {
    let Some(mut search) = s.chat.conversation.find.take() else {
        return;
    };
    let prior = preserve.then(|| search.active()).flatten();
    search.rebuild(s);
    if let Some(prior) = prior
        && let Some(spans) = search.spans.get(&prior.message)
    {
        search.at = spans
            .clone()
            .find(|i| search.hits[*i].spot.ranges == prior.ranges)
            .unwrap_or(spans.start);
    }
    let next = search.active();
    s.chat.conversation.find = Some(search);
    if preserve {
        s.chat.conversation.spot = next;
    } else {
        show(s, next, tx);
    }
}

/// At a settled transcript boundary refresh any open search without
/// stealing the user's scroll position on every stream delta.
pub(in crate::chat) fn refresh(s: &mut State, tx: &mut Tx) {
    if s.chat.conversation.find.is_some() {
        update(s, true, tx);
    }
}

fn step(s: &mut State, back: bool, tx: &mut Tx) {
    let Some(find) = s.chat.conversation.find.as_mut() else {
        return;
    };
    find.advance(back);
    let next = find.active();
    show(s, next, tx);
    tx.focus(QUERY, false);
}

fn close(s: &mut State, tx: &mut Tx) {
    s.chat.conversation.find = None;
    s.chat.conversation.spot = None;
    focus(tx);
    tx.instant();
}

pub(crate) fn available(s: &State) -> bool {
    current(s).is_some() && s.active().is_some_and(|r| r.view == SessionView::Chat)
}

pub(crate) fn open(s: &mut State, query: Option<&str>, tx: &mut Tx) {
    if !available(s) {
        s.notice = Some("Open a conversation to search messages.".into());
        return;
    }
    let text = query
        .map(|q| q.chars().take(1024).collect::<String>())
        .or_else(|| {
            s.chat
                .conversation
                .selection
                .as_ref()
                .map(|entry| entry.text.clone())
                .filter(|text| text.len() < 512 && !text.contains('\n'))
        });
    s.chat.menu = None;
    s.chat.conversation.spot = None;
    let search = s.chat.conversation.find.get_or_insert_default();
    if let Some(text) = text {
        search.query.replace_text(&text);
    }
    search.query.set_selection(0, search.query.text.len());
    tx.clear_text_selection();
    update(s, false, tx);
    tx.focus_when_shown(QUERY, false);
}

pub(crate) fn key(s: &mut State, event: &KeyEvent, tx: &mut Tx) -> bool {
    if !s.page.is_empty()
        || !available(s)
        || tx
            .focused()
            .is_some_and(|k| !k.starts_with("chat-") && !k.starts_with("markdown-"))
    {
        return false;
    }
    if event.key == Key::Escape
        && (s.chat.conversation.find.is_some() || s.chat.conversation.spot.is_some())
    {
        close(s, tx);
        return true;
    }
    false
}

fn input(s: &mut State, event: &KeyEvent, tx: &mut Tx) -> bool {
    if s.chat
        .conversation
        .find
        .as_ref()
        .is_none_or(|f| f.query.is_composing())
    {
        return false;
    }
    match event.key {
        Key::Enter => step(s, event.mods.shift, tx),
        Key::Escape => close(s, tx),
        _ => return false,
    }
    true
}

pub(in crate::chat) fn bar(s: &State) -> Option<El> {
    let find = s.chat.conversation.find.as_ref()?;
    let t = &s.theme;
    let n = find.hits.len();
    let count = if n == 0 {
        if find.query.text.is_empty() {
            String::new()
        } else {
            "0/0".into()
        }
    } else {
        format!(
            "{}/{}{}",
            find.at + 1,
            n,
            if find.limited { "+" } else { "" }
        )
    };
    let field = text_input(&find.query, TextStyle::new(t.chat_font, 400.))
        .key(QUERY)
        .label("Find in conversation")
        .placeholder("Find in conversation", c(t.dim))
        .h(28.)
        .min_w(0.)
        .grow(1.)
        .shrink()
        .px(9.)
        .radius(6.)
        .max_len(1024)
        .fill(c(t.elevated))
        .border(1., c(t.border))
        .color(c(t.text))
        .on_key_preview(input)
        .on_edit_opt(|s: &mut State| Some(&mut s.chat.conversation.find.as_mut()?.query))
        .on_input_change(|s: &mut State, tx| update(s, false, tx));
    Some(
        row()
            .key("chat-find-bar")
            .w_full()
            .h(39.)
            .px(10.)
            .center_y()
            .gap(5.)
            .fill(c(t.panel))
            .border_sides([0., 0., 1., 0.], c(t.divider))
            .child(icon("search", 14., t.muted))
            .child(field)
            .child(
                label(
                    count,
                    t.small_font,
                    500.,
                    if n == 0 { t.error } else { t.muted },
                )
                .key("chat-find-count"),
            )
            .child(
                tool("chat-find-prev", "up", "Previous match", 14., t)
                    .on_press(|s: &mut State, tx: &mut Tx| step(s, true, tx)),
            )
            .child(
                tool("chat-find-next", "down", "Next match", 14., t)
                    .on_press(|s: &mut State, tx: &mut Tx| step(s, false, tx)),
            )
            .child(tool("chat-find-close", "x", "Close find", 14., t).on_press(close)),
    )
}

fn for_matches(s: &State, id: &str, part: Part, mut f: impl FnMut(&[Range<usize>], bool)) {
    if let Some(find) = &s.chat.conversation.find {
        if let Some(hits) = find.spans.get(id) {
            for index in hits.clone() {
                let hit = &find.hits[index];
                if hit.part == part {
                    f(&hit.spot.ranges, index == find.at);
                }
            }
        }
    } else if part == Part::Markdown
        && let Some(spot) = &s.chat.conversation.spot
        && spot.message == id
    {
        f(&spot.ranges, true);
    }
}

pub(in crate::chat) fn decorate(s: &State, doc: Markdown, id: &str) -> Markdown {
    let mut highlights = Vec::new();
    for_matches(s, id, Part::Markdown, |ranges, active| {
        let style = if active {
            Highlight::current().key(CURRENT)
        } else {
            Highlight::new()
        };
        highlights.push((ranges.to_vec(), style));
    });
    if highlights.is_empty() {
        doc
    } else {
        doc.highlights(highlights)
    }
}

pub(in crate::chat) fn plain(s: &State, id: &str, part: Part, mut el: El) -> El {
    let mut highlights = Vec::new();
    for_matches(s, id, part, |ranges, active| {
        for range in ranges {
            let highlight = if active {
                TextHighlight::new(range.clone(), c(0xfda655).alpha(0.40))
                    .ring(c(0xfda655), 1.)
                    .key(CURRENT)
            } else {
                TextHighlight::new(range.clone(), c(0xffdb55).alpha(0.23))
            };
            highlights.push(highlight);
        }
    });
    for h in highlights {
        el = el.text_highlight(h);
    }
    el
}

#[cfg(test)]
mod tests {
    use super::*;
    use saturn_base::protocol::ToolTime;

    fn search(s: &State, query: &str) -> Search {
        let mut find = Search::default();
        find.query.replace_text(query);
        find.rebuild(s);
        find
    }

    #[test]
    fn search_honors_rendered_labels_folded_unicode_and_hidden_prompts() {
        let mut state = session();
        current_mut(&mut state).items = vec![
            Item::User {
                id: "one".into(),
                text: format!("{}skåne", saturn_base::protocol::PLAN_INSTRUCTION),
                images: None,
            },
            Item::Assistant {
                id: "two".into(),
                text: "**Skåne** [skåne](https://other.invalid)".into(),
            },
            Item::Notice {
                id: "three".into(),
                text: "Skåne".into(),
                tone: Tone::Error,
            },
        ];
        let mut found = search(&state, "SKANE");
        assert_eq!(found.hits.len(), 4);
        assert_eq!(found.spans["two"], 1..3);
        assert_eq!(found.hits[1].spot.ranges, vec![2..8]);
        found.advance(true);
        assert_eq!(found.active().unwrap().message, "three");
        found.advance(false);
        assert_eq!(found.active().unwrap().message, "one");
        assert!(search(&state, "other.invalid").hits.is_empty());
        assert!(
            search(&state, saturn_base::protocol::PLAN_INSTRUCTION.trim())
                .hits
                .is_empty()
        );
    }

    #[test]
    fn finding_in_collapsed_work_reveals_its_virtual_row_without_overwriting_toggles() {
        let mut state = session();
        let thread = current_mut(&mut state);
        thread.items = vec![
            Item::User {
                id: "request".into(),
                text: "Check both".into(),
                images: None,
            },
            Item::Reasoning {
                id: "thought".into(),
                text: "Reading the file".into(),
            },
        ];
        for id in ["first", "last"] {
            thread.items.push(Item::Tool {
                id: id.into(),
                name: "bash".into(),
                summary: "test".into(),
                detail: "read file".into(),
                output: Some(format!("Only {id}\n{}", "line\n".repeat(240))),
                status: ToolStatus::Done,
                images: vec![],
                time: ToolTime::default(),
            });
        }
        thread.items.push(Item::Assistant {
            id: "end".into(),
            text: "✓".into(),
        });
        thread.busy = false;
        assert!(timeline::row_for(&state, current(&state).unwrap(), "last").is_none());
        let search = search(&state, "Only last");
        assert_eq!(search.hits.len(), 1);
        state.chat.conversation.spot = search.active();
        assert_eq!(
            timeline::row_for(&state, current(&state).unwrap(), "last").as_deref(),
            Some("chat-tools-first")
        );
        assert!(reveals(&state, "last") && !reveals(&state, "first"));
        reset(&mut state);
        assert!(timeline::row_for(&state, current(&state).unwrap(), "last").is_none());
    }
}

#[cfg(test)]
#[test]
fn public_find_key_routes_only_from_conversation_controls_and_not_from_the_editor() {
    use rune_ui::{Env, Mods, Runtime};
    let mut app = Runtime::new(
        session(),
        |s, _| {
            let mut tree = col().size(900., 720.);
            for k in [
                "chat-copy",
                "editor-path",
                "editor-code",
                "terminal-grid",
                "rail-search",
            ] {
                tree = tree.child(el().focusable(true).size(100., 50.).key(k));
            }
            let t = current(s).unwrap();
            tree.child(
                text_input(&t.draft, TextStyle::new(14., 400.))
                    .key(INPUT)
                    .size(180., 40.)
                    .on_edit(|s: &mut State| &mut current_mut(s).draft),
            )
        },
        (900., 720.),
        Env {
            system_dark: true,
            scale: 1.,
        },
    );
    app.frame(0.);
    for (name, expected) in [
        ("chat-copy", true),
        (INPUT, true),
        ("editor-path", false),
        ("editor-code", false),
        ("terminal-grid", false),
        ("rail-search", false),
    ] {
        app.update(|_, tx| tx.focus(name, false));
        app.frame(0.01);
        app.update(|s, tx| {
            assert_eq!(tx.focused(), Some(name));
            let event = KeyEvent {
                key: Key::Command('f'),
                mods: Mods::CTRL,
            };
            assert_eq!(
                s.commands.binding(&event, tx) == Some("chat.find"),
                expected,
                "{name}"
            );
            assert_eq!(s.key(&event, tx), expected, "{name}");
            assert_eq!(s.chat.conversation.find.is_some(), expected, "{name}");
            reset(s);
        });
    }
}
