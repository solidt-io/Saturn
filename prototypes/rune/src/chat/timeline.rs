use super::*;
use rune_ui::{Live, Phase, ScrollPos};
use saturn_client::timeline::{
    Display, Entry, Kind, Row as Batch, Status, Visibility, WorkSummary, chat_rows,
};
use std::rc::Rc;

mod position;
mod read;
pub(crate) use position::restore;
const VIRTUAL: &str = "chat-virtual-rows";

pub(super) struct Scroll {
    thumb: Live<[f32; 4]>,
    max: f32,
    travel: f32,
    active: usize,
}

impl Default for Scroll {
    fn default() -> Self {
        Self {
            thumb: Live::new([0.; 4]),
            max: 0.,
            travel: 0.,
            active: 0,
        }
    }
}

impl Scroll {
    fn update(&mut self, pos: ScrollPos, n: usize) {
        let view = (pos.viewport[1] - 4.).max(1.);
        self.max = pos.max[1];
        let height = (view * pos.viewport[1] / (self.max + pos.viewport[1]).max(1.))
            .max(22.)
            .min(view);
        self.travel = view - height;
        let fraction = (pos.offset[1] / self.max.max(1.)).clamp(0., 1.);
        self.active = (n.saturating_sub(1) as f32 * fraction).round() as usize;
        self.thumb
            .set([2., 2. + self.travel * fraction, 6., height]);
    }

