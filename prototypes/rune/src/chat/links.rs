//! Saturn thread references carry a reference only. Resolve the user's own
//! unquoted links after explicit consent, and bind the reply to its exact
//! source session and destination draft.
use super::*;
use saturn_base::protocol::Session;

const PREFIX: &str = "saturn://thread/";
const BOUNDARY: &str = "\n\n--- Linked Saturn threads (context only) ---\n";
const MAX_LINKS: usize = 5;
const MAX_CONTEXT: usize = 80_000;
type Send = Box<dyn FnOnce(&mut State, String, &mut Tx)>;

pub(super) fn strip(text: &str) -> &str {
    text.split_once(BOUNDARY).map_or(text, |(draft, _)| draft)
}

fn bare<'a>(machine: &str, id: &'a str) -> &'a str {
    if !machine.is_empty()
        && id.starts_with('@')
        && let Some((_, raw)) = id.split_once(':')
    {
        raw
    } else {
        id
    }
}

/// Preserve legacy local URLs. A scoped ID like @1:sid is transient and could
/// point to a different machine after reconnecting in a different order.
pub(crate) fn uri(s: &State, row: &Session) -> String {
    let owner = s.machine(&row.id);
    let id = if owner.is_empty() {
        row.id.clone()
    } else {
        json!([owner, bare(owner, &row.id), row.created_at]).to_string()
    };
    let encoded = url::form_urlencoded::byte_serialize(id.as_bytes())
        .collect::<String>()
        .replace('+', "%20")
        .replace('.', "%2E")
        .replace('*', "%2A");
    format!("{PREFIX}{encoded}")
}

fn decoded(raw: &str) -> Option<String> {
    if raw.is_empty()
        || raw.len() > 4096
        || !raw
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_' | b'%' | b'~'))
    {
        return None;
    }
    let bytes = raw.as_bytes();
    if bytes.iter().enumerate().any(|(i, b)| {
        *b == b'%'
            && !bytes
                .get(i + 1..i + 3)
                .is_some_and(|pair| pair.iter().all(u8::is_ascii_hexdigit))
    }) {
        return None;
    }
    let encoded = format!("id={raw}");
    let id = url::form_urlencoded::parse(encoded.as_bytes())
        .next()?
        .1
        .into_owned();
    (!id.contains('\u{fffd}') && !id.chars().any(char::is_control)).then_some(id)
}

pub(super) fn resolve<'a>(s: &'a State, raw: &str) -> Option<&'a Session> {
    let id = decoded(raw)?;
    let named = serde_json::from_str::<(String, String, i64)>(&id).ok();
    s.sessions.iter().find(|r| {
        if r.view != SessionView::Chat || r.archived {
            return false;
        }
        let machine = s.machine(&r.id);
        match &named {
            Some((owner, key, created)) => {
                !owner.is_empty()
                    && machine == owner
                    && *created == r.created_at
                    && bare(machine, &r.id) == key
            }
            None => machine.is_empty() && !id.starts_with('@') && r.id == id,
        }
    })
}

pub(crate) fn candidate(text: &str) -> bool {
    strip(text)
        .lines()
        .any(|line| !line.trim_start().starts_with('>') && line.contains(PREFIX))
}

#[derive(Clone, Debug)]
struct Source {
    machine: String,
    id: String,
    created: i64,
    title: String,
    url: String,
}

impl Source {
    fn valid(&self, s: &State) -> bool {
        s.machine(&self.id) == self.machine
            && s.sessions.iter().any(|r| {
                r.id == self.id
                    && r.created_at == self.created
                    && r.title == self.title
                    && !r.archived
                    && r.view == SessionView::Chat
            })
    }
    fn name(&self) -> String {
        format!(
            "{} · {}",
            if self.machine.is_empty() {
                "Local"
            } else {
                &self.machine
            },
            self.title
        )
    }
}

