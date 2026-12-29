//! Native drag payloads are references. A drop into a draft never submits
//! it, opens an upload, or fetches a transcript.
use super::*;

#[derive(Clone)]
struct Thread {
    id: String,
    key: String,
}

impl Thread {
    fn new(s: &State, row: &Session) -> Self {
        Self {
            id: row.id.clone(),
            key: organize::key(s, row),
        }
    }
    fn current<'a>(&self, s: &'a State) -> Option<&'a Session> {
        organize::find(s, &self.id).filter(|r| !r.archived && organize::key(s, r) == self.key)
    }
}

fn links(s: &State, source: &Thread) -> Option<String> {
    let source = source.current(s)?;
    if source.view != SessionView::Chat {
        return None;
    }
    if !s.sidebar.org.selected.contains(&source.id) {
        return Some(crate::chat::links::uri(s, source));
    }
    let ids = &s.sidebar.org.selected;
    if ids.len() > 5 {
        return None;
    }
    let links = visible(s)
        .into_iter()
        .filter(|id| ids.contains(id))
        .filter_map(|id| organize::find(s, &id))
        .filter(|row| !row.archived && row.view == SessionView::Chat)
        .map(|r| crate::chat::links::uri(s, r))
        .collect::<Vec<_>>();
    (links.len() == ids.len()).then(|| links.join(" "))
}

pub(crate) fn composer(s: &State, field: El) -> El {
    let Some(destination) = s.active().map(|r| Thread::new(s, r)) else {
        return field;
    };
    let files = destination.clone();
    field
        .on_payload_drop_as(move |s: &mut State, source: &Thread, _, tx| {
            if destination.current(s).is_none() || s.active.as_ref() != Some(&destination.id) {
                return;
            }
            if let Some(text) = links(s, source) {
                crate::chat::insert(s, &text, tx);
            } else {
                s.notice = Some("Choose up to five visible conversations to link.".into());
            }
        })
        .on_drop_files(move |s: &mut State, paths, tx| {
            if files.current(s).is_some() && s.active.as_ref() == Some(&files.id) {
                crate::chat::stage_files(s, paths, tx);
            }
        })
}

pub(super) fn card(s: &State, row: &Session, mut card: El) -> El {
    let target = Thread::new(s, row);
    let pinned = s.sidebar.saved.pinned.contains(&target.key);
    if pinned || row.view == SessionView::Chat {
        card = card.drag_payload(target.clone());
    }
    if pinned {
        let over = target.clone();
        card = card.on_payload_drop_as(move |s: &mut State, source: &Thread, point, tx| {
            if source.current(s).is_some() && over.current(s).is_some() {
                organize::reorder(s, &source.key, &over.key, point.y > point.h * 0.5, tx);
            }
        });
    }
    if row.view == SessionView::Chat {
        card = card.on_drop_files(move |s: &mut State, files, tx| {
            if files.is_empty()
                || target
                    .current(s)
                    .is_none_or(|r| r.view != SessionView::Chat)
            {
                return;
            }
            if !s.root.has_slot(saturn_rune::ui::Slot::Chat)
                || crate::view::components::disabled(s, "chat")
                || crate::view::components::disabled(s, "composer")
            {
                s.error = Some("Enable the chat composer to attach files.".into());
                return;
            }
            s.open(&target.id, tx);
            if s.active.as_ref() == Some(&target.id) {
                crate::chat::stage_files(s, files, tx);
            }
        });
    }
    card
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn drag_keeps_the_source_identity_and_resolves_only_visible_selected_chats() {
        let mut s = State::from_options(crate::Options {
            bundled: true,
            ..Default::default()
        });
        let mut tx = Tx::default();
        s.drain(&mut tx);
        let source = Thread::new(&s, s.active().unwrap());
        let mut other = s.active().unwrap().clone();
        other.id = "other".into();
        s.put_session("", other.clone());
        let target = Thread::new(&s, &other);
        s.sidebar
            .org
            .selected
            .extend([source.id.clone(), target.id.clone()]);
        let text = links(&s, &source).unwrap();
        assert!(text.contains("saturn://thread/other") && text.contains("saturn://thread/0"));
        let before = s.sequence;
        s.sidebar.saved.pinned = vec![source.key.clone(), target.key.clone()];
        organize::reorder(&mut s, &target.key, &source.key, false, &mut tx);
        assert_eq!(s.sidebar.saved.pinned[0], target.key);
        organize::reorder(&mut s, &target.key, &source.key, true, &mut tx);
        assert_eq!(s.sidebar.saved.pinned[0], source.key);
        assert_eq!(before, s.sequence);
        other.created_at += 1;
        s.put_session("", other);
        assert!(links(&s, &target).is_none());
        s.sidebar.org.selected.insert("missing".into());
        assert!(links(&s, &source).is_none());
    }
}
