//! Keyboard navigation belongs to the window. We only claim unmodified keys
//! outside input surfaces. F6 explicitly leaves a terminal or a code editor.
use super::*;
pub(super) mod dialog;
use crate::style::{c, label, mono};
use rune_ui::{col, row};

pub(super) const DEFAULTS: &[(&str, &str)] = &[
    (" ", "palette"),
    ("/", "find.all"),
    ("p", "find.projects"),
    ("f", "find.file"),
    ("c", "find.threads"),
    ("n", "composer"),
    ("t", "find.tasks"),
    ("a", "task.create"),
    ("i", "task.inbox"),
    ("g", "view.forge"),
    ("d", "design"),
    ("r", "snapshots"),
    ("w", "windows"),
    ("b", "view.board"),
    ("m", "find.docs"),
    ("s", "thread.focus"),
];

#[derive(Default, Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum KeyArea {
    Dialog,
    Board,
    Documents,
    Rail,
    Messages,
    #[default]
    Controls,
}

struct Resume {
    page: String,
    thread: Option<String>,
    key: String,
    editor: Option<&'static str>,
}

#[derive(Default)]
pub(crate) struct Navigation {
    dialog: dialog::Dialog,
    help: Option<KeyArea>,
    first: Option<(f64, KeyArea)>,
    resume: Option<Resume>,
    pub(crate) before_palette: Option<KeyArea>,
}

impl Navigation {
    pub(crate) fn help_open(&self) -> bool {
        self.help.is_some()
    }

    pub(crate) fn dispatched(&mut self, action: &str) {
        if !matches!(
            action,
            "nav.normal" | "nav.insert" | "nav.help" | "search" | "leader" | "dismiss"
        ) {
            self.resume = None;
        }
    }

    pub(super) fn cancel(&mut self) {
        self.help = None;
        self.first = None;
    }
}

pub(crate) fn reset_navigation(s: &mut State) {
    s.commands.navigation = Default::default();
    chat::keyboard::clear(s);
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) enum Motion {
    Previous,
    Next,
    First,
    Last,
    Left,
    Right,
}

impl Motion {
    pub fn from_action(id: &str) -> Option<Self> {
        Some(match id {
            "nav.previous" => Self::Previous,
            "nav.next" => Self::Next,
            "nav.first" => Self::First,
            "nav.last" => Self::Last,
            "nav.left" => Self::Left,
            "nav.right" => Self::Right,
            _ => return None,
        })
    }

    pub fn index(self, current: Option<usize>, len: usize) -> Option<usize> {
        let end = len.checked_sub(1)?;
        Some(match self {
            Self::Previous | Self::Left => current.map_or(end, |i| i.saturating_sub(1)),
            Self::Next | Self::Right => current.map_or(0, |i| (i + 1).min(end)),
            Self::First => 0,
            Self::Last => end,
        })
    }
}

/// A range contains identities, not row numbers. Moving the cursor rebuilds
/// the range in display order. A background refresh cannot add new members.
#[derive(Default, Clone)]
pub(crate) struct Selection {
    pub cursor: Option<String>,
    anchor: Option<String>,
    pub marked: HashSet<String>,
}

impl Selection {
    pub fn visual(&self) -> bool {
        self.anchor.is_some()
    }
    pub fn cancel(&mut self) -> bool {
        self.marked.clear();
        self.anchor.take().is_some()
    }
    pub fn toggle(&mut self, id: &str) {
        if !self.cancel() {
            self.anchor = Some(id.to_owned());
            self.marked.insert(id.to_owned());
        }
        self.cursor = Some(id.to_owned());
    }
    pub fn move_to(&mut self, keys: &[&str], i: usize) {
        let Some(id) = keys.get(i) else {
            return;
        };
        self.cursor = Some((*id).to_owned());
        if let Some(anchor) = self.anchor.as_ref() {
            let Some(start) = keys.iter().position(|k| *k == anchor) else {
                self.cancel();
                return;
            };
            self.marked = keys[start.min(i)..=start.max(i)]
                .iter()
                .map(|k| (*k).to_owned())
                .collect();
        }
    }
}

