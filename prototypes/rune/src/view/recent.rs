//! Ctrl+Tab keeps the visible tab order inside a split workspace. With a
//! single pane (or a page covering it) it cycles the window's recent threads.
use super::*;
use rune_ui::ScrollSpec;
use saturn_base::protocol::SessionKind;
use std::time::Duration;

const LIMIT: usize = 10;
const DELAY: f64 = 0.18;

#[derive(Clone, PartialEq, Eq)]
struct Visit {
    id: String,
    machine: String,
    project: String,
    created: i64,
}

impl Visit {
    fn new(s: &State, r: &Session) -> Self {
        Self {
            id: r.id.clone(),
            machine: s.machine(&r.id).to_owned(),
            project: r.project_id.clone(),
            created: r.created_at,
        }
    }

    fn matches(&self, s: &State, r: &Session) -> bool {
        self.id == r.id
            && self.machine == s.machine(&r.id)
            && self.project == r.project_id
            && self.created == r.created_at
            && root(s, r)
    }

    fn find<'a>(&self, s: &'a State) -> Option<&'a Session> {
        s.sessions.iter().find(|r| self.matches(s, r))
    }
}

fn root(s: &State, r: &Session) -> bool {
    !r.archived && owner_of(s, r).is_none()
}

#[derive(Default)]
pub(super) struct Recent {
    visits: VecDeque<Visit>,
    popup: Option<Popup>,
}

struct Popup {
    order: Vec<Visit>,
    selected: usize,
    covered: bool,
    show_at: f64,
    shown: bool,
}

fn remember(s: &mut State) {
    if !s.page.is_empty() || s.ui.home {
        return;
    }
    let Some(row) = s.workspace_session() else {
        return;
    };
    if !root(s, row)
        || s.ui
            .recent
            .visits
            .front()
            .is_some_and(|last| last.matches(s, row))
    {
        return;
    }
    let current = Visit::new(s, row);
    let list = &mut s.ui.recent.visits;
    list.retain(|v| v.id != current.id);
    list.push_front(current);
    list.truncate(LIMIT);
}

fn popup(s: &State, back: bool, now: f64) -> Option<Popup> {
    let mut order =
        s.ui.recent
            .visits
            .iter()
            .filter(|v| v.find(s).is_some())
            .cloned()
            .collect::<Vec<_>>();
    let visited = order.len();
    if visited < LIMIT {
        let mut rest = s
            .sessions
            .iter()
            .filter(|r| {
                r.kind == SessionKind::Agent
                    && r.parent_id.is_none()
                    && root(s, r)
                    && !order.iter().any(|v| v.id == r.id)
            })
            .collect::<Vec<_>>();
        rest.sort_by_key(|r| std::cmp::Reverse(r.last_activity));
        order.extend(
            rest.into_iter()
                .take(LIMIT - visited)
                .map(|r| Visit::new(s, r)),
        );
    }
    let covered = !s.page.is_empty()
        || s.ui.home
        || !s
            .workspace_session()
            .is_some_and(|r| order.first().is_some_and(|v| v.matches(s, r)));
    if order.is_empty() || (order.len() == 1 && !covered) {
        return None;
    }
    let selected = if covered {
        0
    } else if !back {
        1
    } else if visited >= 2 {
        visited - 1
    } else {
        order.len() - 1
    };
    Some(Popup {
        order,
        selected,
        covered,
        shown: false,
        show_at: now + DELAY,
    })
}

pub(super) fn opened(s: &State) -> bool {
    s.ui.recent.popup.is_some()
}

pub(super) fn cancel(s: &mut State, _: &mut Tx) {
    s.ui.recent.popup = None;
}

fn choose(s: &mut State, clicked: Option<usize>, tx: &mut Tx) {
    let Some(list) = s.ui.recent.popup.take() else {
        return;
    };
    let index = clicked.unwrap_or(list.selected);
    if index == 0 && !list.covered {
        return;
    }
    if let Some(target) = list.order.get(index)
        && target.find(s).is_some()
    {
        s.open(&target.id, tx);
        remember(s);
    }
}

fn reveal(list: &mut Popup, tx: &mut Tx) {
    list.shown = true;
    tx.scroll_into_view(format!("recent-{}", list.selected));
    tx.instant();
}

pub(super) fn begin(s: &mut State, back: bool, tx: &mut Tx) {
    remember(s);
    s.ui.recent.popup = popup(s, back, tx.clock());
    if !opened(s) {
        return;
    }
    // Non-keyboard bindings (e.g. a command palette invocation) have no
    // pending modifier release and should switch immediately.
    if !tx.mods().ctrl {
        choose(s, None, tx);
    } else {
        tx.wake_after(Duration::from_millis(32));
    }
}

pub(super) fn tick(s: &mut State, tx: &mut Tx) -> bool {
    if !opened(s) {
        remember(s);
        return false;
    }
    if !tx.mods().ctrl {
        choose(s, None, tx);
        return true;
    }
    // The host can deliver a modifier release without an explicit key-up.
    tx.wake_after(Duration::from_millis(32));
    let list = s.ui.recent.popup.as_mut().unwrap();
    if !list.shown && tx.clock() >= list.show_at {
        reveal(list, tx);
        return true;
    }
    false
}