    fn bar(&self) -> El {
        col()
            .key("chat-scrollbar")
            .pin(None, Some(0.), Some(0.), Some(0.))
            .w(10.)
            .wheel_scrolls(LOG)
            .child(
                el().absolute(0., 0.)
                    .live_rect(&self.thumb)
                    .radius(4.)
                    .fill(c(0xffffff).alpha(0.10))
                    .hover(c(0xffffff).alpha(0.22)),
            )
            .on_drag(|s: &mut State, d, tx| {
                let scroll = &s.chat.scroll;
                if d.phase == Phase::Down {
                    let [_, top, _, height] = scroll.thumb.get();
                    d.data = if (top..=top + height).contains(&d.y) {
                        d.y - top
                    } else {
                        height / 2.
                    };
                }
                let fraction = ((d.y - d.data - 2.) / scroll.travel.max(1.)).clamp(0., 1.);
                tx.scroll_bar_to(LOG, 0., scroll.max * fraction);
            })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Row {
    Message(usize),
    Turn {
        prompt: usize,
        reply: usize,
        tools: usize,
    },
    Group {
        tool: usize,
        parts: Vec<usize>,
        summary: WorkSummary,
    },
    Card {
        item: usize,
        child: String,
    },
    Approval(usize),
    Working,
    Workspace,
}

fn key(kind: &str, id: &str) -> String {
    format!("chat-{kind}-{id}")
}

pub(super) fn entries(thread: &Thread) -> Vec<Entry<'_>> {
    thread
        .items
        .iter()
        .map(|item| {
            let kind = match item {
                Item::Reasoning { text, .. } => Kind::Reasoning {
                    empty: text.is_empty(),
                },
                Item::Tool {
                    name,
                    output,
                    status,
                    time,
                    ..
                } => Kind::Tool {
                    name,
                    output: output.as_deref(),
                    status: match status {
                        ToolStatus::Running => Status::Running,
                        ToolStatus::Done => Status::Done,
                        ToolStatus::Error => Status::Error,
                    },
                    started_at: time.started_at,
                    ended_at: time.ended_at,
                },
                _ => Kind::Message,
            };
            Entry {
                id: item.id(),
                kind,
            }
        })
        .collect()
}

// The user can collapse a whole successful turn. The SDK handles individual
// work batches, tasks and preferences both inside open turns and at the tail.
fn rows(s: &State, chat: &Thread) -> Vec<Row> {
    let items = &chat.items;
    let entries = entries(chat);
    let cards = crate::inspector::tasks::delegations(s, &entries);
    let display = Display {
        tools: s.preference("tool_calls").into(),
        reasoning: s.preference("reasoning").into(),
        live: items.last().filter(|_| chat.busy).map(Item::id),
    };
    let fold_turns =
        display.tools != Visibility::Expanded && display.reasoning != Visibility::Expanded;
    let mut result = Vec::new();
    let mut skip_until = 0;
    let mut grouped_until = 0;
    for row in chat_rows(&entries, display, |id| cards.contains_key(id)) {
        let i = match row {
            Batch::Item(i) => i,
            Batch::Work {
                tool,
                parts,
                summary,
            } => {
                if tool >= skip_until {
                    if parts.len() == 1
                        && display.live != Some(items[tool].id())
                        && (tool < grouped_until || summary.ms.is_none())
                    {
                        result.push(Row::Message(tool));
                    } else {
                        result.push(Row::Group {
                            tool,
                            parts,
                            summary,
                        });
                    }
                }
                continue;
            }
        };
        if i < skip_until {
            continue;
        }
        let item = &items[i];
        if let Some(task) = cards.get(item.id()) {
            if crate::inspector::tasks::show_card(s, task) {
                result.push(Row::Card {
                    item: i,
                    child: task.id.clone(),
                });
            }
            continue;
        }
        result.push(Row::Message(i));
        if !matches!(item, Item::User { .. }) || !fold_turns {
            continue;
        }
        let start = i + 1;
        let end = items[start..]
            .iter()
            .position(|it| matches!(it, Item::User { .. }))
            .map_or(items.len(), |n| start + n);
        if (chat.busy && end == items.len())
            || end < start + 2
            || !matches!(items[end - 1], Item::Assistant { .. })
        {
            continue;
        }
        let work = &items[start..end - 1];
        // A timed work batch without intermediate progress already has its
        // own duration. Keep the same disclosure when its final reply lands.
        if !work.iter().any(|it| matches!(it, Item::Assistant { .. }))
            && work
                .iter()
                .any(|it| matches!(it, Item::Tool{time,..} if time.started_at.is_some()))
        {
            continue;
        }
        let tools = work
            .iter()
            .filter(|it| display.tools != Visibility::Hidden && matches!(it, Item::Tool { .. }))
            .count();
        if (tools > 0
            || (display.reasoning != Visibility::Hidden
                && work
                    .iter()
                    .any(|it| matches!(it,Item::Reasoning{text,..} if !text.is_empty()))))
            && work.iter().all(|it| {
                !cards.contains_key(it.id())
                    && matches!(
                        it,
                        Item::Assistant { .. }
                            | Item::Reasoning { .. }
                            | Item::Tool {
                                status: ToolStatus::Done,
                                ..
                            }
                    )
            })
        {
            grouped_until=end-1;
            result.push(Row::Turn {
                prompt: i,
                reply: end - 1,
                tools,
            });
            if !s.chat.toggled.contains(&key("turn", item.id())) && !conversation::within(s, work) {
                skip_until = end - 1;
            }
        }
    }
    if !chat.busy && workspace::visible(s) {
        result.push(Row::Workspace);
    }
    result.extend((0..chat.approvals.len()).map(Row::Approval));
    if chat.busy
        && chat.approvals.is_empty()
        && !matches!(
            items.last(),
            Some(
                Item::Reasoning { .. }
                    | Item::Tool {
                        status: ToolStatus::Running,
                        ..
                    }
            )
        )
    {
        result.push(Row::Working);
    }
    result
}

/// Only items with their own visible message row may be selected from
/// the keyboard. In particular a collapsed turn hides intermediate replies.
pub(super) fn messages<'a>(s: &State, thread: &'a Thread) -> impl Iterator<Item=&'a Item> {
    rows(s, thread).into_iter().filter_map(|row| match row {
        Row::Message(i) => thread.items.get(i),
        _ => None,
    })
}

pub(super) fn row_for(s: &State, thread: &Thread, id: &str) -> Option<String> {
    let pos = thread.items.iter().position(|item| item.id() == id)?;
    rows(s, thread)
        .into_iter()
        .find(|row| match *row {
            Row::Message(i) => i == pos,
            Row::Group { ref parts, .. } => parts.contains(&pos),
            Row::Card { item, .. } => item == pos,
            _ => false,
        })
        .map(|row| row_key(&row, thread))
}

