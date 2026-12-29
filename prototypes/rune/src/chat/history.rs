//! Prompt recall follows desktop composerPromptHistory (T3 Code, MIT,
//! see LICENSE-T3). An edited recall becomes a normal multiline draft.
use super::*;
use rune_ui::{Key, KeyEvent, Mods};

pub(super) struct Position {
    id: String,
    prompt: String,
}

pub(super) fn key(s: &mut State, event: &KeyEvent, _: &mut Tx) -> bool {
    if event.mods != Mods::NONE
        || !matches!(event.key, Key::Up | Key::Down)
        || s.chat.menu.is_some()
    {
        return false;
    }
    if !current(s).is_some_and(|thread| !thread.draft.is_composing() && thread.draft.anchor==thread.draft.focus && thread.draft.focus==thread.draft.text.len()) {
        return false;
    }
    step(current_mut(s), event.key == Key::Up)
}

fn step(thread: &mut Thread, back: bool) -> bool {
    if thread
        .recalled
        .as_ref()
        .is_some_and(|pos| pos.prompt != thread.draft.text)
    {
        thread.recalled = None;
    }
    if thread.recalled.is_none() && (!back || !thread.draft.text.is_empty()) {
        return false;
    }
    let mut entries: Vec<(&str, &str)> = Vec::new();
    for item in &thread.items {
        let Item::User { id, text, .. } = item else {
            continue;
        };
        let prompt = visible_prompt(text);
        if prompt.is_empty() {
            continue;
        }
        if let Some(last) = entries.last_mut()
            && last.1 == prompt
        {
            last.0 = id;
        } else {
            entries.push((id, prompt));
        }
    }
    let at = thread.recalled.as_ref().and_then(|pos| {
        entries
            .iter()
            .position(|(id, _)| *id == pos.id)
            .or_else(|| {
                entries
                    .iter()
                    .rposition(|(_, prompt)| *prompt == pos.prompt)
            })
    });
    let next = match (at, back) {
        (Some(0), true) => return false,
        (Some(at), true) => at - 1,
        (Some(at), false) => at + 1,
        (None, true) if thread.draft.text.is_empty() && !entries.is_empty() => entries.len() - 1,
        _ => return false,
    };
    thread.recalled = entries.get(next).map(|(id, prompt)| Position {
        id: id.to_string(),
        prompt: prompt.to_string(),
    });
    thread.draft.replace_text(
        thread
            .recalled
            .as_ref()
            .map_or("", |pos| pos.prompt.as_str()),
    );
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn recall_compacts_duplicates_strips_plan_prefix_and_respects_edits() {
        let mut t = Thread::default();
        for (i, prompt) in ["Hej", "Hej", "", "Lav en plan"].iter().enumerate() {
            let text = if i == 3 {
                format!("{}{prompt}", saturn_base::protocol::PLAN_INSTRUCTION)
            } else {
                prompt.to_string()
            };
            t.items.push(Item::User {
                id: format!("p{i}"),
                text,
                images: None,
            });
        }
        assert!(step(&mut t, true));
        assert_eq!(t.draft.text, "Lav en plan");
        assert!(step(&mut t, true));
        assert_eq!(t.recalled.as_ref().unwrap().id, "p1");
        assert!(!step(&mut t, true));
        assert!(step(&mut t, false));
        assert!(step(&mut t, false));
        assert_eq!(t.draft.text, "");
        assert!(step(&mut t, true));
        t.draft.insert(" med test");
        assert!(!step(&mut t, true));
        assert!(!step(&mut t, false));
        assert_eq!(t.draft.text, "Lav en plan med test");
    }
}
