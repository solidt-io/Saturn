//! Search active transcript contents without replacing locally matched rows.
//! The search hosts and revision belong to the query at the time of input.
use super::*;
use saturn_base::protocol::{MARK_CLOSE, MARK_OPEN, SessionHit};
use std::time::Duration;

#[derive(Default)]
pub(super) struct Search {
    query: String,
    hosts: Vec<String>,
    due: Option<f64>,
    revision: u64,
    snippets: HashMap<String, (i64, String)>,
}

pub(crate) fn plain(text: &str) -> String {
    text.chars()
        .take(640)
        .collect::<String>()
        .replace(MARK_OPEN, "")
        .replace(MARK_CLOSE, "")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

pub(super) fn snippet<'a>(s: &'a State, row: &Session) -> Option<&'a str> {
    let search = &s.sidebar.search;
    if !s.sidebar.searching || search.query != s.sidebar.input.text.trim() {
        return None;
    }
    let (created, text) = search.snippets.get(&row.id)?;
    (*created == row.created_at).then_some(text)
}

fn finish(s: &mut State, machine: &str, revision: u64, reply: crate::client::Reply) {
    let search = &s.sidebar.search;
    if !s.sidebar.searching
        || search.revision != revision
        || search.query != s.sidebar.input.text.trim()
        || !search.hosts.iter().any(|key| key == machine)
    {
        return;
    }
    let Ok(data) = reply else {
        return;
    };
    let Ok(rows) = serde_json::from_value::<Vec<SessionHit>>(data) else {
        return;
    };
    for hit in rows.into_iter().take(80) {
        let Some(text) = hit.snippet.as_deref().map(plain).filter(|t| !t.is_empty()) else {
            continue;
        };
        let session = hit.session;
        if session.archived || s.machine(&session.id) != machine {
            continue;
        }
        if organize::find(s, &session.id).is_some_and(|r| {
            !r.archived && r.project_id == session.project_id && r.created_at == session.created_at
        }) {
            s.sidebar
                .search
                .snippets
                .insert(session.id, (session.created_at, text));
        }
    }
}

pub(super) fn tick(s: &mut State, tx: &mut Tx) -> bool {
    let query = if s.sidebar.searching && !s.sample {
        s.sidebar.input.text.trim()
    } else {
        ""
    };
    let hosts = if query.is_empty() {
        vec![]
    } else {
        s.machines
            .iter()
            .filter(|m| m.online && s.sidebar.host.as_ref().is_none_or(|name| name == &m.name))
            .map(|m| m.key.clone())
            .collect::<Vec<_>>()
    };
    let slot = &mut s.sidebar.search;
    let now = tx.clock();
    if slot.query != query || slot.hosts != hosts {
        slot.query = query.to_owned();
        slot.hosts = hosts;
        slot.revision = slot.revision.wrapping_add(1);
        slot.snippets.clear();
        slot.due = (!query.is_empty()).then_some(now + 0.18);
        if slot.due.is_some() {
            tx.wake_after(Duration::from_millis(185));
        }
        return true;
    }
    let Some(due) = slot.due else {
        return false;
    };
    if due > now {
        tx.wake_after(Duration::from_secs_f64(due - now));
        return false;
    }
    slot.due = None;
    let revision = slot.revision;
    let params = json!({"query":query,"limit":80});
    for machine in hosts {
        s.request(
            &machine.clone(),
            "sessions.search",
            params.clone(),
            move |s, v, _| finish(s, &machine, revision, v),
        );
    }
    tx.request_poll();
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn search_never_attaches_archives_stale_queries_or_foreign_session_text() {
        let mut s = State::from_options(crate::Options {
            bundled: true,
            ..Default::default()
        });
        s.drain(&mut Tx::default());
        let mut row = s.active().unwrap().clone();
        s.sidebar.searching = true;
        s.sidebar.input = TextEdit::new("term");
        s.sidebar.search.query = "term".into();
        s.sidebar.search.revision = 2;
        s.sidebar.search.hosts = vec![String::new(), "lab".into()];
        let response =
            |row: &Session| Ok(json!([{"session":row,"snippet":"prior \u{1}term\u{2}\n tail"}]));
        finish(&mut s, "lab", 2, response(&row));
        finish(&mut s, "", 1, response(&row));
        row.archived = true;
        finish(&mut s, "", 2, response(&row));
        assert!(snippet(&s, &row).is_none());
        row.archived = false;
        finish(&mut s, "", 2, response(&row));
        assert_eq!(snippet(&s, &row), Some("prior term tail"));
        row.created_at += 1;
        assert!(snippet(&s, &row).is_none());
        row.created_at -= 1;
        s.sidebar.input.clear();
        assert!(snippet(&s, &row).is_none());
    }
}