pub(crate) fn navigation_area(s: &State, tx: &Tx) -> KeyArea {
    if tx.focus_within("palette") {
        return s.commands.navigation.before_palette.unwrap_or_default();
    }
    if pages::documents_open(s) {
        return KeyArea::Documents;
    }
    if pages::board_keys(s) {
        return KeyArea::Board;
    }
    if tx.focus_within("rail-threads")
        || tx.focused().is_some_and(|k| k.starts_with("rail-thread-"))
    {
        return KeyArea::Rail;
    }
    if s.page.is_empty()
        && !s.ui.home
        && chat::conversation::available(s)
        && (tx.focused().is_none()
            || tx.focus_within("chat-conversation")
            || tx.focused() == Some("chat-input"))
    {
        return KeyArea::Messages;
    }
    KeyArea::Controls
}

fn enter(s: &mut State, tx: &mut Tx) {
    if tx.focused().is_none() && s.commands.navigation.resume.is_some() {
        input(s, tx);
        return;
    }
    s.commands.navigation.resume = tx
        .focused()
        .filter(|key| {
            tx.text_focused()
                || editor::code_focused(tx)
                || key.starts_with("terminal-grid")
                || key.starts_with("browser-")
        })
        .map(|key| Resume {
            page: s.page.clone(),
            thread: s.active.clone(),
            key: key.into(),
            // The input key occurs in both code panes. Restore its owner.
            editor: ["editor-code", "editor-linked"]
                .into_iter()
                .find(|code| tx.focus_within(code)),
        });
    s.commands.navigation.cancel();
    tx.blur();
}

fn input(s: &mut State, tx: &mut Tx) {
    if let Some(target) = s.commands.navigation.resume.take()
        && s.page == target.page
        && s.active == target.thread
    {
        if let Some(code) = target.editor {
            tx.focus_in(code, target.key, false);
        } else {
            tx.focus_and_reveal(target.key, false);
        }
        return;
    }
    if s.page.is_empty() && !s.ui.home {
        s.dispatch("focus_input", tx);
    } else {
        view::find(s, "nav.controls", tx);
    }
}

pub(super) fn run(s: &mut State, action: &str, tx: &mut Tx) {
    let area = navigation_area(s, tx);
    match action {
        "nav.normal" => enter(s, tx),
        "nav.controls" => view::find(s, action, tx),
        "nav.help" => s.commands.navigation.help = Some(area),
        "nav.insert" if s.commands.navigation.resume.is_some() => input(s, tx),
        _ => match area {
            KeyArea::Dialog => (),
            KeyArea::Board => pages::task_command(s, action, tx),
            KeyArea::Documents => pages::doc_command(s, action, tx),
            KeyArea::Rail => sidebar::keyboard::run(s, action, tx),
            KeyArea::Messages => chat::keyboard::run(s, action, tx),
            KeyArea::Controls => match action {
                "nav.insert" => input(s, tx),
                "nav.search" => view::find(s, "nav.controls", tx),
                _ => {
                    if let Some(motion) = Motion::from_action(action) {
                        move_control(s, motion, tx);
                    }
                }
            },
        },
    }
}

// Lists contributed by packages and dialogs get the same focus traversal.
// No synthetic click, stale callback or derived shell action is involved.
fn move_control(s: &State, motion: Motion, tx: &mut Tx) {
    let scope = if !s.page.is_empty() {
        "workspace-page"
    } else if s.ui.home {
        "project-home"
    } else {
        "workspace"
    };
    match motion {
        Motion::Next | Motion::Right => tx.focus_next_in(scope, true),
        Motion::Previous | Motion::Left => tx.focus_previous_in(scope, true),
        Motion::First | Motion::Last => tx.read_elements(move |_: &mut State, elements, tx| {
            let mut rows = elements
                .iter()
                .filter(|e| {
                    e.focusable && !e.disabled && !e.inert && e.path.split('/').any(|p| p == scope)
                })
                .filter_map(|e| e.key.as_ref());
            if let Some(key) = if motion == Motion::First {
                rows.next()
            } else {
                rows.next_back()
            } {
                tx.focus_in_and_reveal(scope, key, true);
            }
        }),
    }
}