fn sources(s: &State, draft: &str) -> Result<Vec<Source>, String> {
    let mut list = vec![];
    let mut seen = HashSet::new();
    for line in strip(draft)
        .lines()
        .filter(|line| !line.trim_start().starts_with('>'))
    {
        for suffix in line.split(PREFIX).skip(1) {
            let raw = suffix
                .split(|c: char| !c.is_ascii_alphanumeric() && !matches!(c, '-' | '_' | '%' | '~'))
                .next()
                .unwrap_or_default();
            if suffix[raw.len()..].starts_with(['&', '/', '?', '#', ':', '=']) {
                return Err("Invalid thread link. Copy its link again from an open chat.".into());
            }
            let row = resolve(s, raw)
                .ok_or("A linked thread is unavailable. Copy its link again from an open chat.")?;
            if !seen.insert(row.id.as_str()) {
                continue;
            }
            if list.len() >= MAX_LINKS {
                return Err("Link at most five threads per message.".into());
            }
            list.push(Source {
                machine: s.machine(&row.id).into(),
                id: row.id.clone(),
                created: row.created_at,
                title: row.title.clone(),
                url: uri(s, row),
            });
        }
    }
    Ok(list)
}

pub(super) struct Review {
    draft: String,
    destination: String,
    sources: Vec<Source>,
    messages: Vec<Option<String>>,
    ticket: Option<u64>,
    send: Send,
}

pub(crate) fn review(
    s: &mut State,
    draft: String,
    destination: String,
    tx: &mut Tx,
    send: impl FnOnce(&mut State, String, &mut Tx) + 'static,
) {
    if s.chat.review.is_some() {
        return;
    }
    let list = match sources(s, &draft) {
        Ok(list) if list.is_empty() => return send(s, draft, tx),
        Ok(list) => list,
        Err(error) => {
            s.error = Some(error);
            return;
        }
    };
    s.chat.review = Some(Review {
        draft,
        destination,
        messages: vec![None; list.len()],
        sources: list,
        ticket: None,
        send: Box::new(send),
    });
    tx.focus_when_shown("thread-link-cancel", false);
}

pub(crate) fn visible(s: &State) -> bool {
    s.chat.review.is_some()
}

fn cancel(s: &mut State, _: &mut Tx) {
    s.chat.review = None;
}

fn context(source: &Source, reply: crate::client::Reply, limit: usize) -> Result<String, String> {
    let chat = decode(reply, &source.id)?;
    if !chat.ready {
        return Err("The conversation is still loading.".into());
    }
    let mut excerpts = Vec::new();
    let mut remaining = limit.saturating_sub(source.url.len() + 96);
    for item in chat.items.into_iter().rev() {
        let (role, text) = match item {
            Item::User { text, .. } => ("User", visible_prompt(&text).to_owned()),
            Item::Assistant { text, .. } => ("Assistant", strip(&text).to_owned()),
            _ => continue,
        };
        let text = text.trim();
        if text.is_empty() {
            continue;
        }
        let max = remaining.saturating_sub(role.len() + 6);
        if max == 0 {
            break;
        }
        let from = text.ceil_char_boundary(text.len().saturating_sub(max));
        let quoted = text[from..]
            .replace("\r\n", "\n")
            .replace('\r', "\n")
            .replace('\n', "\n> ");
        let from = quoted.ceil_char_boundary(quoted.len().saturating_sub(max));
        let chunk = format!("> {role}: {}", &quoted[from..]);
        remaining = remaining.saturating_sub(chunk.len() + 2);
        excerpts.push(chunk);
    }
    if excerpts.is_empty() {
        return Err("The linked conversation contains no messages.".into());
    }
    excerpts.reverse();
    Ok(format!(
        "{}\n\nRecent messages for context only\n{}",
        source.url,
        excerpts.join("\n\n")
    ))
}

fn received(s: &mut State, index: usize, ticket: u64, result: crate::client::Reply, tx: &mut Tx) {
    let Some(review) = s.chat.review.as_ref().filter(|r| r.ticket == Some(ticket)) else {
        return;
    };
    let Some(source) = review.sources.get(index) else {
        return;
    };
    if !review.sources.iter().all(|source| source.valid(s)) {
        s.error = Some("A linked conversation changed. Review the links and try again.".into());
        cancel(s, tx);
        return;
    }
    let text = match context(source, result, MAX_CONTEXT / review.sources.len()) {
        Ok(text) => text,
        Err(e) => {
            s.error = Some(format!("{} · {e}", source.name()));
            cancel(s, tx);
            return;
        }
    };
    let r = s.chat.review.as_mut().unwrap();
    r.messages[index] = Some(text);
    if r.messages.iter().all(Option::is_some) {
        let review = s.chat.review.take().unwrap();
        let mut prompt = review.draft;
        prompt.push_str(BOUNDARY);
        prompt.push_str(
            &review
                .messages
                .into_iter()
                .flatten()
                .collect::<Vec<_>>()
                .join("\n\n"),
        );
        (review.send)(s, prompt, tx);
    }
}

