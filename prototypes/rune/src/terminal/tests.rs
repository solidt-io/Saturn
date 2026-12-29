use super::*;
use crate::client::Response;
use config::EngineKind;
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
    let output = rt.state.terminal.engine.contents();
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
        fit(s, 12, 80, 8, 16);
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
        assert_eq!(s.terminal.engine.contents(), "one two");
        fit(s, 16, 84, 8, 16);
        assert_eq!(s.sequence, seq + 2);
        let Some(Response::Answer(_, reply)) = s.replies.front_mut() else {
            panic!("missing resize");
        };
        *reply = Ok(Value::Null);
        s.drain(tx);
        link(s, "test", false, tx);
        event(s, "test", "pty.data", &json!({"id":"a","data":"stale"}), tx);
        assert_eq!(s.terminal.engine.contents(), "one two");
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
        assert_eq!(s.terminal.engine.contents(), "new shell");
        restarted(s, "", "demo");
        assert_eq!(s.sequence, before + 1);
    });
}

#[test]
fn wide_characters_and_colors_do_not_move_later_cells() {
    let style = TerminalConfig::default().resolve(&crate::Appearance::default());
    let mut engines: Vec<Box<dyn TerminalEngine>> = vec![engine::create_vt100(2, 20)];
    if let Ok(ghostty) = engine::create_ghostty(2, 20, &style) {
        engines.push(ghostty);
    }
    for mut eng in engines {
        eng.feed("a\x1b[41m界\x1b[0mb".as_bytes());
        assert_eq!(eng.cell_contents(0, 3).map(|(s, _)| s), Some("b"));
        let row = eng.render_row(0, grid::Metrics::new(13.), &style);
        assert_eq!(row.cell_count(), 1);
        assert!(row.fill_count() >= 1);
        assert_eq!(row.reading_line_text(), Some("a界b"));
    }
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
        fit(s, 12, 80, 8, 16);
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
        assert_eq!(s.terminal.engine.contents(), "hello world");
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

#[test]
fn ghostty_engine_supports_kitty_graphics_osc8_danish_keys_and_live_swap() {
    if !saturn_ghostty_vt::AVAILABLE {
        return;
    }
    let style = TerminalConfig::default().resolve(&crate::Appearance::default());
    let mut eng = engine::create_ghostty(6, 24, &style).unwrap();
    assert_eq!(eng.kind(), EngineKind::Ghostty);

    // OSC 8 hyperlink lookup through browser::terminal_link
    eng.feed(b"\x1b]8;;https://saturn.dev/guide\x1b\\guide\x1b]8;;\x1b\\");
    assert_eq!(
        crate::browser::terminal_link(&*eng, 0, 2).as_deref(),
        Some("https://saturn.dev/guide")
    );

    // Danish UTF-8 / AltGr characters pass through intact
    for ch in ["æ", "ø", "å", "|", "@", "{", "}"] {
        let encoded = eng.encode_key(&KeyEvent {
            key: Key::Text(ch.into()),
            mods: Mods::NONE,
        });
        assert_eq!(encoded.as_deref(), Some(ch));
    }

    // Kitty Graphics Protocol image placement creates a renderable pixel layer
    // for both raw RGBA (f=32) and PNG (f=100, decoded via image crate callback).
    if saturn_ghostty_vt::kitty_graphics_supported() {
        eng.feed(b"\r\n\x1b_Ga=T,f=32,s=1,v=1,i=42,c=2,r=1;/wAA/w==\x1b\\");
        assert_eq!(eng.images().len(), 1);
        assert_eq!(eng.images()[0].viewport_row, 1);

        // Encode a real 1x1 red PNG with the `image` crate and transmit via f=100
        let mut png_bytes = std::io::Cursor::new(Vec::new());
        image::RgbaImage::from_pixel(1, 1, image::Rgba([255, 0, 0, 255]))
            .write_to(&mut png_bytes, image::ImageFormat::Png)
            .unwrap();
        let png_b64 = encode_b64(&png_bytes.into_inner());
        eng.feed(format!("\r\n\x1b_Ga=T,f=100,i=43,c=2,r=1;{png_b64}\x1b\\").as_bytes());
        assert_eq!(eng.images().len(), 2);
        assert_eq!(eng.images()[1].viewport_row, 2);
    }

    // Switching engines live between Ghostty and VT100 in a window
    let mut rt = window();
    assert_eq!(rt.state.terminal.engine.kind(), EngineKind::Ghostty);
    rt.update(|s, tx| {
        crate::settings::patch(s, "terminal_engine", json!("vt100"), tx);
    });
    assert_eq!(rt.state.terminal.engine.kind(), EngineKind::Vt100);
    rt.update(|s, tx| {
        crate::settings::patch(s, "terminal_engine", json!("ghostty"), tx);
    });
    assert_eq!(rt.state.terminal.engine.kind(), EngineKind::Ghostty);
}

fn encode_b64(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = u32::from(chunk[0]);
        let b1 = u32::from(*chunk.get(1).unwrap_or(&0));
        let b2 = u32::from(*chunk.get(2).unwrap_or(&0));
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((n >> 18) & 63) as usize] as char);
        out.push(TABLE[((n >> 12) & 63) as usize] as char);
        out.push(if chunk.len() > 1 { TABLE[((n >> 6) & 63) as usize] as char } else { '=' });
        out.push(if chunk.len() > 2 { TABLE[(n & 63) as usize] as char } else { '=' });
    }
    out
}