fn calls(n: usize) -> String {
    format!("{n} tool call{}", if n == 1 { "" } else { "s" })
}

fn duration(ms: u64) -> String {
    if ms < 1000 {
        return format!("{}ms", ms.max(1));
    }
    if ms < 10_000 {
        return format!("{}s", ((ms + 50) / 100) as f32 / 10.);
    }
    let s = ms.saturating_add(500) / 1000;
    [(s / 3600, "h"), (s / 60 % 60, "m"), (s % 60, "s")]
        .into_iter()
        .filter(|(n, _)| *n > 0)
        .map(|(n, unit)| format!("{n}{unit}"))
        .collect::<Vec<_>>()
        .join(" ")
}

fn row_key(item: &Row, thread: &Thread) -> String {
    match *item {
        Row::Message(i) => key("message", thread.items[i].id()),
        Row::Turn { prompt, .. } => key("summary", thread.items[prompt].id()),
        Row::Group { tool, .. } => key("tools", thread.items[tool].id()),
        Row::Card { item, .. } => key("message", thread.items[item].id()),
        Row::Approval(i) => key("approval", &thread.approvals[i].id),
        Row::Working => "chat-working".to_string(),
        Row::Workspace => "chat-workspace".to_string(),
    }
}

pub(super) fn render(s: &State, thread: &Thread, _cx: &mut Cx<State>) -> El {
    let t = &s.theme;
    let rows = Rc::new(rows(s, thread));
    if rows.is_empty() {
        return col()
            .grow(1.)
            .items_center()
            .pt(58.)
            .child(label(&t.empty_chat, t.chat_font, 400., t.muted).wrap());
    }
    let prompts: Vec<_> = rows
        .iter()
        .filter_map(|r| match r {
            Row::Message(i) if matches!(thread.items[*i], Item::User { .. }) => Some(*i),
            _ => None,
        })
        .collect();
    let n = prompts.len().min(55);
    let generation = s.chat.generation;
    let virtualized = rows.len() > 64;
    let mut log = col()
        .key(LOG)
        .role("log")
        .grow(1.)
        .min_h(0.)
        .shrink()
        .w_full()
        .scroll(ScrollSpec { stick_bottom: true })
        .on_scroll_offset_state(move |s: &mut State, pos, tx| {
            let scroll = &mut s.chat.scroll;
            let old = (s.chat.away, scroll.max > 0., scroll.active);
            scroll.update(pos, n);
            s.chat.away = pos.max[1] - pos.offset[1] > 18.;
            if old == (s.chat.away, scroll.max > 0., scroll.active) {
                tx.live_only();
            }
            if generation == s.chat.generation {
                position::save(s, pos.offset[1], virtualized, tx);
            }
        });
    if virtualized {
        // The small list path produces exact extents immediately. Window long
        // sessions so offscreen Markdown and tools need not be materialized.
        let keys = rows.clone();
        let data = rows.clone();
        log = log.child(col().key(VIRTUAL).w_full().virtual_rows(
            rows.len(),
            80.,
            move |state: &State, i| row_key(&keys[i], current(state).unwrap()).into(),
            move |state: &State, i| render_row(state, current(state).unwrap(), &data, i),
        ));
    } else {
        for i in 0..rows.len() {
            log = log.child(render_row(s, thread, &rows, i));
        }
    }
    let mut pane = col()
        .key("chat-timeline")
        .min_h(0.)
        .grow(1.)
        .shrink()
        .w_full()
        .child(log);
    if s.chat.scroll.max > 0. {
        pane = pane.child(s.chat.scroll.bar());
        if n > 1 {
            let mut rail = col()
                .pin(None, None, Some(12.), None)
                .top_frac(0.5)
                .mt(3. - 4. * n as f32);
            for j in 0..n {
                let i = prompts[j * (prompts.len() - 1) / (n - 1)];
                let Item::User { text, .. } = &thread.items[i] else {
                    continue;
                };
                let target = row_key(&Row::Message(i), thread);
                let active = j == s.chat.scroll.active;
                rail = rail.child(
                    row()
                        .key(format!("chat-rail-{i}"))
                        .role("button")
                        .label(text.chars().take(180).collect::<String>())
                        .size(22., 8.)
                        .pr(3.)
                        .justify_end()
                        .center_y()
                        .hover_group()
                        .child(
                            el().size(if active { 15. } else { 8. }, 2.)
                                .radius(1.)
                                .fill(c(if active { t.working } else { t.dim }))
                                .group_opacity(if active { 1. } else { 0.5 }, 1.),
                        )
                        .on_press(move |_: &mut State, tx: &mut Tx| tx.scroll_key_to(&target, 0.)),
                );
            }
            pane = pane.child(rail);
        }
    }
    if s.chat.away {
        pane = pane.child(
            tool("chat-latest", "down", "Jump to latest", 16., t)
                .pin(None, None, None, Some(6.))
                .left_frac(0.5)
                .ml(-14.)
                .fill(c(t.panel))
                .border(1., c(t.border))
                .on_press(|_: &mut State, tx: &mut Tx| scroll_to_end(tx)),
        );
    }
    pane
}

