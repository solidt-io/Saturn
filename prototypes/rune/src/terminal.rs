//! A Rune terminal grid backed by saturnd's PTY stream. The remote shell
//! belongs to the daemon. Closing this view only detaches its output stream.
pub(crate) mod config;
mod demo;
pub(crate) mod engine;
mod grid;
mod input;
mod pool;
pub(crate) use pool::{focus_id, render_id, sync};

use crate::{
    State,
    style::{c, label},
};
use config::{EngineKind, ResolvedStyle, TerminalConfig};
use engine::TerminalEngine;
use rune_ui::{Cx, El, KeyEvent, Tx, col};
use serde_json::{Value, json};

const GRID: &str = "terminal-grid";
type Point = (u16, u16);

#[derive(Default)]
enum Phase {
    #[default]
    Closed,
    Sizing,
    Offline,
    Attaching {
        pending: String,
        exited: bool,
    },
    Ready,
    Demo(demo::Shell),
    Exited,
    Failed(String),
}

pub struct Terminal {
    token: u64,
    key: String,
    machine: String,
    id: String,
    via: Option<Hub>,
    generation: u64,
    phase: Phase,
    engine: Box<dyn TerminalEngine>,
    size: Option<Point>,
    cell_px: (u32, u32),
    selection: Option<(Point, Point)>,
    wheel: f32,
    focused: bool,
}

struct Hub {
    name: String,
    restore: Option<(String, String)>,
}

impl Terminal {
    /// The relay keeps a single PTY link per client, environment and session.
    /// All four operations must pass through that same link.
    fn route<'a>(&self, method: &'a str, mut params: Value) -> (&'a str, Value) {
        params["id"] = json!(self.id);
        if let Some(via) = &self.via {
            (
                "hub.pty",
                json!({"name":via.name,"method":method,"params":params}),
            )
        } else {
            (method, params)
        }
    }
}

impl Default for Terminal {
    fn default() -> Self {
        let style = TerminalConfig::default().resolve(&crate::Appearance::default());
        Self {
            token: pool::token(),
            key: GRID.to_owned(),
            machine: String::new(),
            id: String::new(),
            via: None,
            generation: 0,
            phase: Phase::Closed,
            engine: engine::create(EngineKind::Auto, 24, 80, 8, 16, &style),
            size: None,
            cell_px: (8, 16),
            selection: None,
            wheel: 0.,
            focused: false,
        }
    }
}

pub(crate) fn resolved_style(s: &State) -> ResolvedStyle {
    s.terminal_config.resolve(&s.theme)
}

pub(crate) fn active_engine_name(s: &State) -> &'static str {
    match s.terminal_config.engine.effective() {
        EngineKind::Ghostty => "Ghostty (libghostty-vt)",
        EngineKind::Vt100 | EngineKind::Auto => "VT100 (built-in)",
    }
}

/// Reload `[terminal]` + Ghostty config + `[app]` overrides and apply live to
/// all mounted terminals without tearing down running daemon PTYs.
pub(crate) fn reconfigure(s: &mut State) {
    let import_pref = s.flag("terminal_import_ghostty");
    let base = if s.sample {
        let mut cfg = TerminalConfig::default();
        cfg.import_ghostty = import_pref;
        cfg
    } else {
        TerminalConfig::load_live(&saturn_base::paths::paths().config, Some(import_pref))
    };
    s.terminal_config = base.with_app_overrides(
        s.preference("terminal_engine"),
        import_pref,
        s.number_preference("terminal_font_size", 0),
        s.preference("terminal_cursor_style"),
        s.preference("terminal_external"),
    );
    let style = resolved_style(s);
    let want = s.terminal_config.engine.effective();
    let tokens: Vec<u64> = pool::all(s).map(|t| t.token).collect();
    for token in tokens {
        pool::with(s, token, |s| {
            let need_swap = s.terminal.engine.kind() != want;
            if !need_swap {
                s.terminal.engine.apply_style(&style);
                return;
            }
            let (rows, cols) = s.terminal.size.unwrap_or_else(|| s.terminal.engine.size());
            let (cw, ch) = s.terminal.cell_px;
            s.terminal.selection = None;
            match s.terminal.phase {
                Phase::Ready if !s.sample => {
                    // Reattach to the still-running daemon PTY so the new
                    // engine receives the scrollback replay seamlessly.
                    attach(s);
                }
                Phase::Demo(_) => {
                    s.terminal.engine = engine::create(want, rows, cols, cw, ch, &style);
                    let mut shell = demo::Shell::default();
                    shell.start(&mut *s.terminal.engine);
                    s.terminal.phase = Phase::Demo(shell);
                }
                _ => {
                    s.terminal.engine = engine::create(want, rows, cols, cw, ch, &style);
                }
            }
        });
    }
}

