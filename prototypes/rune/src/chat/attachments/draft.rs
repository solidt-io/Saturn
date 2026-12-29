//! Thread and launch composers share paste, file selection and markup.
use super::*;
use crate::view::files;
use rune_ui::ClipboardContent;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::chat) enum Draft {
    Chat(u64),
    Compose(u64),
}

impl Draft {
    pub(in crate::chat) fn key(self) -> &'static str {
        match self {
            Self::Chat(_) => "chat",
            Self::Compose(_) => "dialog",
        }
    }
    pub(in crate::chat) fn input(self) -> &'static str {
        match self {
            Self::Chat(_) => INPUT,
            Self::Compose(_) => "dialog-input",
        }
    }

    pub(in crate::chat) fn items(self, s: &State) -> Option<&[Attachment]> {
        match self {
            Self::Chat(g) if g == s.chat.generation => Some(&current(s)?.attachments),
            Self::Compose(g) if files::generation(s) == Some(g) => Some(&files::draft(s)?.items),
            _ => None,
        }
    }

    pub(in crate::chat) fn accepts_images(self, s: &State) -> bool {
        match self {
            Self::Chat(_) => models::supports_images(s),
            Self::Compose(_) => files::images(s),
        }
    }

    pub(in crate::chat) fn edit(self, s: &mut State) -> Option<&mut Vec<Attachment>> {
        match self {
            Self::Chat(g)
                if g == s.chat.generation
                    && s.active()
                        .is_some_and(|r| r.view == SessionView::Chat && !r.archived) =>
            {
                if current(s)?.sending {
                    return None;
                }
                Some(&mut current_mut(s).attachments)
            }
            Self::Compose(g) if files::generation(s) == Some(g) && !files::busy(s) => {
                Some(&mut files::draft_mut(s)?.items)
            }
            _ => None,
        }
    }

    pub(in crate::chat) fn error(self, s: &mut State, message: String) {
        match self {
            Self::Chat(g) if g == s.chat.generation && current(s).is_some() => {
                current_mut(s).warning = Some(message)
            }
            Self::Compose(g) if files::generation(s) == Some(g) && !files::busy(s) => {
                files::error(s, message)
            }
            _ => {}
        }
    }

    fn append(self, s: &mut State, items: Vec<Attachment>, tx: &mut Tx) {
        if items.is_empty() || self.items(s).is_none() {
            return;
        }
        if items.iter().any(Attachment::is_image) && !self.accepts_images(s) {
            self.error(s, "Choose a chat model with image support first.".into());
            return;
        }
        let Some(existing) = self.edit(s) else {
            self.error(s, "Wait for the current upload to finish.".into());
            return;
        };
        if existing.len().saturating_add(items.len()) > 10 {
            self.error(s, "Attach at most ten files.".into());
            return;
        }
        if existing
            .iter()
            .chain(&items)
            .map(|a| match a {
                Attachment::Png { bytes, .. } => bytes.len(),
                Attachment::File(_) | Attachment::Saved {..} => 0,
            })
            .sum::<usize>()
            > 64 << 20
        {
            self.error(
                s,
                "This draft already has 64 MiB of clipboard images. Send fewer at once.".into(),
            );
            return;
        }
        existing.extend(items);
        match self {
            Self::Chat(_) => {
                let thread = current_mut(s);
                thread.preview = false;
                thread.reattach = false;
            }
            Self::Compose(_) => files::attached(s),
        }
        tx.focus_when_shown(self.input(), false);
    }

    pub(in crate::chat) fn stage(self, s: &mut State, paths: &[PathBuf], tx: &mut Tx) {
        if paths.len() > 10 {
            self.error(s, "Attach at most ten files.".into());
            return;
        }
        self.append(s, paths.iter().cloned().map(Attachment::File).collect(), tx);
    }

    fn paste(self, s: &mut State, content: &ClipboardContent, tx: &mut Tx) -> bool {
        if !content.files().is_empty() {
            self.stage(s, content.files(), tx);
            return true;
        }
        let Some(image) = content.image() else {
            return false;
        };
        if image.png().len() > codec::MAX_SOURCE {
            self.error(
                s,
                "The clipboard image exceeds 32 MiB. Resize it before attaching.".into(),
            );
            return true;
        }
        self.append(
            s,
            vec![Attachment::Png {
                name: "Pasted image.png".into(),
                bytes: Arc::from(image.png()),
            }],
            tx,
        );
        true
    }

    pub(in crate::chat) fn choose(self, s: &mut State, tx: &mut Tx) {
        if self.edit(s).is_none() {
            return;
        }
        tx.open_files(
            rune_ui::FileDialogOptions {
                title: "Attach files".into(),
                ..Default::default()
            },
            move |s: &mut State, result, tx| {
                if self.edit(s).is_none() {
                    return;
                }
                match result {
                    Ok(Some(files)) => self.stage(s, &files, tx),
                    Ok(None) => {}
                    Err(error) => self.error(s, error.to_string()),
                }
            },
        );
    }

    fn strip(self, s: &State) -> Option<El> {
        let t = &s.theme;
        let items = self.items(s)?;
        if items.is_empty() {
            return None;
        }
        let key = self.key();
        let mut strip = row()
            .key(format!("{key}-attachments"))
            .gap(6.)
            .w_full()
            .flex_wrap();
        for (i, file) in items.iter().enumerate() {
            let name = file.name();
            let remove = tool(
                format!("{key}-remove-{i}"),
                "x",
                &format!("Remove {name}"),
                14.,
                t,
            )
            .on_press(move |s: &mut State| {
                if let Some(items) = self.edit(s)
                    && i < items.len()
                {
                    items.remove(i);
                }
            });
            let item = if let Some(preview) = pictures::pending(s, file, i, self) {
                let mut tile = row().size(96., 72.).child(preview).child(
                    remove
                        .pin(None, Some(2.), Some(2.), None)
                        .size(20., 20.)
                        .fill(c(t.panel)),
                );
                if !name.to_ascii_lowercase().ends_with(".gif") {
                    tile = tile.child(
                        tool(
                            format!("{key}-annotate-{i}"),
                            "pencil",
                            &format!("Annotate {name}"),
                            13.,
                            t,
                        )
                        .pin(Some(2.), None, None, Some(2.))
                        .size(22., 22.)
                        .fill(c(t.panel))
                        .on_press(move |s: &mut State, tx: &mut Tx| {
                            pictures::annotate::open(s, self, i, tx)
                        }),
                    );
                }
                tile
            } else {
                row()
                    .self_start()
                    .pl(8.)
                    .radius(9.)
                    .fill(c(t.selected))
                    .center_y()
                    .child(label(name, t.small_font, 400., t.text).shrink().truncate())
                    .child(remove)
            };
            strip = strip.child(item);
        }
        Some(strip)
    }
}

