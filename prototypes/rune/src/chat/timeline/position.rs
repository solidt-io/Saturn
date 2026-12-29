//! Restore the outgoing thread's viewport, never a search query or chat
//! text. Virtual rows can move when earlier messages change height.
use super::*;

fn owner(s: &State) -> Option<&str> {
    let thread = current(s)?;
    if !thread.ready {
        return None;
    }
    thread.recovery.as_ref().map(|target| target.scoped_id())
}

fn opaque(key: &str, row: &str) -> String {
    saturn_rune::package::digest(format!("{key}\0{row}"))
}

pub(super) fn save(s: &mut State, offset: f32, virtualized: bool, tx: &mut Tx) {
    let Some(key) = owner(s).map(str::to_owned) else {
        return;
    };
    if !s.chat.away {
        s.remember_position(key, None, None);
        return;
    }
    let y = offset.max(0.);
    if !virtualized {
        s.remember_position(key, Some(y), None);
        return;
    }
    let generation = s.chat.generation;
    tx.read_anchor(VIRTUAL, move |s: &mut State, anchor, _| {
        if generation == s.chat.generation
            && s.chat.away
            && owner(s) == Some(&key)
            && let Some((id, top)) = anchor
        {
            let tag = opaque(&key, &id);
            s.remember_position(key, Some(y), Some((tag, top)));
        }
    });
}

pub(crate) fn restore(s: &State, tx: &mut Tx) {
    if let Some(key) = owner(s)
        && let Some(position) = s.reading_position(key)
        && let Some(thread) = current(s)
    {
        if let Some((tag, top)) = &position.anchor {
            let row = rows(s, thread)
                .iter()
                .map(|entry| row_key(entry, thread))
                .find(|id| opaque(key, id) == *tag);
            if let Some(id) = row {
                tx.release_stick_bottom(LOG);
                tx.scroll_key_to(id, *top);
                return;
            }
        } else {
            tx.release_stick_bottom(LOG);
            tx.scroll_to_instant(LOG, 0., position.offset);
            return;
        }
    }
    // A deleted anchor must not send us to an unrelated position in a
    // replaced history.
    scroll_to_end(tx);
}