fn disclosure(s: &State, id: String, title: &str, initial: bool) -> (bool, El) {
    let open = initial ^ s.chat.toggled.contains(&id);
    let head = row()
        .key(id.clone())
        .role("button")
        .label(title.to_owned())
        .focusable(true)
        .center_y()
        .gap(7.)
        .on_press(move |s: &mut State| {
            if !s.chat.toggled.remove(&id) {
                s.chat.toggled.insert(id.clone());
            }
        });
    (open, head)
}

pub(super) fn chevron(open: bool, t: &Appearance) -> El {
    icon(if open { "chev-d" } else { "chev-r" }, 14., t.muted)
}

pub(super) fn small(value: impl Into<String>, t: &Appearance) -> El {
    label(value, t.small_font, 400., t.muted)
        .font(TextStyle::new(t.small_font, 400.).lh(t.small_font * 1.45))
}

fn render_row(s: &State, thread: &Thread, rows: &[Row], index: usize) -> El {
    let t = &s.theme;
    let entry = &rows[index];
    let items = &thread.items;
    let body = match *entry {
        Row::Card { item, ref child } => {
            crate::inspector::tasks::card(s, items[item].id(), child).unwrap_or_else(el)
        }
        Row::Message(i) => message(s, thread, &items[i], thread.busy && i + 1 == items.len()),
        Row::Approval(i) => approval::render(s, thread, &thread.approvals[i]),
        Row::Workspace => workspace::render(s),
        Row::Working => row()
            .center_y()
            .gap(8.)
            .child(el().size(7., 7.).radius(4.).fill(c(t.working)))
            .child(small(&t.busy, t)),
        Row::Turn {
            prompt,
            reply,
            tools,
        } => {
            let time = thread
                .turns
                .get(items[reply].id())
                .and_then(|v| v["ms"].as_u64());
            let title = time.map_or_else(
                || "Work details".to_string(),
                |ms| format!("Worked for {}", duration(ms)),
            );
            let (open, head) = disclosure(s, key("turn", items[prompt].id()), &title, false);
            let open = open || conversation::within(s, &items[prompt + 1..reply]);
            head.w_full()
                .h(t.small_font * 1.45 + 10.)
                .gap(6.)
                .child(small(title, t))
                .child(chevron(open, t))
                .child(spring())
                .child(small(
                    if tools > 0 {
                        calls(tools)
                    } else {
                        "Thinking".into()
                    },
                    t,
                ))
        }

        Row::Group {
            tool,
            ref parts,
            summary,
        } => {
            let last = parts.iter().rev().find_map(|&i| match &items[i] {
                Item::Tool { name, summary, .. } => {
                    Some(if summary.is_empty() { name } else { summary })
                }
                _ => None,
            });
            let running = thread.busy && parts.last() == items.len().checked_sub(1).as_ref()
                || parts.iter().any(|&i| {
                    matches!(
                        &items[i],
                        Item::Tool {
                            status: ToolStatus::Running,
                            ..
                        }
                    )
                });
            let timed = summary.ms.is_some() || running;
            let (mut title, steps) = summary.label();
            if running {
                title = "Working…".into();
            }
            if !timed {
                title = calls(summary.steps);
            }
            let (open, head) = disclosure(
                s,
                key("group", items[tool].id()),
                &title,
                (!timed && summary.failed > 0) || s.preference("tool_calls") == "expanded",
            );
            let open = open
                || parts
                    .iter()
                    .any(|&i| conversation::reveals(s, items[i].id()));
            let mut head = head.h(t.small_font * 1.45 + 7.5);
            if timed {
                head = head.w_full().min_w(0.);
                if running {
                    head = head.child(el().size(7., 7.).radius(4.).fill(c(t.working)));
                }
                head = head.child(small(title, t));
                if running
                    && !open
                    && let Some(step) = last
                {
                    head = head.child(mono(step, t.small_font, t.muted).shrink().truncate());
                }
                head = head.child(small(steps, t));
            } else {
                head = head
                    .self_start()
                    .child(chevron(open, t))
                    .child(small(title, t));
            }
            if summary.failed > 0 {
                head = head.child(label(
                    format!("{} failed", summary.failed),
                    t.small_font,
                    400.,
                    t.error,
                ));
            }
            if timed {
                head = head.child(chevron(open, t));
            }
            let mut block = col().w_full().child(head);
            if open {
                let mut lines = col()
                    .ml(5.5)
                    .pl(17.)
                    .border_sides([0., 0., 0., 1.], c(t.divider));
                for &i in parts {
                    let it = &items[i];
                    let line = if let Item::Tool { summary, .. } = it {
                        crate::view::components::decorate_text(
                            s,
                            "tool",
                            tool_row(s, it),
                            it.id(),
                            "tool",
                            summary,
                        )
                    } else {
                        message(s, thread, it, thread.busy && i + 1 == items.len())
                    };
                    lines = lines.child(line);
                }
                block = block.child(lines);
            } else {
                let images: Vec<_> = parts
                    .iter()
                    .filter_map(|&i| match &items[i] {
                        Item::Tool { images, .. } => Some(images),
                        _ => None,
                    })
                    .flatten()
                    .cloned()
                    .collect();
                if !images.is_empty() {
                    block =
                        block.child(pictures::strip(s, items[tool].id(), &images).mt(4.).ml(24.));
                }
            }
            block
        }
    };
    row()
        .key(row_key(entry, thread))
        .w_full()
        .justify_center()
        .pl(t.message_x)
        .pr(t.message_x + 9.)
        .pt(if index == 0 { 18. } else { t.message_y })
        .pb(if index + 1 == rows.len() { 17.5 } else { 0. })
        .child(
            col()
                .w_full()
                .min_w(0.)
                .max_w((t.message_width - 8.).max(1.))
                .child(body),
        )
}