fn include(s: &mut State, tx: &mut Tx) {
    let Some(review) = s.chat.review.as_ref().filter(|r| r.ticket.is_none()) else {
        return;
    };
    if !review.sources.iter().all(|source| source.valid(s)) {
        s.error = Some("A linked conversation changed. Review the links and try again.".into());
        cancel(s, tx);
        return;
    }
    let sources = review.sources.clone();
    let ticket = s.sequence.wrapping_add(1);
    s.chat.review.as_mut().unwrap().ticket = Some(ticket);
    for (index, source) in sources.into_iter().enumerate() {
        s.request(
            &source.machine,
            "chat.get",
            json!({"id":source.id}),
            move |s, r, tx| received(s, index, ticket, r, tx),
        );
    }
    tx.request_poll();
}

pub(crate) fn modal(s: &State, cx: &Cx<State>) -> Option<El> {
    let review = s.chat.review.as_ref()?;
    let t = &s.theme;
    let loading = review.ticket.is_some();
    let submit = button("thread-link-include", "Include and send", t)
        .fill(c(t.selected))
        .child(label(
            if loading {
                "Reading…"
            } else {
                "Include and send"
            },
            13.,
            560.,
            t.text,
        ))
        .on_press(include);
    let mut body=col().key("thread-link-review").role("dialog").label("Share thread context?")
        .modal_tx(true,cancel).w(470.).max_w_frac(0.94).max_h((cx.window_height()-36.).max(200.))
        .scroll(ScrollSpec::default()).padding(18.).gap(12.).radius(12.).fill(c(t.elevated)).border(1.,c(t.border))
        .child(label("Share thread context?",17.,600.,t.text))
        .child(label("Include recent user and assistant messages from these conversations with this prompt?",13.,400.,t.muted).wrap());
    for src in &review.sources {
        body = body.child(label(src.name(), 13., 550., t.text).truncate());
    }
    body = body
        .child(
            label(
                format!("Send to {}", review.destination),
                13.,
                500.,
                t.accent,
            )
            .wrap(),
        )
        .child(
            row()
                .w_full()
                .center_y()
                .gap(8.)
                .child(spring())
                .child(
                    button("thread-link-cancel", "Cancel", t)
                        .child(label("Cancel", 13., 500., t.text))
                        .on_press(cancel),
                )
                .child(if loading { submit.inert() } else { submit }),
        );
    Some(
        col()
            .pin(Some(0.), Some(0.), Some(0.), Some(0.))
            .center()
            .fill(c(0x000000).alpha(0.54))
            .child(body),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    fn sample() -> (State, Tx) {
        let mut s = State::from_options(crate::Options {
            bundled: true,
            ..Default::default()
        });
        let mut tx = Tx::default();
        s.drain(&mut tx);
        (s, tx)
    }
    fn reply(id: &str, text: &str) -> crate::client::Reply {
        Ok(json!({"sessionId":id,"items":[
           {"id":"p","kind":"assistant","text":"Initial advice"},
           {"id":"h","kind":"reasoning","text":"Not for sharing"},
           {"id":"s","kind":"user","text":text}],
           "busy":false,"ready":true}))
    }

    #[test]
    fn stable_links_resolve_across_route_changes_and_reject_cross_machine_aliases() {
        let (mut s, _) = sample();
        let mut remote = s.active().unwrap().clone();
        remote.id = "@1:X* %&.ø".into();
        s.put_session("Mars", remote.clone());
        let target = uri(&s, &remote);
        assert!(target.starts_with(PREFIX));
        assert_eq!(
            sources(&s, &format!("({target}). {target}")).unwrap().len(),
            1
        );
        assert!(sources(&s, "saturn://thread/@1%3A0").is_err());
        s.sessions.retain(|row| row.id != remote.id);
        remote.id = "@9:X* %&.ø".into();
        s.put_session("Odin", remote.clone());
        assert!(sources(&s, &target).is_err());
        s.put_session("Mars", remote.clone());
        let found = sources(&s, &target).unwrap();
        assert_eq!(found[0].id, remote.id);
        remote.created_at += 1;
        s.put_session("Mars", remote);
        assert!(!found[0].valid(&s));
        assert!(sources(&s, &target).is_err());
    }

    #[test]
    fn only_direct_distinct_unquoted_links_are_eligible() {
        let (mut s, _) = sample();
        let mut row = s.active().unwrap().clone();
        let mut draft = String::new();
        for n in 0..=MAX_LINKS {
            row.id = format!("linked-{n}");
            s.put_session("", row.clone());
            draft.push_str(&format!("{PREFIX}{} ", row.id));
        }
        assert!(sources(&s, &draft).is_err());
        assert!(!candidate(&format!("> {draft}{BOUNDARY}{draft}")));
        let direct = format!("{PREFIX}linked-1\n  > {draft}{BOUNDARY}{draft}");
        assert_eq!(sources(&s, &direct).unwrap().len(), 1);
        for bad in [
            "",
            "%",
            "%x",
            "%1G",
            "%FF",
            "%00",
            "linked-1/path",
            "linked-1&x",
            "linked-1?x",
            "linked-1:id",
        ] {
            assert!(sources(&s, &format!("{PREFIX}{bad}")).is_err(), "{bad}");
        }
    }

    #[test]
    fn excerpts_are_quoted_unicode_safe_and_exclude_nested_links_and_reasoning() {
        let (s, _) = sample();
        let url = uri(&s, s.active().unwrap());
        let source = &sources(&s, &url).unwrap()[0];
        let raw = format!("Message\r\nTwo\rThree{BOUNDARY}Another person's words");
        let text = context(source, reply(&source.id, &raw), 2048).unwrap();
        assert!(text.contains("> Assistant: Initial advice"));
        assert!(text.contains("> User: Message\n> Two\n> Three"));
        assert!(!text.contains("Not for sharing") && !text.contains("Another person's words"));
        let text = context(source, reply(&source.id, &"æ🐦\n".repeat(4096)), 1001).unwrap();
        assert!(text.len() <= 1001);
        assert!(text.lines().skip(3).all(|line| line.starts_with("> ")));
        assert!(context(source, reply("different", "text"), 2048).is_err());
    }

    #[test]
    fn an_explicit_review_can_only_send_once_and_late_results_cannot_cross_cancellation() {
        let (mut s, mut tx) = sample();
        let id = s.active.clone().unwrap();
        let uri = uri(&s, s.active().unwrap());
        let ask = |s: &mut State, tx: &mut Tx| {
            review(s, uri.clone(), "destination".into(), tx, |s, text, _| {
                s.notice = Some(text)
            });
        };
        let initial = s.sequence;
        ask(&mut s, &mut tx);
        assert_eq!(s.sequence, initial);
        include(&mut s, &mut tx);
        let old = s.sequence;
        include(&mut s, &mut tx);
        assert_eq!(s.sequence, old);
        cancel(&mut s, &mut tx);
        ask(&mut s, &mut tx);
        include(&mut s, &mut tx);
        let new = s.sequence;
        assert_ne!(old, new);
        received(&mut s, 0, old, reply(&id, "stale"), &mut tx);
        assert!(visible(&s));
        received(&mut s, 0, new, reply(&id, "fresh"), &mut tx);
        assert!(!visible(&s));
        let sent = s.notice.take().unwrap();
        assert!(sent.contains("fresh") && !sent.contains("stale"));
        received(&mut s, 0, new, reply(&id, "duplicate"), &mut tx);
        assert!(s.notice.is_none());
        ask(&mut s, &mut tx);
        include(&mut s, &mut tx);
        s.sessions
            .iter_mut()
            .find(|r| r.id == id)
            .unwrap()
            .title
            .push('!');
        let latest = s.sequence;
        received(&mut s, 0, latest, reply(&id, "changed"), &mut tx);
        assert!(!visible(&s));
        assert!(s.notice.is_none() && s.error.unwrap().contains("changed"));
    }
}
