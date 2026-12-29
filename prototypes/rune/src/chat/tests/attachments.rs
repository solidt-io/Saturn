use super::*;
use rune_ui::{ClipboardContent, ClipboardImage};
use std::io::Write;

#[test]
fn rich_paste_stages_only_the_image_and_plain_text_stays_editable() {
    let mut rt = window();
    click(&mut rt, INPUT);
    let initial = rt.state.sequence;
    rt.paste("hello");
    rt.frame(0.02);
    let image = ClipboardImage::from_png(png()).unwrap();
    rt.paste_content(ClipboardContent::new("an image fallback").with_image(image));
    rt.frame(0.02);
    let thread = current(&rt.state).unwrap();
    assert_eq!(thread.draft.text, "hello");
    assert_eq!(thread.attachments.len(), 1);
    assert_eq!(thread.attachments[0].name(), "Pasted image.png");
    assert!(thread.queue.is_empty());
    assert_eq!(rt.state.sequence, initial);
    assert!(rt.find("chat-annotate-0").is_some());
    click(&mut rt, "chat-remove-0");
    assert!(current(&rt.state).unwrap().attachments.is_empty());
}

fn staged(s: &mut State, path: &std::path::Path) {
    s.sample = false;
    s.memory = None;
    current_mut(s).queue.push_back(Queued {
        expected:None,
        text: "send this document".into(),
        plan: false,
        attachments: vec![attachments::Attachment::File(path.into())],
    });
    attachments::submit(s, "0");
}

fn file() -> tempfile::NamedTempFile {
    let mut file = tempfile::NamedTempFile::new().unwrap();
    file.write_all(&vec![0x71; 2 * 1024 * 1024 + 1]).unwrap();
    file
}

#[test]
fn cancel_during_chunk_ignores_old_ack_after_retry() {
    let mut rt = window();
    let file = file();
    rt.update(|s, tx| {
        staged(s, file.path());
        let begin = s.pending.remove(&s.sequence).unwrap();
        begin(s, Ok(json!("old")), tx);
        let chunk = s.pending.remove(&s.sequence).unwrap();
        let before = s.sequence;
        attachments::cancel(s);
        assert_eq!(s.sequence, before + 1);
        assert!(!current(s).unwrap().sending);
        assert!(current(s).unwrap().paused);
        current_mut(s).paused = false;
        attachments::submit(s, "0");
        assert_eq!(s.sequence, before + 2);
        chunk(s, Ok(Value::Null), tx);
        assert_eq!(
            s.sequence,
            before + 2,
            "stale reply sent a duplicate chunk or cancellation"
        );
        assert!(current(s).unwrap().sending);
        let retry = s.pending.remove(&s.sequence).unwrap();
        retry(s, Ok(json!("new")), tx);
        let one = s.pending.remove(&s.sequence).unwrap();
        one(s, Ok(Value::Null), tx);
        let two = s.pending.remove(&s.sequence).unwrap();
        two(s, Ok(Value::Null), tx);
        assert_eq!(s.sequence, before + 5, "two chunks and one chat.send");
        let commit = s.pending.remove(&s.sequence).unwrap();
        attachments::cancel(s);
        assert_eq!(s.sequence, before + 5, "cannot cancel after delivery");
        commit(s, Ok(Value::Null), tx);
        assert!(current(s).unwrap().queue.is_empty());
    });
}

#[test]
fn interrupted_file_cannot_replay_or_overwrite_a_new_draft() {
    let mut rt = window();
    let file = file();
    rt.update(|s, tx| {
        staged(s, file.path());
        let begin = s.pending.remove(&s.sequence).unwrap();
        begin(s, Ok(json!("staged")), tx);
        let chunk = s.pending.remove(&s.sequence).unwrap();
        chunk(s, Err("Disconnected".into()), tx);
        let thread = current(s).unwrap();
        assert!(thread.held && !thread.sending && thread.queue.len() == 1);
        let before = s.sequence;
        flush(s, "0");
        assert_eq!(s.sequence, before);
        current_mut(s).draft.replace_text("Keep this too");
    });
    rt.frame(0.02);
    click(&mut rt, "chat-edit-queued-0");
    let thread = current(&rt.state).unwrap();
    assert_eq!(thread.draft.text, "Keep this too");
    assert_eq!(thread.queue.len(), 1);
    rt.update(|s, _| current_mut(s).draft.clear());
    click(&mut rt, "chat-edit-queued-0");
    let thread = current(&rt.state).unwrap();
    assert_eq!(thread.draft.text, "send this document");
    assert_eq!(thread.attachments.len(), 1);
    assert!(thread.queue.is_empty());
}

#[test]
fn reusing_a_session_id_cannot_deliver_the_previous_file() {
    let mut rt = window();
    let file = file();
    rt.update(|s, tx| {
        staged(s, file.path());
        let begin = s.pending.remove(&s.sequence).unwrap();
        *current_mut(s) = Thread::default();
        current_mut(s).draft.replace_text("new owner");
        let before = s.sequence;
        begin(s, Ok(json!("old")), tx);
        assert_eq!(s.sequence, before + 1, "only the stale upload is canceled");
        assert_eq!(current(s).unwrap().draft.text, "new owner");
        assert!(current(s).unwrap().warning.is_none());
    });
}
