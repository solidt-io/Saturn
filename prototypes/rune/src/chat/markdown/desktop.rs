//! Native-only adapters. No equivalent capabilities are linked into Spaces.
use super::markdown::{self, Interaction, Runner, confirm, link_menu};
use super::*;
use rune_kit_core::markdown::{Markdown, TextLink};
use saturn_base::protocol::Session;
use std::rc::Rc;

#[path = "links.rs"]
mod targets;

pub(super) fn interaction(s: &State) -> &Interaction {
    &s.chat.markdown
}
pub(super) fn interaction_mut(s: &mut State) -> &mut Interaction {
    &mut s.chat.markdown
}
pub(super) fn scope(s: &State, key: &str) -> String {
    format!("{}:{key}", s.chat.generation)
}

#[derive(Clone, Debug)]
struct Origin {
    id: String,
    machine: String,
    generation: u64,
    cwd: String,
    created: i64,
}

impl Origin {
    fn new(s: &State) -> Option<Self> {
        let row = s.active()?;
        Some(Self {
            id: row.id.clone(),
            machine: s.machine(&row.id).into(),
            generation: s.chat.generation,
            cwd: row.cwd.clone(),
            created: row.created_at,
        })
    }
    fn valid(&self, s: &State) -> bool {
        s.chat.generation == self.generation
            && s.machine(&self.id) == self.machine
            && s.active().is_some_and(|row| {
                row.id == self.id && row.created_at == self.created && row.cwd == self.cwd
            })
    }
}

/// A read tool may refer only to a document in its original checkout.
pub(super) struct Source {
    pub(super) path: String,
    origin: Origin,
}

impl Source {
    pub(super) fn from_item(s:&State,summary:&str)->Option<Self>{
        let origin=Origin::new(s)?;
        let path=targets::read_path(summary,&origin.cwd)?;
        Some(Self {path, origin})
    }
    pub(super) fn open(&self,s:&mut State,line:usize,tx:&mut Tx){
        if self.origin.valid(s) {
            crate::editor::open_location(s,self.path.clone(),line,1,tx);
        }
    }
}

/// A Run action belongs to one settled assistant message, including the
/// complete original Markdown, on one machine and checkout.
#[derive(Clone)]
struct Proposal {
    origin: Origin,
    item: String,
    body: Rc<str>,
}

impl Proposal {
    fn valid(&self, s: &State) -> bool {
        !s.sample && self.origin.valid(s)
            && s.active().is_some_and(|row|row.view==SessionView::Chat && !row.archived && row.access!=Access::Readonly)
            && current(s).is_some_and(|thread|thread.ready && !thread.busy && !thread.sending
                && thread.machine==self.origin.machine && thread.items.iter().any(|entry|
                    matches!(entry,Item::Assistant{id,text} if *id==self.item && text.as_str()==self.body.as_ref())))
    }

    fn launch(&self, s: &mut State, command: &str, tx: &mut Tx) {
        if s.chat.shell_starting || !self.valid(s) {
            s.notice = Some("The original command is no longer available.".into());
            return;
        }
        let target = self.clone();
        let data = format!("{command}\r");
        let known = s
            .sessions
            .iter()
            .map(|row| row.id.clone())
            .collect::<HashSet<_>>();
        s.chat.shell_starting = true;
        s.request(
            &self.origin.machine,
            "sessions.shellHere",
            json!({"id":self.origin.id}),
            move |s, result, tx| {
                s.chat.shell_starting = false;
                let shell = match result
                    .and_then(|v| serde_json::from_value::<Session>(v).map_err(|e| e.to_string()))
                {
                    Ok(shell) => shell,
                    Err(problem) => {
                        s.error = Some(problem);
                        return;
                    }
                };
                if !target.valid(s)
                    || shell.view != SessionView::Terminal
                    || shell.archived
                    || shell.access == Access::Readonly
                    || shell.cwd != target.origin.cwd
                    || known.contains(&shell.id)
                    || !s
                        .active()
                        .is_some_and(|row| row.project_id == shell.project_id)
                {
                    s.error =
                        Some("The conversation or checkout changed. No command was sent.".into());
                    return;
                }
                let id = shell.id.clone();
                let machine = &target.origin.machine;
                s.put_session(machine, shell);
                if s.machine(&id) != machine {
                    s.error = Some("Unexpected terminal owner.".into());
                    return;
                }
                s.attach_shell(&id, tx);
                s.request(
                    machine,
                    "pty.input",
                    json!({"id":id,"data":data}),
                    |s, result, _| {
                        if let Err(problem) = result {
                            s.error = Some(problem);
                        }
                    },
                );
                tx.request_poll();
            },
        );
        tx.request_poll();
    }
}

pub(super) fn runner(s: &State, key: &str, value: &str) -> Option<Runner> {
    if s.sample || s.chat.shell_starting {
        return None;
    }
    let proposal = Proposal {
        origin: Origin::new(s)?,
        item: key.into(),
        body: Rc::from(value),
    };
    if !proposal.valid(s) {
        return None;
    }
    Some(Rc::new(move |s, command, tx| {
        if !proposal.valid(s) {
            return;
        }
        let cmd = command.to_string();
        let action = proposal.clone();
        confirm(
            s,
            &action.origin.cwd.clone(),
            command,
            move |s, tx| action.launch(s, &cmd, tx),
            tx,
        );
    }))
}

pub(super) fn reveal(s: &State, key: &str) -> bool {
    conversation::reveals(s, key)
}

pub(super) fn customize(
    s: &State,
    mut doc: Markdown,
    key: &str,
    _content: &str,
    reply: bool,
) -> Markdown {
    let t = s.theme.clone();
    if reply && _content.contains("![") {
        let files = pictures::file(s, key);
        doc = doc.image_fallback(move |src, alt| {
            markdown::image_fallback(&t, src, alt).or_else(|| files(src, alt))
        });
    } else {
        doc = doc.image_fallback(move |src, alt| markdown::image_fallback(&t, src, alt));
    }
    targets::configure(s, conversation::decorate(s, doc, key), key, reply, _content)
}