pub(in crate::chat) fn chat_strip(s: &State) -> Option<El> {
    Draft::Chat(s.chat.generation).strip(s)
}

pub(in crate::chat) fn chat_paste(s: &mut State, content: &ClipboardContent, tx: &mut Tx) -> bool {
    Draft::Chat(s.chat.generation).paste(s, content, tx)
}

pub(crate) fn compose_input(s: &State, input: El) -> El {
    let Some(g) = files::generation(s) else {
        return input;
    };
    let draft = Draft::Compose(g);
    input.on_input_paste(move |s: &mut State, content, tx| draft.paste(s, content, tx))
}

pub(crate) fn compose_panel(s: &State, mut panel: El) -> El {
    let Some(g) = files::generation(s) else {
        return panel;
    };
    let draft = Draft::Compose(g);
    if let Some(strip) = draft.strip(s) {
        panel = panel.child(if files::busy(s) { strip.inert() } else { strip });
    }
    if let Some(progress) = files::draft(s)
        .and_then(|d| d.transfer.as_ref())
        .and_then(Transfer::progress)
    {
        let t = &s.theme;
        return panel.child(
            row()
                .w_full()
                .gap(10.)
                .center_y()
                .child(
                    label(&progress, 12., 500., t.muted)
                        .key("dialog-progress")
                        .role("status")
                        .label(progress),
                )
                .child(
                    button("dialog-stop-upload", "Cancel upload", t)
                        .child(label("Cancel upload", 12., 500., t.text))
                        .on_press(cancel_compose),
                ),
        );
    }
    if files::busy(s) {
        return panel;
    }
    panel.on_drop_files(move |s: &mut State, paths, tx| draft.stage(s, paths, tx))
}

pub(crate) fn compose_button(s: &State) -> El {
    let draft = Draft::Compose(files::generation(s).unwrap_or_default());
    button("dialog-attach", "Attach files", &s.theme)
        .gap(6.)
        .child(icon("image", 14., s.theme.muted))
        .child(label("Attach", 12., 500., s.theme.muted))
        .on_press(move |s: &mut State, tx: &mut Tx| draft.choose(s, tx))
}