fn message(s: &State, thread: &Thread, item: &Item, live: bool) -> El {
    let (role, text) = match item {
        Item::User { text, .. } => ("user", visible_prompt(text)),
        Item::Assistant { text, .. } => ("assistant", text.as_str()),
        Item::Reasoning { text, .. } => ("reasoning", text.as_str()),
        _ => ("other", ""),
    };
    let body = native_message(s, thread, item, live);
    let body = if matches!(item, Item::Tool { .. }) {
        body
    } else {
        conversation::watch(body, item.id())
    };
    let body = if s.chat.range.marked.contains(item.id()) || s.chat.range.cursor.as_deref()==Some(item.id()) {
        let t=&s.theme;
        col().w_full().key(key("selected",item.id())).radius(8.)
            .border(1., c(t.accent))
            .fill(c(t.selected).alpha(if s.chat.range.marked.contains(item.id()) {0.6} else {0.12}))
            .child(body)
    }else{body};
    crate::view::components::decorate_text(s, "message", body, item.id(), role, text)
}

fn native_message(s: &State, thread: &Thread, item: &Item, live: bool) -> El {
    let t = &s.theme;
    match item {
        Item::User { id, text, images } => {
            let text = visible_prompt(text);
            let mut bubble = col()
                .max_w(t.bubble_width)
                .shrink()
                .px(15.)
                .py(10.)
                .corners([t.bubble_radius, t.bubble_radius, 5., t.bubble_radius])
                .border(1., c(0xffffff).alpha(0.10))
                .fill(c(t.bubble))
                .hover_group();
            if let Some(images) = images.as_ref().filter(|a| !a.is_empty()) {
                bubble = bubble.child(pictures::strip(s, id, images).mb(if text.is_empty() {
                    0.
                } else {
                    8.
                }));
            }
            bubble = bubble
                .child(
                    conversation::plain(
                        s,
                        id,
                        conversation::Part::Text,
                        label(text, t.chat_font, 400., t.text),
                    )
                    .font(TextStyle::new(t.chat_font, 400.).lh(t.chat_font * 1.45))
                    .wrap()
                    .selectable(true),
                )
                .child(actions(t, id, text, true));
            row()
                .w_full()
                .justify_end()
                .pr(0.5)
                .child(row().max_w_frac(0.78).shrink().child(bubble))
        }
        Item::Assistant { id, text } => {
            let mut body = if thread
                .turns
                .get(id)
                .is_some_and(|record| record["plan"] == true)
            {
                plan::render(s, thread, id, text)
            } else {
                markdown::reply(s, text, id)
            }
            .hover_group();
            if !live && !text.is_empty() {
                body = body.child(actions(t, id, text, false));
            }
            let mut block = col().w_full().gap(t.message_y).child(body);
            if let Some(changes) = changes(s, thread, id) {
                block = block.child(changes);
            }
            block
        }
        Item::Reasoning { id, text } => {
            let title = if live { &t.thinking } else { &t.thought };
            let (open, mut head) = disclosure(
                s,
                key("thought", id),
                title,
                s.preference("reasoning") == "expanded",
            );
            let open = open || conversation::reveals(s, id);
            head = head.child(small(title, t)).child(chevron(open, t));
            if !open {
                head = head.child(
                    label(
                        text.chars()
                            .take(512)
                            .collect::<String>()
                            .trim_start_matches('#')
                            .trim_start()
                            .replace("**", ""),
                        t.small_font,
                        400.,
                        t.dim,
                    )
                    .shrink()
                    .truncate(),
                );
            }
            let mut body = col().w_full().child(head);
            if open {
                body = body.child(
                    markdown::render(text, id, s)
                        .key(key("thought-body", id))
                        .pl(10.)
                        .mt(4.)
                        .border_sides([0., 0., 0., 2.], c(t.border)),
                );
            }
            body
        }
        Item::Notice { text, tone, .. } => {
            let error = *tone == Tone::Error;
            col()
                .w_full()
                .px(10.)
                .py(6.)
                .radius(8.)
                .fill(if error {
                    c(t.error_panel)
                } else {
                    c(0xffffff).alpha(0.04)
                })
                .child(
                    conversation::plain(
                        s,
                        item.id(),
                        conversation::Part::Text,
                        label(
                            text,
                            t.small_font,
                            400.,
                            if error { t.error } else { t.muted },
                        ),
                    )
                    .wrap()
                    .selectable(true),
                )
        }
        Item::Tool { .. } => tool_row(s, item),
    }
}

