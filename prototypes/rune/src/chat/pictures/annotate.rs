//! Edits stay local until the user applies them to this attachment.
use super::*;
use crate::markup::{
    Tool,
    annotation::{Board, Ink},
};
use attachments::{Attachment, Draft};
use image::RgbaImage;
use rune_ui::{Drag, Key, KeyEvent, Mods};
use saturn_base::images::MAX_IMAGE_BYTES;
use std::path::Path;

mod controls;

pub(in crate::chat) struct Annotation {
    target: Draft,
    index: usize,
    original: Attachment,
    loading: Option<Job<RgbaImage>>,
    board: Option<Board>,
    saving: Option<Job<Vec<u8>>>,
    error: Option<String>,
    color: TextEdit,
}

pub(in crate::chat) fn open(s: &mut State, target: Draft, index: usize, tx: &mut Tx) {
    if visible(s) {
        return;
    }
    let Some(item) = target
        .edit(s)
        .and_then(|items| items.get(index))
        .filter(|item| item.is_image())
        .cloned()
    else {
        return;
    };
    let source = item.clone();
    let sample = s.sample;
    let job = Job::spawn(s.chat.pictures.wake.clone(), move || match source {
        Attachment::File(_) if sample => Err("File previews need a connected workspace.".into()),
        Attachment::File(path) => codec::canvas(&codec::read(&path)?),
        Attachment::Saved {file, ..} => codec::canvas(&codec::read(&file)?),
        Attachment::Png { bytes, .. } => codec::canvas(&bytes),
    });
    let job = match job {
        Ok(job) => job,
        Err(message) => return target.error(s, message),
    };
    let mut color = TextEdit::new("#ef4444");
    color.set_max_len(Some(7));
    s.chat.pictures.annotation = Some(Annotation {
        original: item,
        index,
        target,
        loading: Some(job),
        board: None,
        saving: None,
        error: None,
        color,
    });
    tx.focus_when_shown("image-annotation", false);
    tx.request_poll();
}

fn close(s: &mut State, tx: &mut Tx) {
    if let Some(editor) = s.chat.pictures.annotation.take() {
        tx.focus_when_shown(editor.target.input(), false);
    }
    if let Some((target, _)) = s.chat.pictures.compose_zoom.take() {
        tx.focus_when_shown(target.input(), false);
    }
}

fn save(s: &mut State, tx: &mut Tx) {
    let pictures = &mut s.chat.pictures;
    let Some(editor) = pictures.annotation.as_mut().filter(|e| e.saving.is_none()) else {
        return;
    };
    let Some(board) = editor.board.as_ref().filter(|b| b.dirty()) else {
        return;
    };
    editor.error = None;
    match Job::spawn(pictures.wake.clone(), board.encode()) {
        Ok(job) => {
            editor.saving = Some(job);
            tx.request_poll();
        }
        Err(message) => editor.error = Some(message),
    }
}

fn replace(s: &mut State, editor: &Annotation, bytes: Vec<u8>) -> Result<(), String> {
    if bytes.len() > MAX_IMAGE_BYTES {
        return Err("The annotated PNG exceeds 5 MiB. Your original is unchanged.".into());
    }
    let item = editor
        .target
        .edit(s)
        .and_then(|items| items.get_mut(editor.index))
        .filter(|item| item.same(&editor.original))
        .ok_or("The attachment is no longer available.")?;
    let name = Path::new(&item.name())
        .with_extension("png")
        .to_string_lossy()
        .into_owned();
    *item = Attachment::Png {
        name,
        bytes: bytes.into(),
    };
    Ok(())
}

pub(in crate::chat) fn tick(s: &mut State, tx: &mut Tx) -> bool {
    if let Some((target, _)) = &s.chat.pictures.compose_zoom
        && target.items(s).is_none()
    {
        s.chat.pictures.compose_zoom = None;
        return true;
    }
    let Some(editor) = s.chat.pictures.annotation.as_ref() else {
        return false;
    };
    if editor.target.items(s).is_none() {
        s.chat.pictures.annotation = None;
        return true;
    }
    let editor = s.chat.pictures.annotation.as_mut().unwrap();
    if let Some(result) = editor.loading.as_ref().and_then(Job::take) {
        editor.loading = None;
        match result {
            Ok(image) => {
                let mut board = Board::new(image);
                board.mark.note.set_max_len(Some(250));
                editor.board = Some(board);
                tx.focus_when_shown("image-canvas", false);
            }
            Err(error) => editor.error = Some(error),
        }
        return true;
    }
    if let Some(result) = editor.saving.as_ref().and_then(Job::take) {
        let mut editor = s.chat.pictures.annotation.take().unwrap();
        editor.saving = None;
        match result.and_then(|bytes| replace(s, &editor, bytes)) {
            Ok(()) => tx.focus_when_shown(editor.target.input(), false),
            Err(error) => {
                editor.error = Some(error);
                s.chat.pictures.annotation = Some(editor);
            }
        }
        return true;
    }
    false
}

