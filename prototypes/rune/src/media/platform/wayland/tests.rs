//! No compositor or audio device is needed for these fixtures.
use super::*;

fn screen() -> Monitor {
    Monitor {
        id: 1,
        name: "DP-1".into(),
        x: -800,
        y: -120,
        width: 2400,
        height: 1600,
        scale: 2.,
        transform: 1,
        active_workspace: Workspace { id: 2 },
        special_workspace: Some(Workspace { id: 0 }),
    }
}

fn window() -> Window {
    Window {
        address: "0x11".into(),
        pid: 1,
        title: "One".into(),
        at: [-760, 20],
        size: [400, 300],
        monitor: 1,
        workspace: Workspace { id: 2 },
        mapped: true,
        hidden: false,
    }
}

#[test]
fn only_a_visible_workspace_on_the_same_rotated_monitor_qualifies() {
    let mut m = screen();
    let mut w = window();
    assert_eq!(m.rect(), Some([-800, -120, 800, 1200]));
    assert!(m.visible(&w));
    w.workspace.id = 1;
    assert!(!m.visible(&w));
    w.workspace.id = 0;
    assert!(!m.visible(&w));
    w.workspace.id = -99;
    m.special_workspace = Some(Workspace { id: -99 });
    assert!(m.visible(&w));
    w.hidden = true;
    assert!(!m.visible(&w));
    w.hidden = false;
    w.monitor += 1;
    assert!(!m.visible(&w));
}

#[test]
fn a_drag_to_the_last_pixel_never_extends_past_the_output() {
    // At 2x, rounding 1/2 and 1599/2 independently used to produce [1,801).
    // wf-recorder would silently capture the full output instead.
    let r = Region {
        x: 1,
        y: 3,
        w: 1599,
        h: 888,
        screen: [1600, 2400],
    };
    let (global, overlay) = screen().geometry(None, Some(r)).unwrap();
    assert_eq!(global, "-799,-118 799x443");
    assert_eq!(overlay, [1, 2, 799, 443]);
}

#[test]
fn window_selection_and_ink_use_the_same_logical_edges_at_fractional_scale() {
    let mut m = screen();
    m.scale = 1.5;
    let r = Region {
        x: 61,
        y: 30,
        w: 389,
        h: 300,
        screen: [600, 450],
    };
    let (global, overlay) = m.geometry(Some(&window()), Some(r)).unwrap();
    assert_eq!(global, "-719,40 259x200");
    assert_eq!(overlay, [81, 160, 259, 200]);
}

#[test]
fn windows_must_fit_the_chosen_monitor_before_capture() {
    let mut w = window();
    let m = screen();
    w.at = [-400, 780];
    assert!(m.geometry(Some(&w), None).is_ok());
    for at in [
        [-801, 10],
        [-399, 10],
        [-700, -121],
        [-700, 781],
        [i32::MAX, 10],
    ] {
        w.at = at;
        assert!(m.geometry(Some(&w), None).is_err());
    }
}

#[test]
fn malformed_or_subpixel_selections_cannot_become_recording_commands() {
    let m = screen();
    let valid = Region {
        x: 0,
        y: 0,
        w: 100,
        h: 100,
        screen: [1600, 2400],
    };
    for r in [
        Region {
            screen: [0, 0],
            ..valid
        },
        Region { w: 2, ..valid },
        Region { y: 2301, ..valid },
        Region {
            x: u32::MAX,
            ..valid
        },
    ] {
        assert!(m.geometry(None, Some(r)).is_err());
    }
    assert!(
        Monitor {
            x: i32::MAX,
            ..screen()
        }
        .rect()
        .is_none()
    );
    assert!(
        Monitor {
            scale: 0.,
            ..screen()
        }
        .rect()
        .is_none()
    );
}

#[test]
fn recorder_requests_continuous_cfr_with_bounded_bursts_and_opt_in_audio() {
    let path = Path::new("/test videos/file.mp4");
    for (fps, preset, microphone) in [
        (30, "preset=superfast", false),
        (60, "preset=ultrafast", true),
    ] {
        let cmd = recorder_command("DP-1", "-799,-118 799x443", fps, microphone, path);
        assert_eq!(cmd.get_program(), "wf-recorder");
        let args: Vec<_> = cmd.get_args().map(|arg| arg.to_str().unwrap()).collect();
        let pair = |flag: &str, value: &str| args.windows(2).any(|p| p == [flag, value]);
        assert!(pair("-o", "DP-1"));
        assert!(pair("-g", "-799,-118 799x443"));
        assert!(pair("-r", &fps.to_string()));
        assert!(args.contains(&"--no-damage") && args.contains(&"-y"));
        assert!(pair("-f", path.to_str().unwrap()));
        assert!(pair("-c", "libx264") && pair("-x", "yuv420p"));
        for option in [
            preset,
            "tune=zerolatency",
            "crf=20",
            "maxrate=32000k",
            "bufsize=32000k",
        ] {
            assert!(pair("-p", option));
        }
        assert_eq!(args.contains(&"--audio-backend=pulse"), microphone);
        assert_eq!(args.contains(&"--audio=@DEFAULT_SOURCE@"), microphone);
        let latency = cmd.get_envs().find(|(key, _)| *key == "PULSE_LATENCY_MSEC");
        if microphone && env::var_os("PULSE_LATENCY_MSEC").is_none() {
            assert_eq!(latency.unwrap().1.unwrap(), "50");
        } else {
            assert!(latency.is_none());
        }
    }
}