pub(crate) fn open_external(s: &mut State) {
    let Some(active) = s.active() else {
        s.error = Some("Open a thread first to launch an external terminal.".into());
        return;
    };
    if s.sample {
        s.notice = Some("External terminal launch is disabled in sample mode.".into());
        return;
    }
    if !s.machine(&active.id).is_empty() {
        s.error = Some("External terminal only launches for local checkouts.".into());
        return;
    }
    let cwd = active.cwd.clone();
    let sid = active.id.clone();
    let cmd = s.terminal_config.external.as_deref();
    match config::launch_external(cmd, &cwd, &sid) {
        Ok(msg) => s.notice = Some(msg),
        Err(err) => s.error = Some(err),
    }
}

pub fn restore_focus(tx: &mut Tx) {
    // Reparenting loses native focus on a grid with no TextEdit model.
    // Ask only for a grid mounted in this update, never one added later.
    if let Some(key) = tx
        .focused()
        .filter(|k| k.starts_with(GRID))
        .map(str::to_owned)
    {
        tx.focus(&key, false);
    }
}

pub fn clipboard(s: &mut State, action: &str, tx: &mut Tx) {
    if action == "terminal.copy" {
        if let Some(text) = tx
            .focused()
            .and_then(|key| pool::keyed(s, key))
            .and_then(input::selected)
        {
            tx.copy(text);
        }
    } else if tx.focused().and_then(|key| pool::keyed(s, key)).is_some() {
        tx.request_paste();
    } else {
        s.notice = Some("Focus a terminal before pasting.".into());
    }
}

/// Paste a path into the specific PTY that requested it. Never send a
/// newline, shell control characters or input to a different machine.
pub(crate) fn paste_snapshot(
    s: &mut State,
    machine: &str,
    session: &str,
    path: &str,
    tx: &mut Tx,
) -> Result<(), String> {
    let Some(token) = pool::all(s)
        .find(|term| {
            term.id == session
                && term.machine == machine
                && term.via.is_none()
                && matches!(term.phase, Phase::Ready | Phase::Demo(_))
                && (s.active.as_deref() == Some(session) || s.ui.shell.as_deref() == Some(session))
        })
        .map(|term| term.token)
    else {
        return Err("The original terminal is no longer active.".into());
    };
    if path.is_empty() || path.len() > 8192 || path.chars().any(char::is_control) {
        return Err("Invalid snapshot path.".into());
    }
    let quoted = format!("'{}' ", path.replace('\'', "'\\''"));
    pool::with(s, token, |s| input::paste(s, &quoted, tx));
    focus_id(s, session, tx);
    Ok(())
}

pub fn focus(tx: &mut Tx) {
    tx.focus_when_shown(GRID, false);
}

pub fn open(s: &mut State, machine: &str, id: &str, tx: &mut Tx) {
    if s.terminal.via.is_none()
        && s.terminal.id == id
        && s.terminal.machine == machine
        && !matches!(
            s.terminal.phase,
            Phase::Closed | Phase::Failed(_) | Phase::Exited
        )
    {
        focus(tx);
        return;
    }
    close(s, tx);
    let term = &mut s.terminal;
    term.machine = machine.into();
    term.id = id.into();
    term.phase = Phase::Sizing;
    focus(tx);
}