fn board(s: &mut State) -> Option<&mut Board> {
    s.chat
        .pictures
        .annotation
        .as_mut()
        .filter(|e| e.saving.is_none())?
        .board
        .as_mut()
}

fn key(s: &mut State, event: &KeyEvent, tx: &mut Tx) -> bool {
    if event.key == Key::Escape {
        close(s, tx);
        return true;
    }
    if matches!(tx.focused(), Some("image-label" | "image-hex")) {
        return false;
    }
    if event.is_command('z') {
        if let Some(board) = board(s) {
            board.step(event.mods.shift);
        }
        return true;
    }
    if event.mods == Mods::NONE
        && let Key::Text(letter) = &event.key
        && let Some((_, ink, _)) = controls::TOOLS.iter().find(|(title, _, _)| {
            title
                .get(..1)
                .is_some_and(|first| first.eq_ignore_ascii_case(letter))
        })
    {
        controls::select(s, *ink, tx);
        return true;
    }
    false
}

fn drag(s: &mut State, d: &mut Drag, tx: &mut Tx) {
    if let Some(editor) = s
        .chat
        .pictures
        .annotation
        .as_mut()
        .filter(|e| e.saving.is_none())
        && let Some(board) = editor.board.as_mut()
    {
        tx.focus("image-canvas", false);
        editor.error = board.drag(d).err();
    }
}

pub(crate) fn visible(s: &State) -> bool {
    let p = &s.chat.pictures;
    p.annotation.is_some() || p.zoom.is_some() || p.compose_zoom.is_some()
}

pub(crate) fn modal(s: &State, cx: &Cx<State>) -> Option<El> {
    if let Some((_, zoom)) = &s.chat.pictures.compose_zoom {
        return Some(lightbox(zoom).modal_tx(true, close));
    }
    let editor = s.chat.pictures.annotation.as_ref()?;
    let t = &s.theme;
    let (w, h) = cx.window_size();
    let panel_width = (w - 32.).clamp(240., 1192.);
    let mut head = row()
        .w_full()
        .gap(10.)
        .center_y()
        .child(icon("pencil", 18., t.accent))
        .child(label("Annotate image", 17., 600., t.text))
        .child(
            label(editor.original.name(), 12., 400., t.muted)
                .min_w(0.)
                .grow(1.)
                .truncate(),
        );
    if let Some(board) = &editor.board {
        let [w, h] = board.mark.dimensions();
        head = head.child(mono(format!("{w} × {h}"), 12., t.muted));
    }
    let mut panel = col()
        .key("image-annotation")
        .role("dialog")
        .label("Annotate image")
        .modal_tx(true, close)
        .focusable(true)
        .on_key_preview(key)
        .w(panel_width)
        .max_h((h - 24.).max(200.))
        .scroll(ScrollSpec::default())
        .gap(12.)
        .padding(16.)
        .radius(14.)
        .fill(c(t.elevated))
        .border(1., c(t.border))
        .child(head);
    if let Some(board) = &editor.board {
        let [pw, ph] = board.mark.dimensions();
        let scale = ((panel_width - 44.) / pw as f32)
            .min((h - 264.).max(120.) / ph as f32)
            .min(3.);
        let image = el()
            .key("image-canvas")
            .label("Draw on the attachment")
            .focusable(true)
            .size(pw as f32 * scale, ph as f32 * scale)
            .pixels(&board.mark.pixels)
            .on_drag(drag);
        let body = col()
            .w_full()
            .gap(10.)
            .child(controls::tools(t, editor, board))
            .child(
                row()
                    .w_full()
                    .min_h(96.)
                    .center()
                    .radius(9.)
                    .fill(c(t.background))
                    .child(image),
            );
        panel = panel.child(if editor.saving.is_some() {
            body.inert()
        } else {
            body
        });
    } else if editor.loading.is_some() {
        panel = panel.child(label("Opening picture…", 13., 400., t.muted));
    }
    if let Some(error) = &editor.error {
        panel = panel.child(
            label(error, 13., 500., t.error)
                .key("image-error")
                .role("alert")
                .label(error)
                .wrap(),
        );
    }
    let enabled = editor.board.as_ref().is_some_and(Board::dirty) && editor.saving.is_none();
    let apply = button("image-apply", "Apply to attachment", t)
        .h(32.)
        .px(14.)
        .fill(c(if enabled { t.space } else { t.button }))
        .child(label(
            if editor.saving.is_some() {
                "Saving…"
            } else {
                "Apply to attachment"
            },
            13.,
            600.,
            if enabled { 0xffffff } else { t.dim },
        ));
    let footer = row()
        .w_full()
        .gap(8.)
        .center_y()
        .child(spring())
        .child(
            button("image-cancel", "Cancel", t)
                .h(32.)
                .px(14.)
                .fill(c(t.button))
                .child(label("Cancel", 13., 500., t.text))
                .on_press(close),
        )
        .child(if enabled {
            apply.on_press(save)
        } else {
            apply.inert()
        });
    Some(
        col()
            .pin(Some(0.), Some(0.), Some(0.), Some(0.))
            .center()
            .fill(c(0x000000).alpha(0.58))
            .child(panel.child(footer)),
    )
}
