//! Scoped, prefix-free user mappings. A partial chord is view-local.
//! Arrow events and pasted words must never impersonate a typed sequence.
use super::*;

impl Vim {
    fn lookup(&self, sequence: &str) -> Option<&str> {
        self.registry
            .bindings
            .get(&(self.mode_name().into(), sequence.into()))
            .map(String::as_str)
    }

    fn extends(&self, prefix: &str) -> bool {
        self.registry
            .bindings
            .keys()
            .any(|(mode, keys)| mode == self.mode_name() && keys.starts_with(prefix))
    }

    pub(super) fn mapped(&mut self, key: &str) -> bool {
        if self.registry.bindings.is_empty() {
            return false;
        }
        let mut next = std::mem::take(&mut self.mapping);
        let waiting = !next.is_empty();
        if key.chars().count() == 1 {
            next.push_str(key);
            if let Some(id) = self.lookup(&next) {
                let mut intent = Intent::command(id);
                intent.count = std::mem::take(&mut self.count).max(1);
                self.intent = Some(intent);
                return true;
            }
            if self.extends(&next) {
                self.mapping = next;
                return true;
            }
        }
        // An unknown continuation cancels the chord. Never reinterpret its
        // last key, which might otherwise start a destructive operator.
        if waiting {
            self.count = 0;
            self.recorder.abort();
        }
        waiting
    }

    fn prefix(&self, leader: Option<Leader>) -> Option<&str> {
        match leader {
            Some(Leader::Root) => Some(" "),
            Some(Leader::Search) => Some(" s"),
            Some(Leader::Tools) => Some(" l"),
            Some(Leader::Chat) => Some(" a"),
            None if !self.mapping.is_empty() => Some(&self.mapping),
            _ => None,
        }
    }

    pub(super) fn continuations(&self, leader: Option<Leader>) -> Vec<(String, String)> {
        let Some(prefix) = self.prefix(leader) else {
            return vec![];
        };

        self.registry
            .bindings
            .iter()
            .filter_map(|((mode, sequence), id)| {
                if mode != self.mode_name() {
                    return None;
                }
                let suffix = sequence.strip_prefix(prefix)?;
                if suffix.is_empty() {
                    return None;
                }
                let title = self.registry.commands.get(id)?;
                Some((suffix.to_owned(), title.clone()))
            })
            .collect()
    }
}

fn feed(s: &mut State, sequence: &str, tx: &mut Tx) {
    let pane = &mut s.editor.pane;
    pane.leader = None;
    let Some(tab) = pane.current_mut() else {
        return;
    };
    for k in sequence.chars() {
        tab.normal(&k.to_string());
        if let Some(intent) = tab.vim.intent.take() {
            script::submit(s, intent);
            break;
        }
    }
    tx.request_poll();
}

pub(super) fn leader_key(s: &mut State, leader: Leader, key: &str, tx: &mut Tx) -> bool {
    if key.chars().count() != 1 {
        return false;
    }
    let Some(tab) = s.editor.pane.current() else {
        return false;
    };
    let Some(prefix) = tab.vim.prefix(Some(leader)) else {
        return false;
    };
    let candidate = format!("{prefix}{key}");
    if !tab.vim.extends(&candidate) {
        return false;
    }
    if leader == Leader::Root
        && matches!(key, "s" | "l" | "a")
        && tab.vim.lookup(&candidate).is_none()
        && s.editor
            .pane
            .choices(leader)
            .iter()
            .any(|(k, _, _)| *k == key)
    {
        return false;
    }
    feed(s, &candidate, tx);
    true
}

pub(super) fn guide(p: &Pane, leader: Option<Leader>, t: &Appearance) -> Option<El> {
    let current = p.current().map(|b| &b.vim);
    let mut extra = current
        .map(|vim| vim.continuations(leader))
        .unwrap_or_default();
    if leader == Some(Leader::Root) {
        let groups = p.choices(Leader::Root);
        extra.retain(|(suffix, _)| {
            !groups.iter().any(|(key, _, group)| {
                matches!(group, Leader::Search | Leader::Tools | Leader::Chat)
                    && suffix.starts_with(key)
                    && suffix != key
            })
        });
    }
    if leader.is_none() && extra.is_empty() {
        return None;
    }
    let mut list = col()
        .key("editor-guide")
        .pin(None, None, Some(14.), Some(35.))
        .w(if extra.is_empty() {
            220.
        } else {
            (p.width - 28.).clamp(200., 340.)
        })
        .max_h(342.)
        .scroll(ScrollSpec::default())
        .padding(8.)
        .radius(12.)
        .border(1., c(t.border))
        .fill(c(t.elevated));
    let entry = |key: &str, name: &str| {
        row()
            .label(name.to_owned())
            .role("button")
            .preserve_focus_on_press(true)
            .w_full()
            .h(28.)
            .center_y()
            .gap(10.)
            .px(8.)
            .radius(5.)
            .hover(c(t.hover))
            .child(
                mono(if key == " " { "Space" } else { key }, 12., t.accent)
                    .w(if extra.is_empty() { 42. } else { 74. }),
            )
            .child(label(name, 13., 400., t.text).w(0.).grow(1.).truncate())
    };
    if let Some(leader) = leader {
        for (key, name, action) in p.choices(leader) {
            if extra.iter().any(|(suffix, _)| suffix.starts_with(key)) {
                continue;
            }
            list = list.child(
                entry(key, name)
                    .key(name)
                    .on_press(move |s: &mut State, tx: &mut Tx| command(s, action, tx)),
            );
        }
    }
    let initial = leader
        .and_then(|group| current?.prefix(Some(group)))
        .unwrap_or_default();
    for (i, (suffix, name)) in extra.iter().enumerate() {
        let keys = format!("{initial}{suffix}");
        let generation = current.map(|vim| vim.registry.clone());
        let target = p.current().map(|b| {
            (
                b.doc.id,
                b.vim.mode_name().to_owned(),
                b.vim.mapping.clone(),
            )
        });
        list = list.child(
            entry(suffix, name)
                .key(format!("editor-mapping-{i}"))
                .on_press(move |s: &mut State, tx: &mut Tx| {
                    if let Some(tab) = s.editor.pane.current()
                        && s.editor.pane.leader == leader
                        && target.as_ref().is_some_and(|(id, mode, partial)| {
                            *id == tab.doc.id
                                && mode == tab.vim.mode_name()
                                && partial == &tab.vim.mapping
                        })
                        && generation
                            .as_ref()
                            .is_some_and(|g| Arc::ptr_eq(g, &tab.vim.registry))
                    {
                        feed(s, &keys, tx);
                    }
                }),
        );
    }
    Some(list)
}