pub fn open_via(s: &mut State, hub: &str, name: &str, id: &str, tx: &mut Tx) {
    let term = &s.terminal;
    let restore = match &term.via {
        Some(via) => via.restore.clone(),
        None if !matches!(term.phase, Phase::Closed | Phase::Exited) => {
            Some((term.machine.clone(), term.id.clone()))
        }
        _ => None,
    };
    close(s, tx);
    s.terminal.via = Some(Hub {
        name: name.into(),
        restore,
    });
    s.terminal.machine = hub.into();
    s.terminal.id = id.into();
    s.terminal.phase = Phase::Sizing;
    focus(tx);
}

pub(crate) fn via(s: &State) -> bool {
    s.terminal.via.is_some()
}

pub fn close_via(s: &mut State, tx: &mut Tx) {
    let Some(via) = &mut s.terminal.via else {
        return;
    };
    let restore = via.restore.take();
    close(s, tx);
    if let Some((machine, id)) = restore
        && s.machine(&id) == machine
        && s.sessions.iter().any(|session| {
            session.id == id
                && !session.archived
                && session.view == saturn_base::protocol::SessionView::Terminal
        })
    {
        open(s, &machine, &id, tx);
    }
}

pub fn close(s: &mut State, _tx: &mut Tx) {
    if matches!(s.terminal.phase, Phase::Closed) {
        return;
    }
    let old = std::mem::take(&mut s.terminal);
    s.terminal.generation = old.generation.wrapping_add(1);
    if !s.sample
        && matches!(
            old.phase,
            Phase::Attaching { .. } | Phase::Ready | Phase::Exited | Phase::Failed(_)
        )
    {
        let (method, params) = old.route("pty.detach", json!({}));
        s.request(&old.machine, method, params, |_, _, _| {});
    }
}

pub fn link(s: &mut State, machine: &str, online: bool, _tx: &mut Tx) {
    pool::link(s, machine, online);
}

/// A restarted process uses its previous session ID. Reattach only the
/// exited grid that belongs to this daemon, preserving other split panes.
pub(crate) fn restarted(s: &mut State, machine: &str, id: &str) {
    if s.sample {
        return;
    }
    let token = pool::all(s)
        .find(|term| {
            term.machine == machine
                && term.id == id
                && term.via.is_none()
                && matches!(term.phase, Phase::Exited)
        })
        .map(|term| term.token);
    if let Some(token) = token {
        pool::with(s, token, |s| {
            s.terminal.selection = None;
            s.terminal.wheel = 0.;
            attach(s);
        });
    }
}

fn connect(s: &mut State, machine: &str, online: bool) {
    let term = &mut s.terminal;
    if s.sample
        || term.machine != machine
        || matches!(term.phase, Phase::Closed | Phase::Exited | Phase::Sizing)
    {
        return;
    }
    if !online {
        term.generation = term.generation.wrapping_add(1);
        term.phase = Phase::Offline;
    } else if matches!(term.phase, Phase::Offline | Phase::Failed(_)) {
        attach(s);
    }
}

fn fit(s: &mut State, rows: u16, cols: u16, cell_w_px: u32, cell_h_px: u32) {
    let style = resolved_style(s);
    let kind = s.terminal_config.engine;
    let term = &mut s.terminal;
    let cell_px = (cell_w_px.max(1), cell_h_px.max(1));
    if (term.size == Some((rows, cols)) && term.cell_px == cell_px)
        || matches!(term.phase, Phase::Closed)
    {
        return;
    }
    term.size = Some((rows, cols));
    term.cell_px = cell_px;
    term.selection = None;
    if term.engine.kind() != kind.effective() {
        term.engine = engine::create(kind, rows, cols, cell_px.0, cell_px.1, &style);
    } else {
        term.engine.resize(rows, cols, cell_px.0, cell_px.1);
        term.engine.apply_style(&style);
    }
    match term.phase {
        Phase::Sizing if s.sample => {
            let mut shell = demo::Shell::default();
            shell.start(&mut *term.engine);
            term.phase = Phase::Demo(shell);
        }
        Phase::Sizing => attach(s),
        Phase::Ready => resize(s),
        _ => {}
    }
}

