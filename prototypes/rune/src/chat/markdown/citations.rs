//! Adapted from Saturn's assistantCitations and CitationDraft (T3 Code,
//! MIT, LICENSE-T3). Store a passage, never a copy of the conversation.
//! Source coordinates are mapped UTF-8 bytes, not offsets in the UI tree.
use super::*;
use saturn_rune::package::digest;
use serde::{Deserialize, Serialize};
use std::borrow::Cow;

const MAX_QUOTE: usize = 8000;
const MAX_DRAFTS: usize = 64;
const MAX_RANGES: usize = 2048;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Selector {
    message: String,
    text: String,
    ranges: Vec<Range<usize>>,
    digest: String,
    context: String,
}

pub(in crate::chat) struct Citation {
    source: Selector,
    comment: TextEdit,
    expanded: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Saved {
    source: Selector,
    comment: String,
}

impl Saved {
    pub(crate) fn text_size(&self) -> usize {
        self.source.text.len() + self.comment.len()
    }

    pub(crate) fn size(&self) -> usize {
        let c = &self.source;
        c.message.len()
            + c.text.len()
            + c.digest.len()
            + c.context.len()
            + c.ranges.len() * 48
            + self.comment.len()
    }
}

fn fits(text: &str) -> bool {
    text.encode_utf16().take(MAX_QUOTE + 1).count() <= MAX_QUOTE
}

pub(crate) fn valid(items: &[Saved]) -> bool {
    items.len() <= MAX_DRAFTS
        && items.iter().all(|item| {
            let c = &item.source;
            !c.message.is_empty()
                && c.message.len() <= 512
                && !c.message.chars().any(char::is_control)
                && !c.text.trim().is_empty()
                && fits(&c.text)
                && fits(&item.comment)
                && c.ranges.len() <= MAX_RANGES
                && c.ranges.iter().all(|r| r.start < r.end)
                && c.ranges.windows(2).all(|pair| pair[0].end <= pair[1].start)
                && [&c.digest, &c.context]
                    .iter()
                    .all(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
        })
}

/// The workspace samples drafts every frame. Clone text and coordinates
/// only when a comment, passage or other draft field actually changed.
#[derive(Clone, Copy, Default)]
pub(crate) struct Pending<'a>(&'a [Citation]);

impl Pending<'_> {
    pub(crate) fn is_empty(self) -> bool {
        self.0.is_empty()
    }
    pub(crate) fn matches(self, saved: &[Saved]) -> bool {
        self.0.len() == saved.len()
            && self.0.iter().zip(saved).all(|(item, entry)| {
                item.source == entry.source && item.comment.text == entry.comment
            })
    }
    pub(crate) fn snapshot(self) -> Vec<Saved> {
        self.0
            .iter()
            .map(|c| Saved {
                source: c.source.clone(),
                comment: c.comment.text.clone(),
            })
            .collect()
    }
}

pub(in crate::chat) fn save(thread: &Thread) -> Pending<'_> {
    Pending(&thread.citations)
}

pub(in crate::chat) fn restore(saved: Vec<Saved>) -> Vec<Citation> {
    if !valid(&saved) {
        return vec![];
    }
    saved
        .into_iter()
        .map(|item| {
            let mut comment = TextEdit::default();
            comment.replace_text(&item.comment);
            Citation {
                source: item.source,
                comment,
                expanded: true,
            }
        })
        .collect()
}

fn body<'a>(thread: &'a Thread, message: &str) -> Option<Cow<'a, str>> {
    let Item::Assistant { id, text } = thread.items.iter().find(|row| row.id() == message)? else {
        return None;
    };
    Some(if thread.turns.get(id).is_some_and(|r| r["plan"] == true) {
        Cow::Owned(plan::searchable(text).1)
    } else {
        Cow::Borrowed(text)
    })
}

fn context(text: &str, ranges: &[Range<usize>]) -> Option<String> {
    let left = text
        .get(..ranges.first()?.start)?
        .chars()
        .rev()
        .take(32)
        .collect::<String>();
    let right = text
        .get(ranges.last()?.end..)?
        .chars()
        .take(32)
        .collect::<String>();
    Some(digest(format!("{left}\0{right}")))
}