pub(super) fn key(s: &mut State, ev: &KeyEvent, tx: &mut Tx) -> bool {
    let k = &ev.key;
    if s.commands.navigation.help.take().is_some() {
        tx.instant();
        if !tx.text_focused() && !(ev.mods.ctrl || ev.mods.alt || ev.mods.logo || ev.mods.cmd) {
            return true;
        }
    }
    if !s.commands.normal_keys || ev.mods.ctrl || ev.mods.alt || ev.mods.logo || ev.mods.cmd {
        s.commands.navigation.first = None;
        return false;
    }
    if tx.text_focused()
        || editor::code_focused(tx)
        || tx.text_selection().is_some()
        || tx.focused().is_some_and(|k| {
            k.starts_with("terminal-grid") || k.starts_with("browser-") || k.starts_with("editor-")
        })
        || chat::keyboard::popup(s)
        || pages::typing_task(s)
    {
        s.commands.navigation.first = None;
        return false;
    }
    let area = navigation_area(s, tx);
    if *k == Key::Escape {
        if s.commands.navigation.first.take().is_some() {
            return true;
        }
        if area == KeyArea::Board && pages::cancel_range(s) {
            return true;
        }
        if area == KeyArea::Messages && chat::keyboard::clear(s) {
            return true;
        }
        return false;
    }
    let text = match k {
        Key::Text(c) => c.as_str(),
        _ => "",
    };
    if pages::shared_issues(s)
        && matches!(
            text,
            "g" | "G" | "h" | "j" | "k" | "l" | "i" | "/" | "c" | "d"
        )
    {
        return pages::key(s, ev, tx);
    }
    let prior = s.commands.navigation.first.take();
    if text == " " && !ev.mods.shift && s.commands.plain_leader {
        modes::start(s, "leader", tx);
        tx.instant();
        return true;
    }
    let action = match (k, text) {
        (_, "?") => "nav.help",
        (_, "G") => "nav.last",
        (_, "g") if ev.mods.shift => "nav.last",
        (_, "g") => {
            if prior.is_some_and(|(expiry, origin)| origin == area && tx.clock() < expiry) {
                "nav.first"
            } else {
                s.commands.navigation.first = Some((tx.clock() + 1., area));
                return true;
            }
        }
        (_, "j") if !ev.mods.shift => "nav.next",
        (_, "k") if !ev.mods.shift => "nav.previous",
        (_, "h") if !ev.mods.shift => "nav.left",
        (_, "l") if !ev.mods.shift => "nav.right",
        (_, "i") => "nav.insert",
        (_, "/") => "nav.search",
        (_, "v") if matches!(area, KeyArea::Messages | KeyArea::Board | KeyArea::Rail) => {
            "nav.visual"
        }
        (_, "y") if matches!(area, KeyArea::Messages | KeyArea::Board | KeyArea::Rail) => {
            "nav.copy"
        }
        (_, "q") if area == KeyArea::Messages => "chat.quote",
        (_, "p") if area == KeyArea::Rail => "thread.pin",
        (_, "u") if area == KeyArea::Rail => "thread.unpin",
        (_, "m") if area == KeyArea::Rail => "thread.read",
        (_, "s") if area == KeyArea::Rail => "thread.snooze",
        (_, "c") if area == KeyArea::Documents => "doc.create",
        (_, "t") if area == KeyArea::Documents => "doc.tasks",
        (_, "c") if area == KeyArea::Board => "task.create",
        (_, "a") if area == KeyArea::Board => "task.subtask",
        (_, "s") if area == KeyArea::Board => "task.agent",
        (_, "p") if area == KeyArea::Board => "task.pin",
        (_, "o") if area == KeyArea::Board => "task.thread",
        (_, "r") if area == KeyArea::Board => "task.refresh",
        (_, "t") if area == KeyArea::Board => "task.list",
        (Key::Left, _) if area == KeyArea::Board && ev.mods.shift => "task.left",
        (Key::Right, _) if area == KeyArea::Board && ev.mods.shift => "task.right",
        (Key::Up, _) if area != KeyArea::Controls => "nav.previous",
        (Key::Down, _) if area != KeyArea::Controls => "nav.next",
        (Key::Left, _) if area == KeyArea::Board => "nav.left",
        (Key::Right, _) if area == KeyArea::Board => "nav.right",
        (Key::Enter, _)
            if area == KeyArea::Board
                && (tx.focused().is_none()
                    || tx.focused().is_some_and(|k| k.starts_with("task-card-"))) =>
        {
            "nav.open"
        }
        (Key::Enter, _) if area == KeyArea::Messages && tx.focused().is_none() => "nav.open",
        _ => return false,
    };
    if s.commands.overrides.contains(action) {
        return false;
    }
    s.dispatch(action, tx);
    true
}

