use super::*;
use crate::client::Response;
use rune_ui::{Env, Key, Mods, Runtime};

fn window() -> Runtime<State> {
    let state = State::from_options(crate::Options {
        bundled: true,
        ..Default::default()
    });
    let mut rt = Runtime::new(
        state,
        render,
        (820., 460.),
        Env {
            system_dark: true,
            scale: 1.,
        },
    );
    for bytes in crate::style::FONTS {
        rt.add_static_font(bytes);
    }
    let (sans, mono) = crate::style::FAMILIES;
    rt.set_font_families(sans, mono);
    rt.update(|s, tx| {
        s.drain(tx);
        open(s, "", "demo", tx);
    });
    rt.frame(0.);
    rt.frame(0.02);
    rt
}

#[test]
fn sample_accepts_keys_without_running_a_command_or_sending_requests() {
    let mut rt = window();
    let sequence = rt.state.sequence;
    let (x, y) = rt.find(GRID).unwrap();
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(0.02);
    rt.key(KeyEvent {
        key: Key::Text("echo hej".into()),
        mods: Mods::NONE,
    });
    rt.key(KeyEvent {
        key: Key::Enter,
        mods: Mods::NONE,
    });
    rt.frame(0.02);
    let output = rt.state.terminal.parser.screen().contents();
    assert!(output.lines().any(|line| line == "hej"), "{output}");
    rt.update(close);
    assert_eq!(rt.state.sequence, sequence);
}

#[test]
fn attaches_in_order_and_ignores_cross_machine_and_stale_events() {
    let mut rt = window();
    rt.update(|s, tx| {
        // Keep the mock purely in-memory. Replace the offline response
        // before polling, without ever creating a WebSocket client.
        close(s, tx);
        s.sample = false;
        s.memory = None;
        open(s, "test", "a", tx);
        let seq = s.sequence;
        fit(s, 12, 80);
        assert_eq!(s.sequence, seq + 1);
        event(
            s,
            "other",
            "pty.data",
            &json!({"id":"a","data":"wrong"}),
            tx,
        );
        event(s, "test", "pty.data", &json!({"id":"b","data":"wrong"}), tx);
        event(s, "test", "pty.data", &json!({"id":"a","data":" two"}), tx);
        let Some(Response::Answer(n, reply)) = s.replies.front_mut() else {
            panic!("missing attach");
        };
        assert_eq!(*n, seq + 1);
        *reply = Ok(json!({"scrollback":"one"}));
        s.drain(tx);
        assert_eq!(s.terminal.parser.screen().contents(), "one two");
        fit(s, 16, 84);
        assert_eq!(s.sequence, seq + 2);
        let Some(Response::Answer(_, reply)) = s.replies.front_mut() else {
            panic!("missing resize");
        };
        *reply = Ok(Value::Null);
        s.drain(tx);
        link(s, "test", false, tx);
        event(s, "test", "pty.data", &json!({"id":"a","data":"stale"}), tx);
        assert_eq!(s.terminal.parser.screen().contents(), "one two");
        link(s, "test", true, tx);
        close(s, tx);
        assert_eq!(s.sequence, seq + 4);
        s.drain(tx);
        assert!(matches!(s.terminal.phase, Phase::Closed));
    });
}

#[test]
fn restarted_attaches_the_matching_exited_grid_exactly_once() {
    let mut rt = window();
    rt.update(|s, tx| {
        s.sample = false;
        s.memory = None;
        s.terminal.phase = Phase::Exited;
        let before = s.sequence;
        restarted(s, "other", "demo");
        restarted(s, "", "someone-else");
        assert_eq!(s.sequence, before);
        restarted(s, "", "demo");
        restarted(s, "", "demo");
        assert_eq!(s.sequence, before + 1);
        let Some(Response::Answer(n, reply)) = s.replies.front_mut() else {
            panic!("missing attach");
        };
        assert_eq!(*n, before + 1);
        *reply = Ok(json!({"scrollback":"new shell"}));
        s.drain(tx);
        assert!(matches!(s.terminal.phase, Phase::Ready));
        assert_eq!(s.terminal.parser.screen().contents(), "new shell");
        restarted(s, "", "demo");
        assert_eq!(s.sequence, before + 1);
    });
}

#[test]
fn wide_characters_and_colors_do_not_move_later_cells() {
    let mut parser = parser(2, 20);
    parser.process("a\x1b[41m界\x1b[0mb".as_bytes());
    assert_eq!(parser.screen().cell(0, 3).unwrap().contents(), "b");
    let row = grid::line(
        parser.screen(),
        0,
        grid::Metrics::new(13.),
        &Appearance::default(),
    );
    assert_eq!(row.cell_count(), 1);
    assert!(row.fill_count() >= 1);
    assert_eq!(row.reading_line_text(), Some("a界b"));
}

#[test]
fn hub_routes_every_operation_and_accepts_only_the_selected_environment() {
    let mut rt = window();
    rt.update(|s, tx| {
        close(s, tx);
        s.sample = false;
        s.memory = None;
        let mut direct = s.active().unwrap().clone();
        direct.id = "direct".into();
        direct.view = saturn_base::protocol::SessionView::Terminal;
        s.put_session("test", direct);
        open(s, "test", "direct", tx);
        open_via(s, "test", "lab", "remote", tx);
        for method in ["pty.attach", "pty.resize", "pty.input", "pty.detach"] {
            let (routed, params) = s.terminal.route(method, json!({"data":"hello"}));
            assert_eq!(routed, "hub.pty");
            assert_eq!(
                params,
                json!({"name":"lab","method":method,"params":{"id":"remote","data":"hello"}})
            );
        }
        fit(s, 12, 80);
        let Some(Response::Answer(_, result)) = s.replies.front_mut() else {
            panic!("missing attach");
        };
        *result = Ok(json!({"scrollback":"hello"}));
        for (machine, name, event_name, text) in [
            ("test", "other", "hub.pty.data", "wrong name"),
            ("other", "lab", "hub.pty.data", "wrong hub"),
            ("test", "lab", "pty.data", "direct"),
            ("test", "lab", "hub.pty.data", " world"),
        ] {
            event(
                s,
                machine,
                event_name,
                &json!({"name":name,"id":"remote","data":text}),
                tx,
            );
        }
        s.drain(tx);
        assert_eq!(s.terminal.parser.screen().contents(), "hello world");
        let before = s.sequence;
        close_via(s, tx);
        assert_eq!(s.sequence, before + 1);
        assert_eq!(s.terminal.id, "direct");
        assert!(s.terminal.via.is_none());
        assert_eq!(
            s.terminal.route("pty.attach", json!({})),
            ("pty.attach", json!({"id":"direct"}))
        );
    });
}