pub(super) fn selector(thread: &Thread, id: &str, selection: &TextSelection) -> Option<Selector> {
    let text = selection.text().trim();
    if text.is_empty() || !fits(text) {
        return None;
    }
    let content = body(thread, id)?;
    let rendered =
        Rendered::new_with_transform(&content, markdown::dialect(), &markdown::transform());
    let key = format!("chat-markdown-{id}/");
    let mut ranges = Vec::<Range<usize>>::new();
    for piece in selection.texts().iter().filter(|p| p.is_selected()) {
        let path = piece.path();
        let start = path.rfind(&key)?;
        let root = &path[..start + key.len() - 1];
        let (block, local) = rendered.text_at(root, piece)?;
        for range in rendered.source_ranges(&content, block, local) {
            if let Some(last) = ranges.last_mut()
                && last.end >= range.start
            {
                last.end = last.end.max(range.end);
            } else {
                ranges.push(range);
                if ranges.len() > MAX_RANGES {
                    return None;
                }
            }
        }
    }
    let context = context(&content, &ranges)?;
    Some(Selector {
        message: id.into(),
        text: text.into(),
        digest: digest(content.as_bytes()),
        context,
        ranges,
    })
}

impl Selector {
    fn locate(&self, content: &str) -> Option<Spot> {
        let ranges = if self.digest == digest(content)
            && self.ranges.iter().all(|r| content.get(r.clone()).is_some())
        {
            self.ranges.clone()
        } else {
            // A streaming or regenerated message can have shifted. Only
            // jump when the passage or its surrounding context is unique.
            let mut candidates = find_with_transform(
                content,
                &self.text,
                Case::Sensitive,
                markdown::dialect(),
                &markdown::transform(),
            );
            if candidates.len() > 1 {
                candidates
                    .retain(|ranges| context(content, ranges).as_ref() == Some(&self.context));
            }
            if candidates.len() != 1 {
                return None;
            }
            candidates.pop()?
        };
        if ranges.is_empty() {
            return None;
        }
        Some(Spot {
            message: self.message.clone(),
            ranges,
        })
    }
}

pub(super) fn add(s: &mut State, source: Selector, tx: &mut Tx) {
    let Some(thread) = current(s) else {
        return;
    };
    if thread.citations.len() >= MAX_DRAFTS {
        s.notice = Some("The citation limit has been reached.".into());
        return;
    }
    if body(thread, &source.message)
        .and_then(|value| source.locate(&value))
        .is_none()
    {
        s.notice = Some("The selected passage changed. Select it again.".into());
        return;
    }
    let index = thread.citations.len();
    let thread = current_mut(s);
    thread.citations.push(Citation {
        source,
        comment: TextEdit::default(),
        expanded: true,
    });
    thread.preview = false;
    s.chat.conversation.find = None;
    s.chat.conversation.spot = None;
    tx.focus_when_shown_and_reveal(format!("chat-citation-comment-{index}"), false);
    tx.instant();
}

pub(in crate::chat) fn compose(thread: &Thread) -> String {
    let mut text = thread.draft.text.trim().to_owned();
    for citation in &thread.citations {
        if !text.is_empty() {
            text.push_str("\n\n");
        }
        text.push_str("Earlier assistant response:\n");
        text.push_str(&quote(&citation.source.text));
        let comment = citation.comment.text.trim();
        if !comment.is_empty() {
            text.push_str("\n\n");
            text.push_str(comment);
        }
    }
    text
}

fn locate(s: &mut State, i: usize, tx: &mut Tx) {
    let Some(thread) = current(s) else {
        return;
    };
    let Some(citation) = thread.citations.get(i) else {
        return;
    };
    let spot =
        body(thread, &citation.source.message).and_then(|value| citation.source.locate(&value));
    if spot.is_none() {
        s.notice = Some("The original passage is missing or no longer unique.".into());
    }
    s.chat.conversation.find = None;
    show(s, spot, tx);
    tx.focus_when_shown(format!("chat-citation-comment-{i}"), false);
}

fn remove(s: &mut State, i: usize, tx: &mut Tx) {
    if current(s).is_some_and(|thread| i < thread.citations.len()) {
        current_mut(s).citations.remove(i);
        if s.chat.conversation.find.is_none() {
            s.chat.conversation.spot = None;
        }
        focus(tx);
    }
}

