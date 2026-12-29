//! Per-profile thread rows. The field names and formats are shared with the
//! original ThreadRows editor. Only display data is stored in this layout.
use super::*;
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};

const NAMES: [&str; 4] = ["Top", "Middle", "Bottom", "Hidden"];
const SPACERS: usize = 6;

#[derive(Clone, Copy, Debug, Hash, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) enum Field {
    #[serde(rename = "title:truncate", alias = "title")]
    Title,
    #[serde(rename = "title:wrap")]
    Wrap,
    ProjectIcon,
    ProjectName,
    #[serde(rename = "environment:wide", alias = "environment")]
    Environment,
    #[serde(rename = "environment:compact")]
    EnvironmentIcon,
    #[serde(rename = "branch:wide", alias = "branch")]
    Branch,
    #[serde(rename = "branch:compact")]
    BranchIcon,
    Terminals,
    PullRequest,
    Issues,
    Agents,
    Subagents,
    Time,
    Spacer,
}

use Field::*;

impl Field {
    fn id(self) -> &'static str {
        match self {
            Title | Wrap => "title",
            ProjectIcon => "projectIcon",
            ProjectName => "projectName",
            Environment | EnvironmentIcon => "environment",
            Branch | BranchIcon => "branch",
            Terminals => "terminals",
            PullRequest => "pullRequest",
            Issues => "issues",
            Agents => "agents",
            Subagents => "subagents",
            Time => "time",
            Spacer => "spacer",
        }
    }
    fn label(self) -> &'static str {
        match self {
            Title => "Thread title · truncate",
            Wrap => "Thread title · wrap",
            ProjectIcon => "Project icon",
            ProjectName => "Project name",
            Environment => "Environment · wide",
            EnvironmentIcon => "Environment · compact",
            Branch => "Branch · wide",
            BranchIcon => "Branch · compact",
            Terminals => "Running terminals",
            PullRequest => "Pull request",
            Issues => "Linked issues",
            Agents => "Provider",
            Subagents => "Running subagents",
            Time => "Time and status",
            Spacer => "Spacer  ×",
        }
    }
    fn next(self) -> Self {
        match self {
            Title => Wrap,
            Wrap => Title,
            Branch => BranchIcon,
            BranchIcon => Branch,
            Environment => EnvironmentIcon,
            EnvironmentIcon => Environment,
            other => other,
        }
    }
    pub(super) fn title(self) -> bool {
        matches!(self, Title | Wrap)
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Layout {
    top: Vec<Field>,
    middle: Vec<Field>,
    bottom: Vec<Field>,
    hidden: Vec<Field>,
    #[serde(default)]
    keep: Vec<String>,
}

impl Default for Layout {
    fn default() -> Self {
        Self {
            top: vec![ProjectIcon, ProjectName, Spacer, Time],
            middle: vec![Title],
            bottom: vec![
                EnvironmentIcon,
                Branch,
                Spacer,
                Issues,
                PullRequest,
                Terminals,
                Subagents,
                Agents,
            ],
            hidden: vec![],
            keep: vec![],
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct Position {
    line: usize,
    index: usize,
    field: Field,
}

impl Position {
    fn key(self) -> String {
        if self.field == Spacer {
            format!("rail-row-spacer-{}-{}", self.line, self.index)
        } else {
            format!("rail-row-field-{}", self.field.id())
        }
    }
}

impl Layout {
    fn compact() -> Self {
        Self {
            top: vec![EnvironmentIcon, Title, Spacer, Time],
            middle: vec![],
            bottom: vec![],
            hidden: vec![
                ProjectIcon,
                ProjectName,
                Branch,
                Agents,
                Issues,
                PullRequest,
                Terminals,
                Subagents,
            ],
            keep: vec![],
        }
    }
    fn classic() -> Self {
        Self {
            bottom: vec![
                Environment,
                Spacer,
                Terminals,
                Subagents,
                PullRequest,
                Issues,
                Agents,
            ],
            hidden: vec![Branch],
            ..Default::default()
        }
    }
    fn lines(&self) -> [&Vec<Field>; 4] {
        [&self.top, &self.middle, &self.bottom, &self.hidden]
    }
    fn lines_mut(&mut self) -> [&mut Vec<Field>; 4] {
        [
            &mut self.top,
            &mut self.middle,
            &mut self.bottom,
            &mut self.hidden,
        ]
    }
    fn spacers(&self) -> usize {
        self.lines()
            .into_iter()
            .flatten()
            .filter(|&&f| f == Spacer)
            .count()
    }
    pub(super) fn validate(&self) -> Result<()> {
        ensure!(
            self.keep.is_empty()
                || (self.keep.len() == 2
                    && self.keep.iter().any(|k| k == "middle")
                    && self.keep.iter().any(|k| k == "bottom")),
            "Invalid row height"
        );
        ensure!(self.spacers() <= SPACERS, "Too many row spacers");
        ensure!(
            !self.hidden.iter().any(|f| f.title() || *f == Spacer),
            "A title or spacer cannot be hidden"
        );
        let mut found = HashSet::new();
        for field in self
            .lines()
            .into_iter()
            .flatten()
            .copied()
            .filter(|&f| f != Spacer)
        {
            ensure!(found.insert(field.id()), "Duplicate thread row field");
        }
        ensure!(found.len() == 11, "Missing thread row fields");
        Ok(())
    }
    fn contains(&self, p: Position) -> bool {
        self.lines().get(p.line).and_then(|row| row.get(p.index)) == Some(&p.field)
    }
    fn move_to(&mut self, p: Position, line: usize, index: usize) -> Option<Position> {
        if !self.contains(p) || line >= 4 || (line == 3 && p.field.title()) {
            return None;
        }
        self.lines_mut()[p.line].remove(p.index);
        if p.field == Spacer && line == 3 {
            return None;
        }
        let index = index.min(self.lines()[line].len());
        self.lines_mut()[line].insert(index, p.field);
        Some(Position {
            line,
            index,
            field: p.field,
        })
    }

    pub(super) fn visible(&self, has: impl Fn(Field) -> bool) -> [Option<Vec<Field>>; 3] {
        let lines = self.lines();
        let title = lines
            .iter()
            .position(|row| row.iter().any(|f| f.title()))
            .unwrap_or(1);
        let mut provider = false;
        let mut out = std::array::from_fn(|i| {
            let fields = lines[i];
            if i == 0
                || i == title
                || (!self.keep.is_empty() && !fields.is_empty())
                || fields
                    .iter()
                    .any(|&f| !matches!(f, Agents | Spacer) && has(f))
            {
                Some(fields.clone())
            } else {
                provider |= fields.contains(&Agents);
                None
            }
        });
        if provider && let Some(fields) = out.get_mut(title).and_then(Option::as_mut) {
            fields.push(Agents);
        }
        out
    }
}

pub(crate) fn row_settings(s: &State) -> El {
    let t = &s.theme;
    button("setting-thread-rows", "Customize sidebar threads")
        .h(42.)
        .w_full()
        .px(12.)
        .gap(10.)
        .fill(c(t.panel))
        .child(icon("updown", 16., t.muted))
        .child(
            label("Customize sidebar threads", 13., 500., t.text)
                .grow(1.)
                .truncate(),
        )
        .child(icon("chev-r", 14., t.dim))
        .on_press(open)
}

pub(super) fn open(s: &mut State, tx: &mut Tx) {
    s.sidebar.row_editor = true;
    tx.focus_when_shown("rail-row-detailed", false);
}

fn close(s: &mut State, tx: &mut Tx) {
    s.sidebar.row_editor = false;
    tx.focus_when_shown(
        if s.page == "settings" {
            "setting-thread-rows"
        } else {
            "rail-display"
        },
        false,
    );
}

fn move_field(s: &mut State, p: Position, line: usize, index: usize, tx: &mut Tx) {
    let target = s.sidebar.saved.layout.move_to(p, line, index);
    s.sidebar.dirty = true;
    if let Some(target) = target {
        tx.focus_when_shown(target.key(), false);
    }
}

fn shift(s: &mut State, p: Position, key: Key, tx: &mut Tx) -> bool {
    let (line, index) = match key {
        Key::Up => (p.line.saturating_sub(1), usize::MAX),
        Key::Down => (p.line + 1, usize::MAX),
        Key::Left => (p.line, p.index.saturating_sub(1)),
        Key::Right => (p.line, p.index + 1),
        Key::Delete => (3, usize::MAX),
        _ => return false,
    };
    if key != Key::Up || p.line > 0 {
        move_field(s, p, line, index, tx);
    }
    true
}

fn toggle(s: &mut State, p: Position, tx: &mut Tx) {
    let layout = &mut s.sidebar.saved.layout;
    if !layout.contains(p) {
        return;
    }
    if p.field == Spacer {
        return move_field(s, p, 3, 0, tx);
    }
    layout.lines_mut()[p.line][p.index] = p.field.next();
    s.sidebar.dirty = true;
    tx.focus_when_shown(p.key(), false);
}

fn pill(t: &Appearance, id: impl Into<String>, title: &str, on: bool) -> El {
    button(id, title)
        .h(30.)
        .px(10.)
        .max_w_frac(1.)
        .border(1., c(if on { t.ink } else { t.border }))
        .fill(c(if on { t.selected } else { t.button }))
        .child(label(title, 12., 500., if on { t.text } else { t.muted }).truncate())
}

fn band(s: &State, line: usize) -> El {
    let t = &s.theme;
    let layout = &s.sidebar.saved.layout;
    let mut group = row()
        .key(format!("rail-row-band-{line}"))
        .w_full()
        .min_h(44.)
        .padding(8.)
        .gap(6.)
        .flex_wrap()
        .center_y()
        .fill(c(t.panel))
        .border(1., c(t.border))
        .radius(9.)
        .child(label(NAMES[line], 12., 550., t.muted).w(55.))
        .on_payload_drop_as(move |s: &mut State, source: &Position, _, tx| {
            move_field(s, *source, line, usize::MAX, tx)
        });
    for (index, field) in layout.lines()[line].iter().copied().enumerate() {
        let p = Position { line, index, field };
        group = group.child(
            pill(t, p.key(), field.label(), field.title())
                .drag_payload(p)
                .on_payload_drop_as(move |s: &mut State, source: &Position, _, tx| {
                    move_field(s, *source, line, index, tx)
                })
                .on_key(move |s: &mut State, event, tx| shift(s, p, event.key.clone(), tx))
                .on_press(move |s: &mut State, tx: &mut Tx| toggle(s, p, tx)),
        );
    }
    if line < 3 && layout.spacers() < SPACERS {
        group = group.child(
            tool(
                format!("rail-row-add-{line}"),
                "plus",
                format!("Add spacer to {}", NAMES[line]),
                15.,
                t.muted,
            )
            .on_press(move |s: &mut State| {
                let layout = &mut s.sidebar.saved.layout;
                if layout.spacers() < SPACERS {
                    layout.lines_mut()[line].push(Spacer);
                    s.sidebar.dirty = true;
                }
            }),
        );
    }
    group
}

pub(super) fn editor(s: &State, cx: &Cx<State>) -> El {
    let t = &s.theme;
    let layout = &s.sidebar.saved.layout;
    let mut presets = row().w_full().gap(6.).flex_wrap();
    for (name, id, preset) in [
        ("Detailed", "detailed", Layout::default()),
        ("Compact", "compact", Layout::compact()),
        ("T3 default", "classic", Layout::classic()),
    ] {
        presets = presets.child(
            pill(t, format!("rail-row-{id}"), name, *layout == preset).on_press(
                move |s: &mut State| {
                    s.sidebar.saved.layout = preset.clone();
                    s.sidebar.dirty = true;
                },
            ),
        );
    }
    let mut grouping = row()
        .w_full()
        .gap(6.)
        .flex_wrap()
        .center_y()
        .child(label("Group by", 13., 500., t.muted));
    for (mode, name) in [
        (Mode::Projects, "Project"),
        (Mode::Flat, "All threads"),
        (Mode::Status, "Status"),
    ] {
        grouping = grouping.child(
            pill(
                t,
                format!("rail-row-mode-{mode:?}"),
                name,
                model::mode(s) == mode,
            )
            .on_press(move |s: &mut State, tx: &mut Tx| {
                s.sidebar.saved.mode = mode;
                s.sidebar.saved.mode_set = true;
                s.sidebar.dirty = true;
                reset(tx);
            }),
        );
    }
    let keep = !layout.keep.is_empty();
    let height = if keep {
        "Fixed row height"
    } else {
        "Collapse empty lines"
    };
    presets = presets.child(
        pill(t, "rail-row-height", height, keep).on_press(|s: &mut State| {
            let keep = &mut s.sidebar.saved.layout.keep;
            if keep.is_empty() {
                *keep = vec!["middle".into(), "bottom".into()];
            } else {
                keep.clear();
            }
            s.sidebar.dirty = true;
        }),
    );
    let body=col().key("rail-row-layout").role("dialog").label("Sidebar threads")
        .modal_tx(true,close).w(705.).max_w_frac(0.94)
        .max_h((cx.window_height()-36.).max(156.)).padding(18.).gap(14.).radius(15.)
        .fill(c(t.elevated)).border(1.,c(t.border))
        .child(row().w_full().center_y()
            .child(label("Sidebar threads",18.,600.,t.text)).child(spring())
            .child(pill(t,"rail-row-done","Done",true).on_press(close)))
        .child(col().key("rail-row-fields").w_full().min_h(0.).shrink().gap(10.).scroll(ScrollSpec::default())
            .child(presets).child(grouping)
            .child(label("Drag fields or use arrow keys to move them. Click the title, branch or environment to change its format. Click a spacer to remove it.",13.,400.,t.muted).wrap())
            .children((0..4).map(|i|band(s,i))));
    col()
        .pin(Some(0.), Some(0.), Some(0.), Some(0.))
        .center()
        .fill(c(0x000000).alpha(0.5))
        .on_key(|s: &mut State, event, tx| {
            if event.key == Key::Escape {
                close(s, tx);
                true
            } else {
                false
            }
        })
        .child(body)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn presets_validate_and_serialized_data_cannot_hide_titles_or_duplicate_fields() {
        for preset in [Layout::default(), Layout::compact(), Layout::classic()] {
            preset.validate().unwrap();
            let raw = serde_json::to_value(&preset).unwrap();
            assert_eq!(serde_json::from_value::<Layout>(raw).unwrap(), preset);
        }
        let mut bad = Layout::default();
        bad.hidden.push(BranchIcon);
        assert!(bad.validate().is_err());
        bad.middle.clear();
        bad.hidden = vec![Wrap];
        assert!(bad.validate().is_err());
        bad.hidden.clear();
        assert!(bad.validate().is_err());
        let mut bad = Layout::compact();
        bad.middle = vec![Spacer; SPACERS];
        assert!(bad.validate().is_err());
        let mut bad = Layout::default();
        bad.keep.push("middle".into());
        assert!(bad.validate().is_err());
        assert!(serde_json::from_value::<Field>(json!("title:code")).is_err());
    }
    #[test]
    fn drag_preserves_field_identity_and_folded_provider_joins_the_title() {
        let mut layout = Layout::classic();
        let hidden = Position {
            line: 3,
            index: 0,
            field: Branch,
        };
        let moved = layout.move_to(hidden, 1, 0).unwrap();
        assert!(layout.move_to(hidden, 0, 0).is_none());
        assert_eq!(layout.middle, [Branch, Title]);
        assert!(
            layout
                .move_to(
                    Position {
                        line: 1,
                        index: 1,
                        field: Title
                    },
                    3,
                    0
                )
                .is_none()
        );
        assert!(layout.move_to(moved, 3, 0).is_some());
        layout.validate().unwrap();
        let folded = layout.visible(|field| field == Agents);
        assert_eq!(folded[1], Some(vec![Title, Agents]));
        assert!(folded[2].is_none());
        layout.keep = vec!["middle".into(), "bottom".into()];
        layout.validate().unwrap();
        assert!(layout.visible(|_| false)[2].is_some());
    }
    #[test]
    fn old_global_status_preference_is_honored_until_a_window_chooses_local_grouping() {
        let mut s = State::from_options(crate::Options {
            bundled: true,
            ..Default::default()
        });
        s.drain(&mut Tx::default());
        crate::settings::apply(&mut s, &json!({"sidebar_order":"status"}));
        assert_eq!(model::mode(&s), Mode::Status);
        s.sidebar.saved.mode = Mode::Flat;
        s.sidebar.saved.mode_set = true;
        crate::settings::apply(&mut s, &json!({"sidebar_order":"project"}));
        assert_eq!(model::mode(&s), Mode::Flat);
    }
}
