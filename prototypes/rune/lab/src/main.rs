#![forbid(unsafe_code)]
mod script;
mod view;

use rune_ui::{AppSpec, TextEdit, Tx};
use script::Script;
use std::path::PathBuf;

// Keep recovery independent of the editable files, even across a rebuild.
const DEFAULT_UI: &str = r#"pub fn layout(right) {
    ([ui::sidebar(258), ui::chat()], 0xFFA979, ui::button("Reset", "reset"))
}"#;
const DEFAULT_REPLIES: &str = r#"pub fn reply(input) { "Check the scripts on disk." }"#;

struct Chat {
    title: String,
    messages: Vec<(bool, String)>,
    draft: TextEdit,
    pending: String,
}

impl Chat {
    fn new(title: &str) -> Self {
        Self {
            title: title.into(),
            messages: Vec::new(),
            draft: TextEdit::new(""),
            pending: String::new(),
        }
    }
}

struct State {
    chats: Vec<Chat>,
    current: usize,
    script: Script,
    panels: script::Panels,
    swapped: bool,
    dir: PathBuf,
    disk: (String, String),
    editor: TextEdit,
    active_source: String,
    error: Option<String>,
    next_check: f64,
    next_char: f64,
}

fn editor(s: &str) -> TextEdit {
    TextEdit::new(s.trim_end()).with_return_inserts_newline(true)
}