fn toggle(s: &mut State, i: usize, tx: &mut Tx) {
    if let Some(citation) = current_mut(s).citations.get_mut(i) {
        citation.expanded = !citation.expanded;
        if citation.expanded {
            tx.focus_when_shown_and_reveal(format!("chat-citation-comment-{i}"), false);
        } else {
            focus(tx);
        }
    }
}

fn key(s: &mut State, i: usize, event: &KeyEvent, tx: &mut Tx) -> bool {
    if current(s)
        .and_then(|thread| thread.citations.get(i))
        .is_none_or(|c| c.comment.is_composing())
    {
        return false;
    }
    match event.key {
        Key::Enter if event.mods.cmd || event.mods.ctrl || event.mods.logo => {
            composer::submit(s, tx)
        }
        Key::Escape => toggle(s, i, tx),
        _ => return false,
    }
    true
}

fn item(s: &State, i: usize, c: &Citation) -> El {
    let t = &s.theme;
    let per = |id: &str| format!("chat-citation-{id}-{i}");
    let title = c
        .source
        .text
        .split_whitespace()
        .take(40)
        .collect::<Vec<_>>()
        .join(" ");
    let mut block = col()
        .w_full()
        .min_w(0.)
        .px(8.)
        .py(3.)
        .border_sides([0., 0., 0., 2.], super::c(t.accent))
        .child(
            row()
                .w_full()
                .center_y()
                .gap(4.)
                .child(
                    tool(per("locate"), "reply", "Show source", 14., t)
                        .on_press(move |s: &mut State, tx: &mut Tx| locate(s, i, tx)),
                )
                .child(
                    button(per("passage"), title.clone(), t)
                        .min_w(0.)
                        .grow(1.)
                        .shrink()
                        .gap(6.)
                        .child(timeline::chevron(c.expanded, t))
                        .child(label(title, t.small_font, 500., t.text).shrink().truncate())
                        .on_press(move |s: &mut State, tx: &mut Tx| toggle(s, i, tx)),
                )
                .child(
                    tool(per("remove"), "x", "Remove citation", 14., t)
                        .on_press(move |s: &mut State, tx: &mut Tx| remove(s, i, tx)),
                ),
        );
    if c.expanded {
        let comment = text_input(
            &c.comment,
            TextStyle::new(t.chat_font, 400.).lh(t.chat_font * 1.45),
        )
        .key(per("comment"))
        .label("Comment on quote")
        .w_full()
        .min_h(44.)
        .wrap_anywhere()
        .reveal_caret_on_focus(true)
        .px(9.)
        .py(5.)
        .color(super::c(t.text))
        .max_len(MAX_QUOTE)
        .placeholder("Comment on this passage…", super::c(t.dim))
        .return_inserts_newline(true)
        .on_key_preview(move |s: &mut State, event, tx| key(s, i, event, tx))
        .on_input_change(move |s: &mut State, _| {
            let Some(citation) = current_mut(s).citations.get_mut(i) else {
                return;
            };
            if !fits(&citation.comment.text) {
                let mut count = 0;
                let prefix: String = citation
                    .comment
                    .text
                    .chars()
                    .take_while(|ch| {
                        count += ch.len_utf16();
                        count <= MAX_QUOTE
                    })
                    .collect();
                citation.comment.replace_text(&prefix);
            }
        })
        .on_edit_opt(move |s: &mut State| {
            Some(
                &mut s
                    .chat
                    .threads
                    .get_mut(s.active.as_deref()?)?
                    .citations
                    .get_mut(i)?
                    .comment,
            )
        });
        block = block.child(
            col()
                .key(per("comment-viewport"))
                .w_full()
                .min_h(44.)
                .max_h(110.)
                .scroll(ScrollSpec {
                    stick_bottom: false,
                })
                .child(comment),
        );
    }
    block
}

