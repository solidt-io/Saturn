//! Saturn's desktop vector catalog, shared visually with packages/desktop/src/ui/icons.ts.
use rune_ui::Icon;

pub fn lookup(name: &str) -> Option<&'static Icon> {
    macro_rules! outline {
        ($name:literal,$body:literal) => {
            &Icon {name:$name,view:24.,body:concat!(r#"<g fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round">"#,$body,"</g>")}
        };
    }
    macro_rules! filled {
        ($name:literal,$body:literal) => {
            &Icon {
                name: $name,
                view: 24.,
                body: concat!(r#"<g fill="currentColor" stroke="none">"#, $body, "</g>"),
            }
        };
    }
    Some(match name {
        "calendar" => outline!(
            "calendar",
            r##"<rect x="3" y="5" width="18" height="16" rx="3"/><path d="M7 3v4m10-4v4M3 10h18m-14 4h2m3 0h2m-7 3h2"/>"##
        ),
        "cube" => outline!(
            "cube",
            r##"<path d="m12 2 9 5v10l-9 5-9-5V7zM3 7l9 5 9-5m-9 5v10M7.5 4.5l9 5"/>"##
        ),
        "bug" => outline!(
            "bug",
            r##"<rect x="7" y="7" width="10" height="14" rx="5"/><path d="m8 3 2 4m6-4-2 4m-7 4L3 8m4 6H2m5 3-4 3m14-9 4-3m-4 6h5m-5 3 4 3m-9-6v7"/>"##
        ),
        "task" => outline!(
            "task",
            r##"<rect x="4" y="4" width="16" height="16" rx="3"/><path d="m8 12 3 3 5-6"/>"##
        ),
        "skills" => outline!(
            "skills",
            r##"<path d="m12 3 10 5-10 5L2 8zM2 12l10 5 10-5M2 16l10 5 10-5"/>"##
        ),
        "history" => outline!(
            "history",
            r##"<path d="M3 4v6h6M3 10a9 9 0 1 1 2 8M12 7v5l3 2"/>"##
        ),
        "filter" => outline!(
            "filter",
            r##"<path d="M3 6h7m4 0h7M3 12h12m4 0h2M3 18h3m4 0h11"/><circle cx="12" cy="6" r="2"/><circle cx="17" cy="12" r="2"/><circle cx="8" cy="18" r="2"/>"##
        ),
        "canvas" => outline!(
            "canvas",
            r##"<rect x="3" y="3" width="18" height="14" rx="2"/><path d="M7 12l4-5 3 4 2-2 2 3M12 17v4M8 21h8"/>"##
        ),
        "tag" => outline!(
            "tag",
            r##"<path d="M3 3h9l9 9-9 9-9-9z"/><circle cx="8" cy="8" r="1.25"/>"##
        ),
        "lanes" => outline!(
            "lanes",
            r##"<rect x="3" y="4" width="18" height="16" rx="3"/><path d="M9 4v16m6-16v16"/>"##
        ),
        "rows" => outline!("rows", r##"<path d="M4 6h16M4 12h16M4 18h16"/>"##),
        "overview" => outline!(
            "overview",
            r##"<rect x="3" y="3" width="7" height="7" rx="2"/><rect x="14" y="3" width="7" height="7" rx="2"/><rect x="3" y="14" width="7" height="7" rx="2"/><rect x="14" y="14" width="7" height="7" rx="2"/>"##
        ),
        "volume" => outline!(
            "volume",
            r##"<path d="M3 9h4l5-4v14l-5-4H3zM16 8a6 6 0 0 1 0 8M19 5a10 10 0 0 1 0 14"/>"##
        ),
        "reply" => outline!("reply", r##"<path d="M9 5 3 11l6 6M3 11h10q8 0 8 9"/>"##),
        "microphone" => outline!(
            "microphone",
            r##"<rect x="9" y="2" width="6" height="13" rx="3"/><path d="M5 10v2a7 7 0 0 0 14 0v-2M12 19v3"/>"##
        ),
        "pin" => outline!(
            "pin",
            r##"<path d="M15 3l6 6-3 1-4 5v4l-9-9h4l5-4zM10 14l-7 7"/>"##
        ),
        "logo" => outline!(
            "logo",
            r##"<circle cx="12" cy="12" r="5"/><ellipse cx="12" cy="12" rx="10.5" ry="3.6" transform="rotate(-22 12 12)"/>"##
        ),
        "copy" => outline!(
            "copy",
            r##"<rect x="8" y="8" width="12" height="13" rx="2"/><path d="M15 5V4a1 1 0 0 0-1-1H5a2 2 0 0 0-2 2v10a1 1 0 0 0 1 1h1"/>"##
        ),
        "sort" => outline!(
            "sort",
            r##"<path d="M7 20V4m-4 4 4-4 4 4m6-4v16m-4-4 4 4 4-4"/>"##
        ),
        "compose" => outline!(
            "compose",
            r##"<path d="M11 4H6a2 2 0 0 0-2 2v12a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2v-5"/><path d="M17.6 3.4a2 2 0 0 1 2.9 2.9L12 14.8l-3.6.8.8-3.6Z"/>"##
        ),
        "board" => outline!(
            "board",
            r##"<rect x="3" y="4" width="18" height="16" rx="2.5"/><path d="M9 4v16M15 4v16"/>"##
        ),
        "sessions" => outline!(
            "sessions",
            r##"<circle cx="12" cy="12" r="8.5"/><path d="M12 7.5V12l3 2"/>"##
        ),
        "forge" => outline!(
            "forge",
            r##"<circle cx="6" cy="6" r="2.3"/><circle cx="6" cy="18" r="2.3"/><circle cx="18" cy="18" r="2.3"/><path d="M6 8.3v7.4M18 15.7V10a3 3 0 0 0-3-3h-4"/><path d="m13 4.8-2.2 2.2 2.2 2.2"/>"##
        ),
        "services" => outline!(
            "services",
            r##"<rect x="3.5" y="4" width="17" height="7" rx="2"/><rect x="3.5" y="13" width="17" height="7" rx="2"/><path d="M7.5 7.5h.01M7.5 16.5h.01"/>"##
        ),
        "usage" => outline!(
            "usage",
            r##"<path d="M4 17.5a8 8 0 1 1 16 0"/><path d="m12 17.5 3.8-5.5"/>"##
        ),
        "wiki" => outline!(
            "wiki",
            r##"<path d="M5 5.5A2.5 2.5 0 0 1 7.5 3H19v15H7.5A2.5 2.5 0 0 0 5 20.5Z"/><path d="M5 20.5V5.5M19 18v3H7.5"/>"##
        ),
        "gear" => outline!(
            "gear",
            r##"<circle cx="12" cy="12" r="3"/><path d="M19.4 15a1.7 1.7 0 0 0 .3 1.8l.1.1a2 2 0 1 1-2.8 2.8l-.1-.1a1.7 1.7 0 0 0-1.8-.3 1.7 1.7 0 0 0-1 1.5V21a2 2 0 1 1-4 0v-.1a1.7 1.7 0 0 0-1.1-1.5 1.7 1.7 0 0 0-1.8.3l-.1.1a2 2 0 1 1-2.8-2.8l.1-.1a1.7 1.7 0 0 0 .3-1.8 1.7 1.7 0 0 0-1.5-1H3a2 2 0 1 1 0-4h.1a1.7 1.7 0 0 0 1.5-1.1 1.7 1.7 0 0 0-.3-1.8l-.1-.1a2 2 0 1 1 2.8-2.8l.1.1a1.7 1.7 0 0 0 1.8.3H9a1.7 1.7 0 0 0 1-1.5V3a2 2 0 1 1 4 0v.1a1.7 1.7 0 0 0 1 1.5 1.7 1.7 0 0 0 1.8-.3l.1-.1a2 2 0 1 1 2.8 2.8l-.1.1a1.7 1.7 0 0 0-.3 1.8V9a1.7 1.7 0 0 0 1.5 1H21a2 2 0 1 1 0 4h-.1a1.7 1.7 0 0 0-1.5 1Z"/>"##
        ),
        "terminal" => outline!(
            "terminal",
            r##"<rect x="3" y="4" width="18" height="16" rx="2.5"/><path d="m7.5 9.5 3 2.5-3 2.5M12.5 15h4"/>"##
        ),
        "chat" => outline!(
            "chat",
            r##"<path d="M4 6.5A2.5 2.5 0 0 1 6.5 4h11A2.5 2.5 0 0 1 20 6.5v7a2.5 2.5 0 0 1-2.5 2.5H10l-4.5 4v-4h0A1.5 1.5 0 0 1 4 14.5Z"/>"##
        ),
        "sparkle" => outline!(
            "sparkle",
            r##"<path d="M12 3.5 13.9 9l5.6 1.9-5.6 1.9L12 18.5l-1.9-5.7-5.6-1.9L10.1 9Z"/><path d="M19 17v4M17 19h4"/>"##
        ),
        "play" => filled!("play", r##"<path d="M8 5.5v13l10.5-6.5Z"/>"##),
        "stop" => filled!(
            "stop",
            r##"<rect x="7" y="7" width="10" height="10" rx="2"/>"##
        ),
        "plus" => outline!("plus", r##"<path d="M12 5v14M5 12h14"/>"##),
        "search" => outline!(
            "search",
            r##"<circle cx="11" cy="11" r="6.5"/><path d="m20 20-4.2-4.2"/>"##
        ),
        "folder" => outline!(
            "folder",
            r##"<path d="M3.5 7.5a2 2 0 0 1 2-2h4l2 2h7a2 2 0 0 1 2 2v7.5a2 2 0 0 1-2 2h-13a2 2 0 0 1-2-2Z"/>"##
        ),
        "branch" => outline!(
            "branch",
            r##"<circle cx="6.5" cy="5.5" r="2"/><circle cx="6.5" cy="18.5" r="2"/><circle cx="17.5" cy="7.5" r="2"/><path d="M6.5 7.5v9M17.5 9.5c0 4-3.5 5-9 6.5"/>"##
        ),
        "chev-d" => outline!("chev-d", r##"<path d="m6.5 9.5 5.5 5.5 5.5-5.5"/>"##),
        "chev-r" => outline!("chev-r", r##"<path d="m9.5 6.5 5.5 5.5-5.5 5.5"/>"##),
        "back" => outline!("back", r##"<path d="M19 12H5.5M11 6l-6 6 6 6"/>"##),
        "forward" => outline!("forward", r##"<path d="M5 12h13.5M13 6l6 6-6 6"/>"##),
        "pick" => outline!(
            "pick",
            r##"<path d="M4.5 4.5 11 20l2.3-6.7L20 11Z"/><path d="m13.5 13.5 5.5 5.5"/>"##
        ),
        "minus" => outline!("minus", r##"<path d="M5 12h14"/>"##),
        "updown" => outline!("updown", r##"<path d="m8 9.5 4-4 4 4M8 14.5l4 4 4-4"/>"##),
        "more" => filled!(
            "more",
            r##"<circle cx="5.5" cy="12" r="1.7"/><circle cx="12" cy="12" r="1.7"/><circle cx="18.5" cy="12" r="1.7"/>"##
        ),
        "inspector" => outline!(
            "inspector",
            r##"<rect x="3" y="4" width="18" height="16" rx="2.5"/><path d="M14.5 4v16"/>"##
        ),
        "image" => outline!(
            "image",
            r##"<rect x="3.5" y="4.5" width="17" height="15" rx="2.5"/><circle cx="9" cy="10" r="1.8"/><path d="m20.5 15.5-4.5-4.5-8.5 8.5"/>"##
        ),
        "up" => outline!("up", r##"<path d="M12 18.5v-13M6.5 11 12 5.5l5.5 5.5"/>"##),
        "check" => outline!("check", r##"<path d="m5.5 12.5 4.5 4.5 8.5-10"/>"##),
        "x" => outline!("x", r##"<path d="M6.5 6.5l11 11M17.5 6.5l-11 11"/>"##),
        "send" => outline!(
            "send",
            r##"<path d="M20.5 3.5 10 14"/><path d="M20.5 3.5 14 20.5l-4-6.5-6.5-4Z"/>"##
        ),
        "update" => outline!(
            "update",
            r##"<path d="M12 4v10.5"/><path d="m7.5 10 4.5 4.5 4.5-4.5"/><path d="M5 19.5h14"/>"##
        ),
        "refresh" => outline!(
            "refresh",
            r##"<path d="M19.5 12a7.5 7.5 0 1 1-2.2-5.3"/><path d="M19.5 4.5v4h-4"/>"##
        ),
        "archive" => outline!(
            "archive",
            r##"<rect x="3.5" y="4.5" width="17" height="4.5" rx="1"/><path d="M5 9v9.5a1.5 1.5 0 0 0 1.5 1.5h11a1.5 1.5 0 0 0 1.5-1.5V9M10 13h4"/>"##
        ),
        "settle" => outline!(
            "settle",
            r##"<path d="M4 13.5v5a1.5 1.5 0 0 0 1.5 1.5h13a1.5 1.5 0 0 0 1.5-1.5v-5"/><path d="M12 4v10M8 10l4 4 4-4"/>"##
        ),
        "out" => outline!(
            "out",
            r##"<path d="M14 4h6v6M20 4l-8.5 8.5"/><path d="M18 14v4.5a1.5 1.5 0 0 1-1.5 1.5h-11A1.5 1.5 0 0 1 4 18.5v-11A1.5 1.5 0 0 1 5.5 6H10"/>"##
        ),
        "warn" => outline!(
            "warn",
            r##"<path d="M10.3 4.3 2.6 18a2 2 0 0 0 1.7 3h15.4a2 2 0 0 0 1.7-3L13.7 4.3a2 2 0 0 0-3.4 0Z"/><path d="M12 9.5v4M12 17h.01"/>"##
        ),
        "keyboard" => outline!(
            "keyboard",
            r##"<rect x="2.5" y="6" width="19" height="12" rx="2"/><path d="M6.5 10h.01M10 10h.01M14 10h.01M17.5 10h.01M7.5 14h9"/>"##
        ),
        "doc" => outline!(
            "doc",
            r##"<path d="M6.5 3h8l4 4v12.5a1.5 1.5 0 0 1-1.5 1.5h-10.5A1.5 1.5 0 0 1 5 19.5v-15A1.5 1.5 0 0 1 6.5 3Z"/><path d="M14 3v4.5h4.5M8.5 12.5h7M8.5 16h5"/>"##
        ),
        "trash" => outline!(
            "trash",
            r##"<path d="M4 7h16M10 11v6M14 11v6M6 7l1 12.5A1.5 1.5 0 0 0 8.5 21h7a1.5 1.5 0 0 0 1.5-1.5L18 7M9 7V4.5A1.5 1.5 0 0 1 10.5 3h3A1.5 1.5 0 0 1 15 4.5V7"/>"##
        ),
        "down" => outline!("down", r##"<path d="M12 4v11M7 10.5l5 5 5-5M5 20h14"/>"##),
        "link" => outline!(
            "link",
            r##"<path d="M9.5 14.5 14.5 9.5"/><path d="M11 6.5l1.5-1.5a4 4 0 0 1 5.7 5.7L16.7 12M13 17.5 11.5 19a4 4 0 0 1-5.7-5.7L7.3 12"/>"##
        ),
        "cpu" => outline!(
            "cpu",
            r##"<rect x="6" y="6" width="12" height="12" rx="2"/><path d="M9.5 2.5v3.5M14.5 2.5v3.5M9.5 18v3.5M14.5 18v3.5M2.5 9.5H6M2.5 14.5H6M18 9.5h3.5M18 14.5h3.5"/>"##
        ),
        "bolt" => outline!(
            "bolt",
            r##"<path d="M13 2.5 4.5 13.5H12l-1 8 8.5-11H12Z"/>"##
        ),
        "phone" => outline!(
            "phone",
            r##"<rect x="7" y="2.5" width="10" height="19" rx="2"/><path d="M11 18.5h2"/>"##
        ),
        "laptop" => outline!(
            "laptop",
            r##"<rect x="4.5" y="5" width="15" height="10.5" rx="1.5"/><path d="M2.5 19h19"/>"##
        ),
        "eye" => outline!(
            "eye",
            r##"<path d="M3 12s3.5-6.5 9-6.5 9 6.5 9 6.5-3.5 6.5-9 6.5S3 12 3 12Z"/><circle cx="12" cy="12" r="3"/>"##
        ),
        "lock" => outline!(
            "lock",
            r##"<rect x="5" y="10.5" width="14" height="10" rx="2"/><path d="M8.5 10.5V7.5a3.5 3.5 0 0 1 7 0v3"/>"##
        ),
        "eyeoff" => outline!(
            "eyeoff",
            r##"<path d="M3.5 3.5l17 17M10.6 5.6A9.7 9.7 0 0 1 12 5.5c5.5 0 9 6.5 9 6.5a16 16 0 0 1-2.6 3.4M6.6 6.6C4.3 8.2 3 12 3 12s3.5 6.5 9 6.5a8.8 8.8 0 0 0 4.4-1.1M9.9 9.9a3 3 0 0 0 4.2 4.2"/>"##
        ),
        "type" => outline!(
            "type",
            r##"<path d="M4 8V5h16v3M12 5v14m-4 0h8"/>"##
        ),
        "eraser" => outline!(
            "eraser",
            r##"<path d="M10 19H6l-3-3a2 2 0 0 1 0-3l10-10a2 2 0 0 1 3 0l5 5a2 2 0 0 1 0 3l-8 8H10Zm-3-10 9 7m-6 3h11"/>"##
        ),
        "pencil" => outline!(
            "pencil",
            r##"<path d="M16.6 4.4a2 2 0 0 1 2.9 2.9L8 18.8l-3.8 1 1-3.8Z"/>"##
        ),
        "clock" => outline!(
            "clock",
            r##"<circle cx="12" cy="12" r="8.5"/><path d="M12 7.5V12l3 2"/>"##
        ),
        "undo" => outline!(
            "undo",
            r##"<path d="M9 14 4.5 9.5 9 5"/><path d="M4.5 9.5H15a4.5 4.5 0 0 1 0 9h-3"/>"##
        ),
        "film" => outline!(
            "film",
            r##"<rect x="3.5" y="5" width="17" height="14" rx="2.5"/><path d="M3.5 9.5h17M3.5 14.5h17M8 5v14M16 5v14"/>"##
        ),
        "record" => filled!(
            "record",
            r##"<circle cx="12" cy="12" r="5.5" fill="currentColor" stroke="none"/>"##
        ),
        "arrow" => outline!("arrow", r##"<path d="M5 19 19 5M10 5h9v9"/>"##),
        "box" => outline!(
            "box",
            r##"<rect x="4.5" y="6" width="15" height="12" rx="1"/>"##
        ),
        "camera" => outline!(
            "camera",
            r##"<path d="M4.5 8.5A1.5 1.5 0 0 1 6 7h2l1.5-2h5L16 7h2a1.5 1.5 0 0 1 1.5 1.5v9A1.5 1.5 0 0 1 18 19H6a1.5 1.5 0 0 1-1.5-1.5Z"/><circle cx="12" cy="12.5" r="3.5"/>"##
        ),
        "globe" => outline!(
            "globe",
            r##"<circle cx="12" cy="12" r="8.5"/><path d="M3.5 12h17M12 3.5c2.5 2.3 3.5 5.3 3.5 8.5s-1 6.2-3.5 8.5c-2.5-2.3-3.5-5.3-3.5-8.5s1-6.2 3.5-8.5Z"/>"##
        ),
        "sync" => outline!(
            "sync",
            r##"<path d="M19 9.5A7.5 7.5 0 0 0 5.4 8M5 14.5A7.5 7.5 0 0 0 18.6 16"/><path d="M5 4.5V8h3.5M19 19.5V16h-3.5"/>"##
        ),
        "device" => outline!(
            "device",
            r##"<rect x="6.5" y="2.5" width="11" height="19" rx="2.5"/><path d="M10.5 18.5h3"/>"##
        ),
        "power" => outline!(
            "power",
            r##"<path d="M12 3v8.5"/><path d="M7.2 6.5a7 7 0 1 0 9.6 0"/>"##
        ),
        "rotate" => outline!(
            "rotate",
            r##"<path d="M4.5 12a7.5 7.5 0 0 1 13-5.1M19.5 12a7.5 7.5 0 0 1-13 5.1"/><path d="M17.5 3v4h-4M6.5 21v-4h4"/>"##
        ),
        "navhome" => outline!("navhome", r##"<circle cx="12" cy="12" r="6"/>"##),
        "recents" => outline!(
            "recents",
            r##"<rect x="6" y="6" width="12" height="12" rx="1.5"/>"##
        ),
        "apps" => outline!(
            "apps",
            r##"<rect x="4.5" y="4.5" width="5.5" height="5.5" rx="1.2"/><rect x="14" y="4.5" width="5.5" height="5.5" rx="1.2"/><rect x="4.5" y="14" width="5.5" height="5.5" rx="1.2"/><rect x="14" y="14" width="5.5" height="5.5" rx="1.2"/>"##
        ),
        _ => return None,
    })
}