impl State {
    fn new() -> Self {
        let dir = std::env::var_os("SATURN_RUNE_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("lab"));
        Self::from_dir(dir)
    }

    fn from_dir(dir: PathBuf) -> Self {
        let mut state = Self {
            chats: vec![
                Chat::new("Live layout"),
                Chat::new("Color palette"),
                Chat::new("Sidebar width"),
            ],
            current: 0,
            swapped: false,
            dir,
            panels: script::Panels::default(),
            script: Script::load(DEFAULT_UI, DEFAULT_REPLIES).expect("bundled Rune example"),
            editor: editor(DEFAULT_UI),
            active_source: DEFAULT_UI.trim_end().into(),
            disk: (DEFAULT_UI.into(), DEFAULT_REPLIES.into()),
            error: None,
            next_check: 0.0,
            next_char: 0.0,
        };
        state.reload();
        state.panels.refresh(&state.dir.join("panels"));
        state
    }

    fn apply(&mut self) {
        match Script::load(&self.editor.text, &self.disk.1) {
            Ok(script) => {
                self.script = script;
                self.active_source.clone_from(&self.editor.text);
                self.error = None;
            }
            Err(error) => {
                eprintln!("{error:#}");
                self.error = Some(error.to_string());
            }
        }
    }

    fn reset(&mut self) {
        self.editor = editor(&self.disk.0);
        self.apply();
    }

    fn reload(&mut self) -> bool {
        let read = |file| std::fs::read_to_string(self.dir.join(file));
        let (Ok(ui), Ok(replies)) = (read("ui.rn"), read("replies.rn")) else {
            let msg = format!("Cannot read ui.rn or replies.rn in {}", self.dir.display());
            if self.error.as_ref() == Some(&msg) {
                return false;
            }
            self.disk.0.clear();
            self.error = Some(msg);
            return true;
        };
        if self.disk.0 == ui && self.disk.1 == replies {
            return false;
        }
        let changed = self.disk.0 != ui;
        self.disk = (ui, replies);
        if changed {
            self.reset();
        } else {
            self.apply();
        }
        true
    }

    fn dispatch(&mut self, action: script::Action) {
        use script::Action;
        match action {
            Action::Swap => self.swapped = !self.swapped,
            Action::Reset => self.reset(),
            Action::New => {
                self.current = self.chats.len();
                self.chats
                    .push(Chat::new(&format!("Chat {}", self.current + 1)));
            }
        }
    }

    fn send(&mut self, tx: &mut Tx) {
        let chat = &mut self.chats[self.current];
        let input = chat.draft.text.trim();
        if input.is_empty() || !chat.pending.is_empty() {
            return;
        }
        match self.script.reply(input) {
            Ok(reply) => {
                chat.pending = reply;
                chat.messages.push((true, input.to_owned()));
                chat.messages.push((false, String::new()));
                chat.draft.clear();
                tx.scroll_to_bottom("history");
                tx.request_poll();
            }
            Err(e) => self.error = Some(e.to_string()),
        }
    }

    fn poll(&mut self, now: f64, tx: &mut Tx) -> bool {
        let mut dirty = false;
        if now >= self.next_check {
            dirty |= self.reload();
            dirty |= self.panels.refresh(&self.dir.join("panels"));
            self.next_check = now + 0.4;
            tx.wake_at(self.next_check);
        }
        if now >= self.next_char && self.chats.iter().any(|c| !c.pending.is_empty()) {
            for chat in &mut self.chats {
                if chat.pending.is_empty() {
                    continue;
                }
                let end = chat
                    .pending
                    .char_indices()
                    .nth(3)
                    .map_or(chat.pending.len(), |(n, _)| n);
                chat.messages
                    .last_mut()
                    .unwrap()
                    .1
                    .extend(chat.pending.drain(..end));
            }
            dirty = true;
            self.next_char = now + 0.035;
            tx.wake_at(self.next_char);
        }
        dirty
    }
}

fn main() {
    rune_ui::run(AppSpec {
        min_size: Some((860., 570.)),
        poll: Some(State::poll),
        scenes: &[("swapped", |s| s.swapped = true)],
        ..AppSpec::new("Saturn · Rune lab", (1090., 760.), State::new, view::render)
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use rune_ui::{Env, Runtime};

    const SOURCE: &str = include_str!("../ui.rn");
    const REPLIES: &str = include_str!("../replies.rn");

    fn window() -> (tempfile::TempDir, Runtime<State>) {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("ui.rn"), SOURCE).unwrap();
        std::fs::write(dir.path().join("replies.rn"), REPLIES).unwrap();
        let state = State::from_dir(dir.path().into());
        assert!(state.error.is_none());
        let mut rt = Runtime::new(
            state,
            view::render,
            (1090., 760.),
            Env {
                system_dark: true,
                scale: 1.,
            },
        );
        rt.poll = Some(State::poll);
        rt.frame(0.);
        (dir, rt)
    }

    fn click(rt: &mut Runtime<State>, id: &str) {
        let (x, y) = rt.find(id).unwrap();
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.02);
    }

    #[test]
    fn layout_is_driven_by_rune_and_keeps_drafts() {
        let (_dir, mut rt) = window();
        click(&mut rt, "draft-0");
        rt.paste("ikke sendt");
        rt.frame(0.02);
        assert!(rt.find("sidebar").unwrap().0 < rt.find("chat").unwrap().0);
        click(&mut rt, "swap");
        // Wait for the native spring to settle before checking geometry.
        for _ in 0..45 {
            rt.frame(1.0 / 60.0);
        }
        assert!(rt.find("sidebar").unwrap().0 > rt.find("chat").unwrap().0);
        click(&mut rt, "new");
        assert_eq!(rt.state.current, 3);
        click(&mut rt, "chat-0");
        assert_eq!(rt.state.chats[rt.state.current].draft.text, "ikke sendt");
    }

    #[test]
    fn invalid_edits_do_not_replace_the_active_layout() {
        let (_dir, mut rt) = window();
        let changed = SOURCE.replace("258", "310");
        rt.state.editor = editor(&changed);
        click(&mut rt, "apply");
        assert_eq!(rt.state.script.layouts[0].width, 310.);
        for bad in [
            "pub fn".into(),
            "pub fn layout(x) { loop {} }".into(),
            SOURCE.replace("258", "999"),
            SOURCE.replace("\"swap\"", "\"unknown\""),
        ] {
            rt.state.editor = editor(&bad);
            click(&mut rt, "apply");
            assert!(rt.state.error.is_some());
            assert_eq!(rt.state.script.layouts[0].width, 310.);
        }
        click(&mut rt, "reset");
        assert!(rt.state.error.is_none());
        assert_eq!(rt.state.script.layouts[0].width, 258.);
    }

    #[test]
    fn file_reload_during_stream_does_not_restart_the_reply() {
        let (dir, mut rt) = window();
        click(&mut rt, "draft-0");
        rt.paste("farve");
        rt.frame(0.02);
        click(&mut rt, "send");
        assert!(!rt.state.chats[0].pending.is_empty());
        std::fs::write(dir.path().join("ui.rn"), SOURCE.replace("258", "310")).unwrap();
        std::fs::write(
            dir.path().join("replies.rn"),
            "pub fn reply(input) { \"Hej\" }",
        )
        .unwrap();
        for _ in 0..75 {
            rt.frame(0.05);
        }
        assert_eq!(rt.state.script.layouts[0].width, 310.);
        assert_eq!(rt.state.script.reply("farve").unwrap(), "Hej");
        let chat = &rt.state.chats[0];
        assert!(chat.pending.is_empty());
        assert_eq!(chat.messages.len(), 2);
        assert!(chat.messages[1].1.contains("0x84D7C2"));
    }

    #[test]
    fn dropping_in_a_new_script_mounts_a_working_native_control() {
        let (dir, mut rt) = window();
        let panels = dir.path().join("panels");
        std::fs::create_dir(&panels).unwrap();
        let path = panels.join("quick.rn");
        let advance = |rt: &mut Runtime<State>| {
            for _ in 0..45 {
                rt.frame(1. / 60.);
            }
        };
        assert!(rt.find("quick.rn-2").is_none());
        std::fs::write(&path, include_str!("../panels/quick.rn")).unwrap();
        advance(&mut rt);
        assert!(rt.state.panels.error.is_none());
        click(&mut rt, "quick.rn-2");
        assert!(rt.state.chats[0].draft.text.contains("color"));
        std::fs::write(&path, "pub fn panel(").unwrap();
        advance(&mut rt);
        assert!(rt.state.panels.error.is_some());
        assert!(rt.find("quick.rn-2").is_some());
        std::fs::remove_file(&path).unwrap();
        std::fs::write(
            panels.join("tools.rn"),
            include_str!("../examples/tools.rn"),
        )
        .unwrap();
        advance(&mut rt);
        assert!(rt.state.panels.error.is_none());
        assert!(rt.find("quick.rn-2").is_none());
        click(&mut rt, "tools.rn-1");
        assert!(rt.state.swapped);
        assert!(rt.state.chats[0].draft.text.contains("color"));
    }
}