pub(super) fn key(s: &mut State, event: &KeyEvent, tx: &mut Tx) -> bool {
    if !opened(s) {
        return false;
    }
    if event.key == Key::Escape {
        cancel(s, tx);
        return true;
    }
    if !event.mods.ctrl {
        choose(s, None, tx);
        return false;
    }
    if event.key == Key::Enter {
        choose(s, None, tx);
        return true;
    }
    let back = match s.commands.binding(event, tx) {
        Some("tab.next") => false,
        Some("tab.prev") => true,
        _ if event.key == Key::Tab => event.mods.shift,
        _ => return false,
    };
    let list = s.ui.recent.popup.as_mut().unwrap();
    let count = list.order.len();
    list.selected = (list.selected + if back { count - 1 } else { 1 }) % count;
    reveal(list, tx);
    true
}

pub(super) fn render(s: &State, cx: &Cx<State>) -> Option<El> {
    let list = s.ui.recent.popup.as_ref().filter(|p| p.shown)?;
    let t = &s.theme;
    let width = (cx.window_width() * 0.9).min(440.);
    let mut body = col()
        .key("recent-threads")
        .role("listbox")
        .label("Recent threads")
        .modal_tx(true, cancel)
        .on_key_preview(key)
        .w(width)
        .max_h((cx.window_height() - 32.).max(80.))
        .padding(10.)
        .fill(c(t.elevated))
        .border(1., c(t.border))
        .radius(14.)
        .scroll(ScrollSpec::default())
        .child(
            label("Recent threads", t.meta_font, 600., t.muted)
                .px(10.)
                .pt(6.)
                .pb(10.),
        );
    for (i, target) in list.order.iter().enumerate() {
        let Some(item) = target.find(s) else { continue };
        let selected = i == list.selected;
        let mut choice = row()
            .key(format!("recent-{i}"))
            .role("option")
            .label(&item.title)
            .h(34.)
            .w_full()
            .center_y()
            .gap(16.)
            .px(10.)
            .radius(7.)
            .hover(c(t.hover));
        if selected {
            choice = choice.fill(c(t.selected));
        }
        let mut project = s
            .projects
            .iter()
            .find(|p| p.id == target.project)
            .map(|p| p.name.clone())
            .unwrap_or_default();
        if !target.machine.is_empty() {
            if !project.is_empty() {
                project.push_str(" · ");
            }
            project.push_str(&target.machine);
        }
        let expected = target.clone();
        body = body.child(
            choice
                .child(
                    label(
                        &item.title,
                        t.sidebar_font,
                        500.,
                        if selected { t.accent } else { t.text },
                    )
                    .w(0.)
                    .min_w(0.)
                    .grow(1.)
                    .truncate(),
                )
                .child(
                    label(project, t.small_font, 400., t.muted)
                        .max_w(width * 0.32)
                        .truncate(),
                )
                .on_press(move |s: &mut State, tx: &mut Tx| {
                    if s.ui.recent.popup.as_ref().and_then(|p| p.order.get(i)) == Some(&expected) {
                        choose(s, Some(i), tx);
                    }
                }),
        );
    }
    Some(
        col()
            .pin(Some(0.), Some(0.), Some(0.), Some(0.))
            .center()
            .fill(c(0x000000).alpha(0.20))
            .child(body),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    fn sample() -> (State, Tx) {
        let mut s = State::from_options(Options {
            bundled: true,
            ..Default::default()
        });
        let mut tx = Tx::default();
        s.drain(&mut tx);
        let root = s.active().unwrap().clone();
        s.sessions = vec![root.clone()];
        for i in 1..16 {
            let mut session = root.clone();
            session.id = format!("thread-{i}");
            session.last_activity = i * 10;
            s.put_session("", session);
        }
        remember(&mut s);
        (s, tx)
    }

    #[test]
    fn visits_precede_activity_and_cover_the_page_without_dropping_the_last_visit() {
        let (mut s, _) = sample();
        let one = popup(&s, false, 0.).unwrap();
        assert_eq!(one.order.len(), LIMIT);
        assert_eq!(one.order[1].id, "thread-15");
        assert_eq!(popup(&s, true, 0.).unwrap().selected, LIMIT - 1);
        let first = s.active.clone().unwrap();
        for id in ["thread-1", "thread-2", "thread-1"] {
            s.active = Some(id.into());
            s.ui.root_session = s.active.clone();
            remember(&mut s);
        }
        let list = popup(&s, true, 0.).unwrap();
        assert_eq!(list.selected, 2);
        assert_eq!(list.order[list.selected].id, first);
        assert_eq!(list.order[1].id, "thread-2");
        assert_eq!(list.order[3].id, "thread-15");
        s.page = "settings".into();
        assert_eq!(popup(&s, true, 0.).unwrap().selected, 0);
    }

    #[test]
    fn committing_a_stale_row_never_opens_a_replacement_session() {
        let (mut s, mut tx) = sample();
        let first = s.active.clone();
        let list = popup(&s, false, 0.).unwrap();
        let id = list.order[list.selected].id.clone();
        s.ui.recent.popup = Some(list);
        s.sessions
            .iter_mut()
            .find(|r| r.id == id)
            .unwrap()
            .created_at += 1;
        choose(&mut s, None, &mut tx);
        assert_eq!(s.active, first);
        assert!(!opened(&s));
        s.ui.recent.popup = popup(&s, false, 0.);
        s.owners.insert(id.clone(), "another machine".into());
        choose(&mut s, None, &mut tx);
        assert_eq!(s.active, first);
        s.sessions.retain(|r| Some(&r.id) == first.as_ref());
        assert!(popup(&s, false, 0.).is_none());
        s.page = "settings".into();
        assert!(popup(&s, false, 0.).is_some());
    }
}