fn actions(t: &Appearance, id: &str, text: &str, user: bool) -> El {
    let action = |name, title| tool(format!("chat-{title}-{id}"), name, title, 14., t);
    let message = id.to_owned();
    let text = Rc::new(text.to_owned());
    let copy = text.clone();
    let speech = text.clone();
    let bar = row()
        .px(4.)
        .py(1.)
        .gap(1.)
        .radius(8.)
        .fill(c(t.elevated))
        .border(1., c(t.divider))
        .group_opacity(0., 1.)
        .child(
            action(
                if user { "undo" } else { "branch" },
                if user {
                    "Rewind to prompt"
                } else {
                    "Fork from reply"
                },
            )
            .on_press(move |s: &mut State, tx: &mut Tx| rewind::branch(s, &message, user, tx)),
        )
        .child(
            action("copy", "Copy")
                .on_press(move |_: &mut State, tx: &mut Tx| tx.copy(copy.as_str())),
        )
        .child(
            action(
                if user { "pencil" } else { "reply" },
                if user { "Reuse prompt" } else { "Quote reply" },
            )
            .on_press(move |s: &mut State, tx: &mut Tx| {
                let quote = if user {
                    text.to_string()
                } else {
                    text.lines().map(|line| format!("> {line}\n")).collect()
                };
                insert(s, &quote, tx);
            }),
        );
    if user {
        bar.pin(None, Some(0.), None, None).right_frac(1.)
    } else {
        bar.child(
            action("volume", "Read aloud").on_press(move |s: &mut State, tx: &mut Tx| {
                crate::media::read(s, &speech, tx);
            }),
        )
        .pin(None, None, Some(0.), Some(-16.))
    }
}

