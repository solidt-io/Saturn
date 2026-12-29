//! A Rune terminal grid backed by saturnd's PTY stream. The remote shell
//! belongs to the daemon. Closing this view only detaches its output stream.
mod demo;
mod grid;
mod input;
mod pool;
pub(crate) use pool::{sync,focus_id,render_id};

use crate::{
    Appearance, State,
    style::{c, label},
};
use rune_ui::{Cx, El, KeyEvent, Tx, col};
use serde_json::{Value, json};
use vt100::Parser;

const GRID: &str = "terminal-grid";
const SCROLLBACK: usize = 10_000;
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
    token:u64,
    key:String,
    machine: String,
    id: String,
    via: Option<Hub>,
    generation: u64,
    phase: Phase,
    parser: Parser<Devices>,
    size: Option<Point>,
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
        Self {
            token:pool::token(),
            key:GRID.to_owned(),
            machine: String::new(),
            id: String::new(),
            via: None,
            generation: 0,
            phase: Phase::Closed,
            parser: parser(24, 80),
            size: None,
            selection: None,
            wheel: 0.,
            focused: false,
        }
    }
}

// Only answer terminal status queries. In particular OSC 52 must never read
// from or write to the desktop clipboard on behalf of remote programs.
#[derive(Default)]
struct Devices(String);

impl vt100::Callbacks for Devices {
    fn unhandled_csi(
        &mut self,
        screen: &mut vt100::Screen,
        first: Option<u8>,
        second: Option<u8>,
        params: &[&[u16]],
        command: char,
    ) {
        if first.is_some() || second.is_some() {
            return;
        }
        let arg = params
            .first()
            .and_then(|p| p.first())
            .copied()
            .unwrap_or_default();
        match (command, arg) {
            ('n', 5) => self.0.push_str("\x1b[0n"),
            ('n', 6) => {
                let (y, x) = screen.cursor_position();
                self.0.push_str(&format!("\x1b[{};{}R", y + 1, x + 1));
            }
            ('c', 0) => self.0.push_str("\x1b[?1;2c"),
            _ => {}
        }
    }
}

fn parser(rows: u16, cols: u16) -> Parser<Devices> {
    Parser::new_with_callbacks(rows, cols, SCROLLBACK, Devices::default())
}

pub fn restore_focus(tx: &mut Tx) {
    // Reparenting loses native focus on a grid with no TextEdit model.
    // Ask only for a grid mounted in this update, never one added later.
    if let Some(key)=tx.focused().filter(|k|k.starts_with(GRID)).map(str::to_owned) {
        tx.focus(&key, false);
    }
}

pub fn clipboard(s:&mut State,action:&str,tx:&mut Tx) {
    if action=="terminal.copy" {
        if let Some(text)=tx.focused().and_then(|key|pool::keyed(s,key)).and_then(input::selected){tx.copy(text);}
    } else if tx.focused().and_then(|key|pool::keyed(s,key)).is_some(){tx.request_paste();}
    else {s.notice=Some("Focus a terminal before pasting.".into());}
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
    let Some(token) = pool::all(s).find(|term| {
        term.id == session && term.machine == machine && term.via.is_none()
        && matches!(term.phase, Phase::Ready | Phase::Demo(_))
        && (s.active.as_deref() == Some(session) || s.ui.shell.as_deref() == Some(session))
    }).map(|term|term.token) else {
        return Err("The original terminal is no longer active.".into());
    };
    if path.is_empty() || path.len() > 8192 || path.chars().any(char::is_control) {
        return Err("Invalid snapshot path.".into());
    }
    let quoted = format!("'{}' ", path.replace('\'', "'\\''"));
    pool::with(s,token,|s|input::paste(s, &quoted, tx));
    focus_id(s,session,tx);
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

pub(crate) fn via(s:&State)->bool{s.terminal.via.is_some()}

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
    pool::link(s,machine,online);
}

/// A restarted process uses its previous session ID. Reattach only the
/// exited grid that belongs to this daemon, preserving other split panes.
pub(crate) fn restarted(s: &mut State, machine: &str, id: &str) {
    if s.sample { return; }
    let token = pool::all(s).find(|term| {
        term.machine == machine && term.id == id && term.via.is_none()
            && matches!(term.phase, Phase::Exited)
    }).map(|term| term.token);
    if let Some(token) = token {
        pool::with(s, token, |s| {
            s.terminal.selection = None;
            s.terminal.wheel = 0.;
            attach(s);
        });
    }
}