pub(in crate::chat) fn drafts(s: &State, thread: &Thread) -> Option<El> {
    if thread.citations.is_empty() {
        return None;
    }
    let mut list = col()
        .key("chat-citations")
        .w_full()
        .max_h(175.)
        .mt(6.)
        .gap(6.)
        .scroll(ScrollSpec {
            stick_bottom: false,
        });
    for (i, citation) in thread.citations.iter().enumerate() {
        list = list.child(item(s, i, citation));
    }
    Some(list)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::view::drafts::Store;

    fn select(body: &str, needle: &str) -> Selector {
        let at = body.rfind(needle).unwrap();
        let ranges = vec![at..at + needle.len()];
        Selector {
            message: "answer".into(),
            text: needle.into(),
            context: context(body, &ranges).unwrap(),
            digest: digest(body),
            ranges,
        }
    }

    #[test]
    fn exact_quotes_keep_duplicate_unicode_occurrences_and_ambiguous_edits_do_not_jump() {
        let body = "❄️ before **é** and **é** after";
        let selector = select(body, "é");
        let at = body.rfind('é').unwrap();
        let spot = selector.locate(body).unwrap();
        assert_eq!(spot.ranges, vec![at..at + 2]);
        let moved = "🌱 the unique **é** remains";
        let spot = selector.locate(moved).unwrap();
        assert_eq!(&moved[spot.ranges[0].clone()], "é");
        assert!(selector.locate("**é** then **é**").is_none());
        assert!(selector.locate("replaced").is_none());

        let a = "a".repeat(34);
        let b = "b".repeat(34);
        let text = format!("{a}chosen{b}");
        let selector = select(&text, "chosen");
        let changed = format!("chosen elsewhere\n\n{text}");
        assert_eq!(
            selector.locate(&changed).unwrap().ranges[0].start,
            changed.rfind("chosen").unwrap()
        );
    }

    #[test]
    fn quote_drafts_roundtrip_standalone_and_compose_like_the_original_client() {
        let saved = vec![
            Saved {
                source: select("prose\none\ntwo", "one\ntwo"),
                comment: "  explain  ".into(),
            },
            Saved {
                source: select("Hello world", "world"),
                comment: String::new(),
            },
        ];
        let mut thread = Thread {
            citations: restore(saved.clone()),
            ..Thread::default()
        };
        assert!(save(&thread).matches(&saved));
        assert_eq!(save(&thread).snapshot(), saved);
        let prompt = "Earlier assistant response:\n> one\n> two\n\nexplain\n\nEarlier assistant response:\n> world";
        assert_eq!(compose(&thread), prompt);
        thread.draft.replace_text(" note  ");
        assert_eq!(compose(&thread), format!("note\n\n{prompt}"));
        let key = digest("secret-owner");
        let mut value = json!({"version":1,"entries":{key.clone():{
            "target":{"key":key,"project":"","chat":true,"side":false},"updated":1,
            "text":"","agent":"","model":"","plan":false,"reattach":false,"citations":saved,
        }}});
        let read = |value: &Value| {
            serde_json::from_value::<Store>(value.clone())
                .unwrap()
                .validate()
                .is_ok()
        };
        assert!(read(&value));
        value["entries"][&key]["citations"][0]["comment"] = json!("🌟".repeat(4001));
        assert!(!read(&value));
        value["entries"][&key]
            .as_object_mut()
            .unwrap()
            .remove("citations");
        assert!(!read(&value));
        value["entries"][&key]["text"] = json!("existing text-only draft");
        assert!(read(&value));
    }

    #[test]
    fn quote_drafts_are_cleared_on_session_reuse_and_never_queued_on_recovery() {
        let mut state = session();
        let id = state.active.clone().unwrap();
        recovery::load(&mut state);
        let thread = current_mut(&mut state);
        thread.citations = restore(vec![Saved {
            source: select("abc", "bc"),
            comment: "why".into(),
        }]);
        crate::view::drafts::capture(&mut state);
        assert!(has_draft(&state, state.active().unwrap()));
        state.chat.threads.remove(&id);
        recovery::load(&mut state);
        let thread = current(&state).unwrap();
        assert_eq!(compose(thread), "Earlier assistant response:\n> bc\n\nwhy");
        assert!(thread.queue.is_empty() && thread.draft.text.is_empty() && !thread.sending);
        state
            .sessions
            .iter_mut()
            .find(|row| row.id == id)
            .unwrap()
            .created_at += 1;
        recovery::load(&mut state);
        assert!(current(&state).unwrap().citations.is_empty());
    }
}
