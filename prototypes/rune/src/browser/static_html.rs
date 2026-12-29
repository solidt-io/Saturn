//! HTML from a chat or a selected file uses exactly the same inert parser as
//! Design. There is no browser process, event handler, URL loader or script.
use super::*;
use std::io::Read;

const LIMIT: usize = 512 * 1024;

pub(crate) fn preview(s: &mut State, source: &str, tx: &mut Tx) {
    if source.len() > LIMIT {
        s.error = Some("HTML preview supports fragments up to 512 KiB.".into());
        return;
    }
    s.browser.html = Some(saturn_design::Preview::parse(source, ""));
    s.browser.html_zoom = 100;
    tx.focus_when_shown("browser-html", false);
}

pub(super) fn file(_: &mut State, tx: &mut Tx) {
    tx.open_file(
        rune_ui::FileDialogOptions {
            title: "Preview static HTML".into(),
            ..Default::default()
        },
        |s: &mut State, result, tx| {
            let path = match result {
                Ok(Some(p)) => p,
                Ok(None) => return,
                Err(e) => {
                    s.error = Some(e.to_string());
                    return;
                }
            };
            let read = || -> anyhow::Result<String> {
                use std::os::unix::fs::OpenOptionsExt;
                let file = std::fs::File::options()
                    .read(true)
                    .custom_flags(rustix::fs::OFlags::NONBLOCK.bits() as i32)
                    .open(path)?;
                anyhow::ensure!(file.metadata()?.is_file(), "Select a regular HTML file");
                let mut html = String::new();
                file.take((LIMIT + 1) as u64).read_to_string(&mut html)?;
                Ok(html)
            };
            match read() {
                Ok(html) => preview(s, &html, tx),
                Err(e) => s.error = Some(e.to_string()),
            }
        },
    )
}

pub(super) fn render(s: &State, cx: &Cx<State>) -> Option<El> {
    let doc = s.browser.html.as_ref()?;
    let t = &s.theme;
    let zoom = s.browser.html_zoom;
    let (w, h) = cx.window_size();
    let close = |s: &mut State, _: &mut Tx| s.browser.html = None;
    let mut header = row()
        .w_full()
        .h(46.)
        .center_y()
        .gap(7.)
        .px(12.)
        .child(icon("doc", 16., t.accent))
        .child(label("HTML preview", 14., 600., t.text))
        .child(spring());
    if w >= 725. {
        header = header.child(label(
            "Scripts and network access disabled",
            12.,
            400.,
            t.muted,
        ))
    }
    header = header
        .child(panel::tool(
            t,
            "html-out",
            "Zoom out",
            "minus",
            zoom > 50,
            false,
            |s, _| s.browser.html_zoom -= 10,
        ))
        .child(label(format!("{zoom}%"), 12., 500., t.muted))
        .child(panel::tool(
            t,
            "html-in",
            "Zoom in",
            "plus",
            zoom < 200,
            false,
            |s, _| s.browser.html_zoom += 10,
        ))
        .child(panel::chip(t, "html-close", "Close", false).on_press(close));
    let mut dialog = col()
        .key("browser-html")
        .label("HTML preview")
        .role("dialog")
        .modal_tx(true, close)
        .focusable(true)
        .on_key_preview(move |s: &mut State, e: &KeyEvent, tx: &mut Tx| {
            if e.key == Key::Escape {
                close(s, tx);
                true
            } else {
                false
            }
        })
        .size((w - 48.).min(1180.), (h - 62.).min(960.))
        .radius(13.)
        .clip_rounded(13.)
        .border(1., c(t.border))
        .fill(c(t.panel))
        .child(header);
    if doc.limited {
        dialog = dialog.child(
            label(
                "Unsupported styles or unsafe elements were omitted.",
                12.,
                400.,
                t.muted,
            )
            .px(12.)
            .pb(8.),
        );
    }
    Some(
        col()
            .pin(Some(0.), Some(0.), Some(0.), Some(0.))
            .center()
            .fill(Color::BLACK.alpha(0.57))
            .child(
                dialog.child(
                    col()
                        .key("browser-html-scroll")
                        .w_full()
                        .h(0.)
                        .grow(1.)
                        .min_h(0.)
                        .scroll(ScrollSpec::default())
                        .fill(c(0xffffff))
                        .child(doc.scrollable(zoom as f32 / 100.)),
                ),
            ),
    )
}