fn attach(s: &mut State) {
    let term = &mut s.terminal;
    let Some((rows, cols)) = term.size else {
        return;
    };
    term.generation = term.generation.wrapping_add(1);
    let generation = term.generation;
    term.phase = Phase::Attaching {
        pending: String::new(),
        exited: false,
    };
    let machine = term.machine.clone();
    let (method, params) = term.route("pty.attach", json!({"cols":cols,"rows":rows}));
    let token = term.token;
    s.request(&machine, method, params, move |s, result, _| {
        pool::with(s, token, |s| {
            let style = resolved_style(s);
            let kind = s.terminal_config.engine;
            let term = &mut s.terminal;
            if term.generation != generation {
                return;
            }
            let Phase::Attaching { pending, exited } = &term.phase else {
                return;
            };
            let reply = match result {
                Ok(v) => v,
                Err(e) => {
                    term.phase = Phase::Failed(e);
                    return;
                }
            };
            let size = term.size.unwrap_or((rows, cols));
            let (cw, ch) = term.cell_px;
            term.engine = engine::create(kind, size.0, size.1, cw, ch, &style);
            // Replay first, then consume events received while the RPC was in flight.
            // Old prompt queries in the replay cannot require fresh input.
            term.engine
                .feed(reply["scrollback"].as_str().unwrap_or_default().as_bytes());
            term.engine.clear_replies();
            term.engine.feed(pending.as_bytes());
            term.phase = if *exited { Phase::Exited } else { Phase::Ready };
            if size != (rows, cols) {
                resize(s);
            }
            respond(s);
        })
    });
}

fn resize(s: &mut State) {
    let term = &s.terminal;
    if let Some((rows, cols)) = term.size
        && matches!(term.phase, Phase::Ready)
    {
        send(s, "pty.resize", json!({"cols":cols,"rows":rows}));
    }
}

fn send(s: &mut State, method: &str, params: Value) {
    let term = &s.terminal;
    if !matches!(term.phase, Phase::Ready) || s.sample {
        return;
    }
    let machine = term.machine.clone();
    let generation = term.generation;
    let (method, params) = term.route(method, params);
    let token = term.token;
    s.request(&machine, method, params, move |s, result, _| {
        pool::with(s, token, |s| {
            let term = &mut s.terminal;
            if let Err(e) = result
                && term.generation == generation
                && matches!(term.phase, Phase::Ready)
            {
                term.phase = Phase::Failed(e);
            }
        })
    });
}

fn respond(s: &mut State) {
    let reply = s.terminal.engine.take_replies();
    if !reply.is_empty()
        && let Ok(text) = String::from_utf8(reply)
    {
        send(s, "pty.input", json!({"data":text}));
    }
}

fn write(s: &mut State, text: &str) {
    let term = &mut s.terminal;
    term.selection = None;
    term.engine.scroll_bottom();
    match &mut term.phase {
        Phase::Demo(shell) => shell.input(&mut *term.engine, text),
        Phase::Ready => send(s, "pty.input", json!({"data":text})),
        _ => {}
    }
}

pub fn event(s: &mut State, machine: &str, name: &str, data: &Value, _tx: &mut Tx) {
    let Some(token) = pool::route(s, machine, name, data) else {
        return;
    };
    pool::with(s, token, |s| deliver(s, machine, name, data));
}

