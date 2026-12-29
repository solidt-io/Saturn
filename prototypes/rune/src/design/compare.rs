//! Inspect saved and proposed renders together. The original conversation
//! is the only destination for proposal feedback, even after a project switch.
use super::view::button;
use super::*;
use crate::style::{c, label};
use rune_ui::{canvas, col, row};

fn proposal(s: &State) -> Option<&Proposal> {
    let id = s.design.review.as_ref()?.proposal?;
    s.design.proposals.iter().find(|p| p.id == id)
}

pub(super) fn author(s: &State) -> Option<&saturn_base::protocol::Session> {
    let row = proposal(s)?;
    chats(s)
        .find(|chat| chat.id == row.session && s.machine(&chat.id) == s.machine(&s.design.project))
}

fn targets(review: &Review) -> impl Iterator<Item = &str> {
    review
        .edit
        .preview
        .ids
        .iter()
        .map(String::as_str)
        .filter(|id| {
            !id.is_empty()
                && id.len() <= 128
                && !review.edit.preview.duplicates.contains(*id)
                && id
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
        })
}

fn element(s: &State) -> Option<&str> {
    let review = s.design.review.as_ref()?;
    targets(review).find(|id| Some(*id) == s.design.reference.as_deref())
}

fn next_element(s: &mut State, _: &mut Tx) {
    let Some(review) = s.design.review.as_ref() else {
        return;
    };
    let mut ids = targets(review);
    let next = if let Some(current) = element(s) {
        ids.find(|id| *id == current);
        ids.next()
    } else {
        ids.next()
    };
    s.design.reference = next.map(str::to_owned);
}

fn brief(s: &State) -> Option<String> {
    let saved = s.design.draft()?.base.version;
    let review = s.design.review.as_ref()?;
    let item = if let Some(row) = proposal(s) {
        format!("proposal #{} based on revision {}", row.id, row.version)
    } else if review.proposal.is_none() {
        format!("revision {}", review.edit.version)
    } else {
        return None;
    };
    let target = element(s).map_or_else(|| "the whole page".into(), |id| format!("element #{id}"));
    Some(format!(
        "I compared {item} with published revision {saved} on the 1200 × 800 canvas. Please revise {target}. Read the latest design and prepare a new proposal for review. Keep the published version unchanged.\n\n"
    ))
}

pub(super) fn reply(s: &mut State, tx: &mut Tx) {
    if s.page != "design" || s.design.busy || !s.design.comparing {
        return;
    }
    let Some(id) = author(s).map(|row| row.id.clone()) else {
        s.design.error =
            Some("The original proposal thread is unavailable. Copy the reference instead.".into());
        return;
    };
    let Some(prompt) = brief(s) else {
        return;
    };
    s.open(&id, tx);
    if s.active.as_deref() != Some(&id) {
        return;
    }
    s.dispatch("chat", tx);
    crate::chat::append_draft(s, &prompt, tx);
}

fn card(s: &State, edit: &Editor, side: &'static str, title: String, scale: f32) -> El {
    let sheet = col()
        .key(format!("design-compare-{side}"))
        .w_full()
        .aspect_ratio(1.5)
        .fill(c(0xffffff))
        .radius(9.)
        .clip_soft(0.)
        .child(edit.preview.render(scale, element(s)).absolute(0., 0.))
        .child(
            canvas(saturn_design::sketch(&edit.strokes, &[], scale))
                .absolute(0., 0.)
                .w_full()
                .h_full(),
        );
    col()
        .min_w(0.)
        .gap(8.)
        .child(label(title, 14., 600., s.theme.text).truncate())
        .child(sheet)
}

pub(super) fn render(s: &State, review: &Review, saved: &Draft, stack: bool) -> El {
    let t = &s.theme;
    let padding = (s.design.width * 0.025).clamp(16., 36.);
    let width = s.design.width - padding * 2.;
    let sheet_width = if stack { width } else { (width - 18.) / 2. };
    let scale = (sheet_width / 1200.).max(0.01);
    let a = card(
        s,
        &saved.edit,
        "saved",
        format!("Published  ·  v{}", saved.base.version),
        scale,
    );
    let title = review.proposal.map_or_else(
        || format!("History  ·  v{}", review.edit.version),
        |id| format!("Proposal  ·  #{id}"),
    );
    let b = card(s, &review.edit, "candidate", title, scale);
    let pair = if stack {
        col().child(a.w_full()).child(b.w_full())
    } else {
        row()
            .child(a.grow(1.).flex_basis(0.))
            .child(b.grow(1.).flex_basis(0.))
    };
    let mut actions = row()
        .w_full()
        .center_y()
        .gap(8.)
        .flex_wrap()
        .child(
            button(
                t,
                "compare-target",
                &element(s).map_or_else(|| "Whole page".into(), |id| format!("#{id}")),
                targets(review).next().is_some(),
                false,
                next_element,
            )
            .max_w(240.),
        )
        .child(button(
            t,
            "compare-copy",
            "Copy reference",
            true,
            false,
            |s, tx| {
                if let Some(text) = brief(s) {
                    tx.copy(text);
                    s.notice = Some("Copied design reference.".into());
                }
            },
        ));
    if let Some(chat) = author(s) {
        actions = actions
            .child(button(
                t,
                "compare-reply",
                "Draft feedback",
                !s.design.busy,
                true,
                reply,
            ))
            .child(
                label(format!("In {}", chat.title), 12., 400., t.muted)
                    .truncate()
                    .shrink(),
            );
    }
    let mut body=col().key("design-comparison").gap(12.).w_full()
        .child(pair.w_full().gap(18.)).child(actions)
        .child(label("Choose an element or the whole page. Feedback stays in your draft until you send it.",12.,400.,t.muted).wrap());
    if saved.edit.preview.limited || review.edit.preview.limited {
        body = body.child(
            label(
                "Some elements or styles are outside the native preview's limits.",
                12.,
                400.,
                t.waiting,
            )
            .wrap(),
        );
    }
    body
}