fn connect(s:&mut State,machine:&str,online:bool){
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

fn fit(s: &mut State, rows: u16, cols: u16) {
    let term = &mut s.terminal;
    if term.size == Some((rows, cols)) || matches!(term.phase, Phase::Closed) {
        return;
    }
    term.size = Some((rows, cols));
    term.selection = None;
    term.parser.screen_mut().set_size(rows, cols);
    match term.phase {
        Phase::Sizing if s.sample => {
            let mut shell = demo::Shell::default();
            shell.start(&mut term.parser);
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
    let token=term.token;
    s.request(&machine, method, params, move |s, result, _|pool::with(s,token,|s|{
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
        term.parser = parser(size.0, size.1);
        // Replay first, then consume events received while the RPC was in flight.
        // Old prompt queries in the replay cannot require fresh input.
        term.parser
            .process(reply["scrollback"].as_str().unwrap_or_default().as_bytes());
        term.parser.callbacks_mut().0.clear();
        term.parser.process(pending.as_bytes());
        term.phase = if *exited { Phase::Exited } else { Phase::Ready };
        if size != (rows, cols) {
            resize(s);
        }
        respond(s);
    }));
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
    let token=term.token;
    s.request(&machine, method, params, move |s, result, _|pool::with(s,token,|s|{
        let term = &mut s.terminal;
        if let Err(e) = result
            && term.generation == generation
            && matches!(term.phase, Phase::Ready)
        {
            term.phase = Phase::Failed(e);
        }
    }));
}

fn respond(s: &mut State) {
    let reply = std::mem::take(&mut s.terminal.parser.callbacks_mut().0);
    if !reply.is_empty() {
        send(s, "pty.input", json!({"data":reply}));
    }
}

fn write(s: &mut State, text: &str) {
    let term = &mut s.terminal;
    term.selection = None;
    term.parser.screen_mut().set_scrollback(0);
    match &mut term.phase {
        Phase::Demo(shell) => shell.input(&mut term.parser, text),
        Phase::Ready => send(s, "pty.input", json!({"data":text})),
        _ => {}
    }
}

pub fn event(s: &mut State, machine: &str, name: &str, data: &Value, _tx: &mut Tx) {
    let Some(token)=pool::route(s,machine,name,data)else{return;};
    pool::with(s,token,|s|deliver(s,machine,name,data));
}

fn deliver(s:&mut State,machine:&str,name:&str,data:&Value){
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
                term.parser.process(raw.as_bytes());
                respond(s);
            }
        }
        _ => {}
    }
}

pub fn render(s: &State, _cx: &mut Cx<State>) -> El {
    if s.terminal.via.is_some() {
        return col().w_full().h_full().fill(c(s.theme.term_background));
    }
    pane(s,&s.terminal)
}

pub fn render_via(s: &State) -> Option<El> {
    s.terminal.via.as_ref().map(|_| pane(s,&s.terminal))
}

fn pane(s: &State,term:&Terminal) -> El {
    let t = &s.theme;
    let token=term.token;
    let metrics = grid::Metrics::new(t.code_font);
    let mut pane = col()
        .key(format!("terminal-{}-{}", term.machine, term.id))
        .w_full()
        .h_full()
        .min_w(0.)
        .min_h(0.)
        .pt(8.)
        .pl(12.)
        .fill(c(s.theme.term_background))
        .clip_soft(0.)
        .on_layout_tx(move |s: &mut State, [_, _, w, h], tx|pool::with(s,token,|s| {
            let (rows, cols) = metrics.size(w - 12., h - 8.);
            if s.terminal.size != Some((rows, cols)) {
                fit(s, rows, cols);
            } else {
                tx.live_only();
            }
        }))
        .child(grid::render(s,term, metrics));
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
                .on_press(move |s: &mut State, tx: &mut Tx|pool::with(s,token,|s| {
                    if let Some(text) = input::selected(&s.terminal) {
                        crate::chat::insert(s, &format!("\n```text\n{text}\n```\n"), tx);
                        s.terminal.selection = None;
                    }
                })),
        );
    }
    pane
}

#[cfg(test)]
mod tests;