fn deliver(s: &mut State, machine: &str, name: &str, data: &Value) {
    let term = &mut s.terminal;
    if s.sample || term.machine != machine || data["id"] != term.id {
        return;
    }
    let name = match &term.via {
        Some(via) if name == "hub.pty.data" && data["name"] == via.name => "pty.data",
        Some(_) => return,
        None => name,
    };
    match (name, &mut term.phase) {
        ("pty.exit", Phase::Attaching { exited, .. }) => *exited = true,
        ("pty.exit", Phase::Ready) => term.phase = Phase::Exited,
        ("pty.data", Phase::Attaching { pending, .. }) => {
            pending.push_str(data["data"].as_str().unwrap_or_default())
        }
        ("pty.data", Phase::Ready) => {
            if let Some(raw) = data["data"].as_str() {
                term.engine.feed(raw.as_bytes());
                respond(s);
            }
        }
        _ => {}
    }
}

pub fn render(s: &State, _cx: &mut Cx<State>) -> El {
    let style = resolved_style(s);
    if s.terminal.via.is_some() {
        return col().w_full().h_full().fill(c(style.bg));
    }
    pane(s, &s.terminal)
}

pub fn render_via(s: &State) -> Option<El> {
    s.terminal.via.as_ref().map(|_| pane(s, &s.terminal))
}

fn pane(s: &State, term: &Terminal) -> El {
    let t = &s.theme;
    let style = resolved_style(s);
    let token = term.token;
    let metrics = grid::Metrics::new(style.font_size);
    let pad_x = style.padding_x;
    let pad_y = style.padding_y;
    let cw = metrics.w.round().max(1.) as u32;
    let ch = metrics.h.round().max(1.) as u32;
    let mut pane = col()
        .key(format!("terminal-{}-{}", term.machine, term.id))
        .w_full()
        .h_full()
        .min_w(0.)
        .min_h(0.)
        .pt(pad_y)
        .pl(pad_x)
        .fill(c(style.bg))
        .clip_soft(0.)
        .on_layout_tx(move |s: &mut State, [_, _, w, h], tx| {
            pool::with(s, token, |s| {
                let (rows, cols) = metrics.size((w - pad_x).max(metrics.w * 2.), (h - pad_y).max(metrics.h));
                if s.terminal.size != Some((rows, cols)) || s.terminal.cell_px != (cw, ch) {
                    fit(s, rows, cols, cw, ch);
                } else {
                    tx.live_only();
                }
            })
        })
        .child(grid::render(s, term, metrics, &style));
    let note = match &term.phase {
        Phase::Closed => Some("No terminal is open."),
        Phase::Offline => Some("Disconnected. Waiting to reconnect…"),
        Phase::Attaching { .. } | Phase::Sizing => Some("Connecting…"),
        Phase::Exited => Some("Process exited."),
        Phase::Failed(e) => Some(e.as_str()),
        _ => None,
    };
    if let Some(note) = note {
        pane = pane.child(
            label(note, t.small_font, 400., t.muted)
                .wrap()
                .padding(8.)
                .fill(c(t.panel))
                .radius(7.)
                .pin(Some(12.), None, None, Some(12.)),
        );
    }
    if term.via.is_none()
        && term.selection.is_some()
        && s.active()
            .is_some_and(|x| x.view == saturn_base::protocol::SessionView::Chat)
    {
        pane = pane.child(
            rune_ui::row()
                .key("terminal-attach")
                .label("Add to chat")
                .role("button")
                .focusable(true)
                .center()
                .px(9.)
                .h(26.)
                .radius(7.)
                .hover(c(t.hover))
                .pin(None, Some(10.), Some(18.), None)
                .fill(c(t.side))
                .border(1., c(t.divider))
                .child(label("Add to chat", t.small_font, 400., t.text))
                .on_press(move |s: &mut State, tx: &mut Tx| {
                    pool::with(s, token, |s| {
                        if let Some(text) = input::selected(&s.terminal) {
                            crate::chat::insert(s, &format!("\n```text\n{text}\n```\n"), tx);
                            s.terminal.selection = None;
                        }
                    })
                }),
        );
    }
    pane
}

#[cfg(test)]
mod tests;
