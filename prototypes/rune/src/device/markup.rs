use super::*;
pub(super) use crate::markup::{COLORS, Markup, Tool, decode};
use image::ImageFormat;
use rune_ui::Drag;
use saturn_base::{images::encode_b64, protocol::SessionView};
use std::time::{SystemTime, UNIX_EPOCH};

pub(super) fn draw(s: &mut State, d: &mut Drag, _tx: &mut Tx) {
    if !s.device.busy.contains("snapshots.write")
        && let Some(mark) = &mut s.device.mark
    {
        mark.stroke(d, 4.);
    }
}

pub(super) fn undo(s: &mut State) {
    if let Some(mark) = &mut s.device.mark {
        mark.undo();
    }
}

pub(super) fn toggle(s: &mut State, tx: &mut Tx) {
    if s.device.busy.contains("snapshots.write") {
        return;
    }
    if s.device.mark.take().is_none() {
        request(
            s,
            "device.shot",
            json!({"serial":s.device.serial}),
            tx,
            |s, v, tx| {
                s.device.mark = Some(Markup::new(decode(&v, ImageFormat::Png)?));
                tx.focus("device-note", false);
                Ok(())
            },
        );
    } else {
        tx.wake_at(tx.clock());
    }
}

pub(super) fn send(s: &mut State, tx: &mut Tx) {
    if s.device.busy.contains("snapshots.write") {
        return;
    }
    let Some(session) = s.active().filter(|a| a.view == SessionView::Chat) else {
        s.device.error = Some("Open a chat session to attach the screenshot.".into());
        return;
    };
    let (Some(mark), Some(emu)) = (&s.device.mark, s.device.current()) else {
        return;
    };
    let png = match mark.png() {
        Ok(data) => data,
        Err(e) => {
            s.device.error = Some(e);
            return;
        }
    };
    let caption = format!("Screenshot of {} (`{}`)", emu.title, emu.serial);
    let note = mark.note.text.trim();
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    Upload {
        session: session.id.clone(),
        name: format!("emulator-{stamp}.png"),
        png,
        caption: if note.is_empty() {
            caption
        } else {
            format!("{note}\n\n{caption}")
        },
    }
    .write(s, 0, tx);
}

struct Upload {
    session: String,
    name: String,
    png: Vec<u8>,
    caption: String,
}

impl Upload {
    fn write(self, s: &mut State, offset: usize, tx: &mut Tx) {
        let end = (offset + (3 << 20)).min(self.png.len());
        let eof = end == self.png.len();
        let params = json!({"session":self.session,"name":self.name,"data":encode_b64(&self.png[offset..end]),"offset":offset,"eof":eof});
        request(s, "snapshots.write", params, tx, move |s, v, tx| {
            if !eof {
                self.write(s, end, tx);
            } else if s.active.as_ref() == Some(&self.session) {
                let path = v["path"].as_str().ok_or("Snapshot saved without a path")?;
                if self.png.len() <= saturn_base::images::MAX_IMAGE_BYTES {
                    crate::chat::attach_png(s, self.name, self.png);
                }
                crate::chat::insert(s, &format!("{}\n\n`{path}`", self.caption), tx);
                s.device.mark = None;
                tx.wake_at(tx.clock());
            }
            Ok(())
        });
    }
}