pub(super) fn feedback(s: &State) -> Option<El> {
    let t = &s.theme;
    let Some(area) = s.commands.navigation.help else {
        if view::overlay_open(s) {
            return None;
        }
        let (mode, hint) = if let Some(selected) = chat::keyboard::selected(s) {
            if selected > 0 {
                (
                    "VISUAL",
                    format!("{selected} messages    y copy    q quote    Esc clear"),
                )
            } else {
                ("NORMAL", "v select    q quote    i type    ? keys".into())
            }
        } else {
            let resume = s.commands.navigation.resume.as_ref()?;
            if resume.page != s.page || resume.thread != s.active {
                return None;
            }
            ("NORMAL", "i resume    ? keys".into())
        };
        return Some(
            row()
                .key("navigation-normal")
                .pin(None, None, Some(12.), Some(12.))
                .radius(8.)
                .padding(8.)
                .gap(12.)
                .fill(c(t.elevated))
                .border(1., c(t.border))
                .child(mono(mode, 11., t.accent))
                .child(label(hint, 12., 500., t.muted)),
        );
    };
    let (heading, keys): (&str, &[(&str, &str)]) = match area {
        KeyArea::Dialog => (
            "Dialog",
            &[
                ("j k  ·  h l", "Move between buttons"),
                ("gg  ·  G", "First or last button"),
                ("i  ·  /", "Resume input or search"),
                (
                    s.commands.hint("nav.normal"),
                    "Switch between fields and buttons",
                ),
                ("Tab", "Include text fields"),
                ("Enter", "Activate focused button"),
                ("Esc", "Dismiss"),
            ],
        ),
        KeyArea::Documents => (
            "Documents",
            &[
                ("j k  ·  h l", "Move or fold branches"),
                ("Enter  ·  i", "Open or edit"),
                ("c  ·  t", "Create a page or return to tasks"),
                ("Ctrl+S", "Save document"),
            ],
        ),
        KeyArea::Board => (
            "Tasks",
            &[
                ("j k  ·  h l", "Move between tasks and columns"),
                ("Shift + ← →", "Move task"),
                ("Enter / i", "Edit task"),
                ("c  ·  a", "Create task or add subtasks"),
                ("s  ·  o", "Prepare agent or open linked thread"),
                ("v  ·  y", "Select range or copy tasks"),
                ("p  ·  t", "Toggle pins or list view"),
                ("Ctrl+S", "Save task"),
            ],
        ),
        KeyArea::Messages => (
            "Conversation",
            &[
                ("j k", "Next or previous message"),
                ("v  ·  y", "Select range or copy"),
                ("q", "Quote into draft"),
                ("i", "Resume composing"),
            ],
        ),
        KeyArea::Rail => (
            "Threads",
            &[
                ("j k", "Next or previous thread"),
                ("Enter", "Open thread"),
                ("v  ·  y", "Select range or copy titles"),
                ("p  ·  u", "Pin or unpin"),
                ("m  ·  s", "Mark read or snooze"),
            ],
        ),
        KeyArea::Controls => (
            "Navigation",
            &[
                ("j k  ·  Tab", "Next or previous control"),
                ("Enter", "Activate focused control"),
                ("i", "Resume input"),
            ],
        ),
    };
    let mut body = col()
        .key("navigation-help")
        .w(368.)
        .max_w_frac(0.94)
        .max_h_frac(0.90)
        .scroll(rune_ui::ScrollSpec::default())
        .gap(8.)
        .padding(14.)
        .radius(12.)
        .fill(c(t.panel))
        .border(1., c(t.divider))
        .child(label(heading, 15., 600., t.text));
    let leader = s
        .commands
        .leader
        .as_ref()
        .map_or("Space", |b| b.hint.as_str());
    for (key, description) in keys.iter().chain(
        [
            ("gg  ·  G", "First or last"),
            ("/", "Search"),
            (leader, "Show actions"),
            (s.commands.hint("nav.normal"), "Leave input or terminal"),
            (s.commands.hint("nav.controls"), "Find a control"),
            (s.commands.hint("find.all"), "Find anything"),
            ("Esc", "Dismiss"),
        ]
        .iter()
        .filter(|_| area != KeyArea::Dialog),
    ) {
        body = body.child(
            row()
                .w_full()
                .gap(10.)
                .child(mono(*key, 12., t.accent).w(116.))
                .child(label(*description, 13., 400., t.text).grow(1.).truncate()),
        );
    }
    Some(body.pin(None, None, Some(16.), Some(16.)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn motions_at_edges_and_on_an_empty_list_never_wrap() {
        for motion in [
            Motion::Previous,
            Motion::Next,
            Motion::First,
            Motion::Last,
            Motion::Left,
            Motion::Right,
        ] {
            assert_eq!(motion.index(None, 0), None);
            assert_eq!(motion.index(Some(0), 1), Some(0));
        }
        assert_eq!(Motion::Next.index(None, 3), Some(0));
        assert_eq!(Motion::Previous.index(None, 3), Some(2));
        assert_eq!(Motion::Next.index(Some(2), 3), Some(2));
        assert_eq!(Motion::Previous.index(Some(0), 3), Some(0));
    }

    #[test]
    fn selection_tracks_stable_ids_and_cancels_when_its_anchor_disappears() {
        let mut selection = Selection::default();
        selection.toggle("c");
        selection.move_to(&["a", "b", "c", "d"], 0);
        assert!(selection.visual());
        assert_eq!(
            selection.marked,
            HashSet::from(["a".into(), "b".into(), "c".into()])
        );
        // A refresh does not implicitly include a new record in a bulk action.
        let changed = ["a", "new", "c", "d"];
        assert!(!selection.marked.contains(changed[1]));
        selection.move_to(&changed, 3);
        assert_eq!(selection.marked, HashSet::from(["c".into(), "d".into()]));
        selection.move_to(&["a", "b"], 1);
        assert!(!selection.visual());
        assert!(selection.marked.is_empty());
        assert_eq!(selection.cursor.as_deref(), Some("b"));
    }

    #[test]
    fn default_continuations_are_distinct_registered_actions() {
        let mut seen = HashSet::new();
        for &(seq, id) in DEFAULTS {
            assert!(seen.insert(seq), "Duplicate Space {seq}");
            assert!(saturn_rune::commands::find(id).is_some(), "{id}");
        }
    }
}