pub(super) fn tool_title<'a>(name: &'a str, summary: &'a str) -> &'a str {
    if matches!(
        name.to_lowercase().as_str(),
        "bash" | "shell" | "exec_command" | "command" | "terminal"
    ) {
        summary
            .split_whitespace()
            .next()
            .unwrap_or(name)
            .rsplit('/')
            .next()
            .unwrap_or(name)
    } else {
        name
    }
}

fn tool_row(s: &State, it: &Item) -> El {
    let Item::Tool {
        id,
        name,
        summary,
        detail,
        status,
        output,
        images,
        ..
    } = it
    else {
        return el();
    };
    let t = &s.theme;
    let (glyph, color) = match status {
        ToolStatus::Error => ("✗", t.error),
        ToolStatus::Done => ("✓", t.idle),
        ToolStatus::Running => ("…", t.working),
    };
    let title = tool_title(name, summary);
    let (open, head) = disclosure(
        s,
        key("tool", id),
        title,
        s.preference("tool_calls") == "expanded",
    );
    let reveal = conversation::reveals(s, id);
    let open = open || reveal;
    let mut line = col().w_full().min_w(0.).child(
        head.w_full()
            .h(t.small_font * 1.53 + 6.)
            .ml(-8.)
            .px(8.)
            .gap(8.)
            .radius(6.)
            .hover(c(t.hover))
            .child(label(glyph, t.small_font, 400., color).w(12.))
            .child(
                conversation::plain(
                    s,
                    id,
                    conversation::Part::Title,
                    label(title, t.small_font, 600., t.text),
                )
                .max_w_frac(0.35)
                .truncate(),
            )
            .child(
                conversation::plain(
                    s,
                    id,
                    conversation::Part::Summary,
                    mono(summary, t.small_font, t.muted),
                )
                .grow(1.)
                .shrink()
                .truncate(),
            ),
    );
    if open {
        let mut content = col().w_full().gap(4.).padding(10.).child(
            conversation::plain(
                s,
                id,
                if detail.is_empty() || detail == summary {
                    conversation::Part::Summary
                } else {
                    conversation::Part::Detail
                },
                mono(
                    if detail.is_empty() { summary } else { detail },
                    t.small_font,
                    t.text,
                ),
            )
            .wrap()
            .selectable(true),
        );
        if let Some(body) = output.as_ref().filter(|x| !x.is_empty()) {
            content = content
                .child(read::copy(key("output-copy", id), "Copy tool output", body, t).self_end());
            let tail = if reveal {
                body.clone()
            } else {
                body.rmatch_indices('\n')
                    .nth(200)
                    .map_or_else(|| body.clone(), |(at, _)| format!("…{}", &body[at..]))
            };
            let text = mono(tail, t.small_font, t.muted).wrap().selectable(true);
            content = content.child(if reveal {
                conversation::plain(s, id, conversation::Part::Output, text)
            } else {
                text
            });
        }
        line = line.child(
            col()
                .key(key("output", id))
                .mt(4.)
                .max_h(360.)
                .fill(c(0xffffff).alpha(0.04))
                .radius(9.)
                .scroll(ScrollSpec {
                    stick_bottom: false,
                })
                .child(read::panel(s, it, content)),
        );
    }
    if !images.is_empty() {
        line = line.child(pictures::strip(s, id, images).mt(4.).mb(2.).ml(24.));
    }
    conversation::watch(line, id)
}
fn count(n: u64) -> String {
    let (unit, suffix) = match n {
        0..1000 => return n.to_string(),
        1000..999_500 => (1000., "k"),
        999_500..999_500_000 => (1_000_000., "m"),
        _ => (1_000_000_000., "b"),
    };
    let scaled = n as f64 / unit;
    let scale = if scaled < 10. { 10. } else { 1. };
    format!("{}{suffix}", (scaled * scale).round() / scale)
}

pub(super) fn counts(added: u64, removed: u64, t: &Appearance) -> El {
    row()
        .gap(7.)
        .center_y()
        .child(mono(format!("+{}", count(added)), t.small_font, t.idle))
        .child(mono(format!("−{}", count(removed)), t.small_font, t.error))
}

fn changes(s: &State, thread: &Thread, id: &str) -> Option<El> {
    let v = &thread.turns.get(id)?["changes"];
    let total = v["total"].as_u64()?;
    let skipped = v["skipped"].as_u64().unwrap_or_default();
    if total == 0 && skipped == 0 {
        return None;
    }
    let files = v["files"].as_array()?;
    let sum = |key: &str| files.iter().filter_map(|f| f[key].as_u64()).sum::<u64>();
    let title = format!(
        "Changes during this turn · {total} file{}",
        if total == 1 { "" } else { "s" }
    );
    let t = &s.theme;
    let (open, head) = disclosure(s, key("changes", id), &title, false);
    let line = |head: El| head.w_full().h(35.2).px(12.).hover(c(t.hover)).radius(10.);
    let mut card = col()
        .w_full()
        .py(1.)
        .border(1., c(t.divider))
        .radius(11.)
        .child(
            line(head)
                .child(chevron(open, t))
                .child(small(title, t))
                .child(spring())
                .child(counts(sum("added"), sum("removed"), t)),
        );
    if open {
        let mut rows = col().w_full();
        if skipped > 0 {
            rows = rows.child(
                small(format!("{skipped} files omitted from the preview."), t)
                    .px(13.)
                    .py(8.),
            );
        }
        for f in files {
            let Some(path) = f["path"].as_str() else {
                continue;
            };
            let (expanded, head) = disclosure(s, format!("chat-file-{id}-{path}"), path, false);
            rows = rows.child(
                line(head)
                    .child(chevron(expanded, t))
                    .child(small(path, t).grow(1.).shrink().truncate())
                    .child(counts(
                        f["added"].as_u64().unwrap_or(0),
                        f["removed"].as_u64().unwrap_or(0),
                        t,
                    )),
            );
            if expanded {
                let patch = f["patch"]
                    .as_str()
                    .filter(|x| !x.is_empty())
                    .unwrap_or("No patch available");
                let session_id = s.active.as_deref().unwrap_or_default();
                rows = rows.child(workspace::patch(
                    s,
                    session_id,
                    &format!("saved-{id}-{path}"),
                    path,
                    f["newFile"] == true || f["created"] == true,
                    patch,
                ));
                if let Some(restore) = rewind::file(s, thread, id, f) {
                    rows = rows.child(restore);
                }
            }
        }
        card = card.child(
            col()
                .key(key("files", id))
                .w_full()
                .max_h(420.)
                .scroll(ScrollSpec {
                    stick_bottom: false,
                })
                .border_sides([1., 0., 0., 0.], c(t.divider))
                .child(rows),
        );
    }
    Some(card)
}
