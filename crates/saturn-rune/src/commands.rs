//! Stable public action IDs. The last column also accepts old ui.rn names.
//! Used for config validation, command search, help, settings and execution.
use serde::Serialize;

#[derive(Clone, Copy, Debug, Serialize)]
pub struct ActionInfo {
    pub id: &'static str,
    pub group: &'static str,
    pub label: &'static str,
    pub keys: &'static str,
    pub target: &'static str,
}

macro_rules! actions {
    ($(($id:literal, $group:literal, $label:literal, $keys:literal, $target:literal)),* $(,)?) => {
        pub const ACTIONS: &[ActionInfo] = &[$(ActionInfo {id:$id, group:$group, label:$label, keys:$keys, target:$target}),*];
    }
}

#[rustfmt::skip]
actions! {
    ("nav.normal", "Navigation", "Leave input and navigate", "F6", "nav.normal"),
    ("nav.help", "Navigation", "Keyboard guide", "", "nav.help"),
    ("nav.controls", "Navigation", "Find a control in this view", "Ctrl+Shift+H", "nav.controls"),
    ("nav.next", "Navigation", "Next item", "", "nav.next"),
    ("nav.previous", "Navigation", "Previous item", "", "nav.previous"),
    ("nav.left", "Navigation", "Previous column", "", "nav.left"),
    ("nav.right", "Navigation", "Next column", "", "nav.right"),
    ("nav.first", "Navigation", "First item", "", "nav.first"),
    ("nav.last", "Navigation", "Last item", "", "nav.last"),
    ("nav.insert", "Navigation", "Edit or resume input", "", "nav.insert"),
    ("nav.open", "Navigation", "Open highlighted item", "", "nav.open"),
    ("nav.visual", "Navigation", "Select a range", "", "nav.visual"),
    ("nav.copy", "Navigation", "Copy selection", "", "nav.copy"),
    ("nav.search", "Navigation", "Search this view", "", "nav.search"),
    ("find.all", "Navigation", "Find anything", "Ctrl+Shift+K", "find.all"),
    ("find.projects", "Navigation", "Find a project", "", "find.projects"),
    ("find.threads", "Navigation", "Find a thread", "", "find.threads"),
    ("find.tasks", "Navigation", "Find a task", "", "find.tasks"),
    ("find.docs", "Navigation", "Find a document", "", "find.docs"),
    ("find.files", "Navigation", "Search checkout file names", "", "find.files"),
    ("doc.create", "Documents", "Create a page in the open library", "", "doc.create"),
    ("doc.edit", "Documents", "Edit the open document", "", "doc.edit"),
    ("doc.search", "Documents", "Search document titles and text", "", "doc.search"),
    ("doc.tasks", "Documents", "Return to tasks", "", "doc.tasks"),
    ("task.create", "Tasks", "Create a task", "", "task.create"),
    ("task.open", "Tasks", "Open current task", "", "task.open"),
    ("task.search", "Tasks", "Filter tasks", "", "task.search"),
    ("task.inbox", "Tasks", "Tasks needing review", "", "task.inbox"),
    ("task.work", "Tasks", "Show work items", "", "task.work"),
    ("task.list", "Tasks", "Toggle list and board", "", "task.list"),
    ("task.refresh", "Tasks", "Refresh tasks", "", "task.refresh"),
    ("task.priority", "Tasks", "Filter by priority", "", "task.priority"),
    ("task.sort", "Tasks", "Change task sorting", "", "task.sort"),
    ("task.columns", "Tasks", "Toggle all columns", "", "task.columns"),
    ("task.pin", "Tasks", "Toggle task pins", "", "task.pin"),
    ("task.left", "Tasks", "Move task to previous column", "", "task.left"),
    ("task.right", "Tasks", "Move task to next column", "", "task.right"),
    ("task.docs", "Tasks", "Open project documents", "", "task.docs"),
    ("task.subtask", "Tasks", "Add subtasks", "", "task.subtask"),
    ("task.agent", "Tasks", "Prepare a subtask for an agent", "", "task.agent"),
    ("task.thread", "Tasks", "Open linked task thread", "", "task.thread"),
    ("task.history", "Tasks", "Show task history", "", "task.history"),
    ("task.review", "Tasks", "Review subtasks", "", "task.review"),
    ("task.save", "Tasks", "Save task", "", "task.save"),
    ("thread.focus", "Threads", "Navigate the thread list", "", "thread.focus"),
    ("thread.pin", "Threads", "Pin selected threads", "", "thread.pin"),
    ("thread.unpin", "Threads", "Unpin selected threads", "", "thread.unpin"),
    ("thread.read", "Threads", "Mark selected threads read", "", "thread.read"),
    ("thread.snooze", "Threads", "Snooze selected threads", "", "thread.snooze"),
    ("chat.quote", "Threads", "Quote selected messages", "", "chat.quote"),
    ("chat.messages", "Threads", "Navigate conversation", "", "chat.messages"),
    ("chat.approval", "Threads", "Focus pending approval", "", "chat.approval"),
    ("palette", "General", "Command palette", "Ctrl+Shift+P", "search"),
    ("composer", "General", "New thread", "Ctrl+Shift+N", "new_thread"),
    ("keys.help", "General", "Keyboard shortcuts", "Ctrl+Shift+/", "settings:keyboard"),
    ("view.settings", "General", "Settings", "Ctrl+,", "settings"),
    ("shell.new", "Tabs", "New terminal here", "Ctrl+`", "new_shell"),
    ("tab.close", "Tabs", "Close tab (session keeps running)", "Ctrl+Shift+W", "close_tab"),
    ("tab.next", "Tabs", "Next tab", "Ctrl+Tab", "tab.next"),
    ("tab.prev", "Tabs", "Previous tab", "Ctrl+Shift+Tab", "tab.prev"),
    ("view.board", "Views", "Tasks", "Ctrl+Shift+B", "tasks"),
    ("view.bots", "Views", "Bots", "", "bots"),
    ("view.sessions", "Views", "Search threads and archives", "Ctrl+Shift+S", "threads"),
    ("view.forge", "Views", "Code review and assigned issues", "Ctrl+Shift+G", "review"),
    ("workers", "Session", "Personal workers", "", "workers"),
    ("view.services", "Views", "Docker Compose for this checkout", "Ctrl+Shift+D", "services"),
    ("view.usage", "Views", "Usage", "Ctrl+Alt+U", "usage"),
    ("view.wiki", "Views", "LLM Wiki", "", "wiki"),
    ("settle", "Session", "Settle this session", "Ctrl+Shift+E", "settle"),
    ("session.view", "Session", "Switch between chat and terminal", "Ctrl+Shift+M", "session.view"),
    ("prefix", "Session", "Session command prefix", "Ctrl+A", "prefix"),
    ("windows", "Session", "Control windows with plain keys", "Ctrl+Shift+Space", "windows"),
    ("windows.quick", "Session", "Control windows (outside terminals, with nothing selected)", "Ctrl+C", "windows.quick"),
    ("pane.shell", "Session", "Split terminal", "Ctrl+Alt+T", "terminal"),
    ("pane.mode", "Session", "Cycle pane layout", "Ctrl+Alt+L", "pane.mode"),
    ("pane.zoom", "Session", "Toggle pane zoom", "Ctrl+Alt+Enter", "zoom"),
    ("pane.hide", "Session", "Hide focused pane", "Ctrl+Alt+W", "pane.hide"),
    ("editor", "Session", "Show or hide the editor", "Ctrl+Alt+E", "editor"),
    ("inspector", "Session", "Show or hide the inspector", "Ctrl+Alt+I", "inspector"),
    ("browser", "Session", "Browser: open or close", "Ctrl+Shift+O", "browser"),
    ("artifact", "Session", "Artifact mode", "", "artifact"),
    ("browser.address", "Browser", "Focus address", "", "browser.address"),
    ("browser.back", "Browser", "Go back", "", "browser.back"),
    ("browser.forward", "Browser", "Go forward", "", "browser.forward"),
    ("browser.reload", "Browser", "Reload page", "", "browser.reload"),
    ("browser.stop", "Browser", "Stop loading", "", "browser.stop"),
    ("browser.find", "Browser", "Find on page", "", "browser.find"),
    ("browser.inspect", "Browser", "Inspect an element", "", "browser.inspect"),
    ("browser.devtools", "Browser", "Toggle developer tools", "", "browser.devtools"),
    ("browser.pick", "Browser", "Pick an element for the session", "", "browser.pick"),
    ("browser.annotate", "Browser", "Annotate the page", "", "browser.annotate"),
    ("browser.screenshot", "Browser", "Review a screenshot", "", "browser.screenshot"),
    ("browser.review", "Browser", "Review selection", "", "browser.review"),
    ("browser.cancel", "Browser", "Cancel selection", "", "browser.cancel"),
    ("browser.zoomIn", "Browser", "Zoom in", "", "browser.zoomIn"),
    ("browser.zoomOut", "Browser", "Zoom out", "", "browser.zoomOut"),
    ("browser.zoomReset", "Browser", "Actual size", "", "browser.zoomReset"),
    ("browser.permissions", "Browser", "Site permissions", "", "browser.permissions"),
    ("browser.settings", "Browser", "Browser settings", "", "browser.settings"),
    ("browser.preview", "Browser", "Preview local HTML", "", "browser.preview"),
    ("device", "Session", "Emulator: open or close", "Ctrl+Alt+D", "device"),
    ("design", "Session", "Design canvas", "", "design"),
    ("design.proposals", "Design", "Read pending proposals", "", "design.proposals"),
    ("design.history", "Design", "Browse previous revisions", "", "design.history"),
    ("design.compare", "Design", "Compare with the published design", "", "design.compare"),
    ("design.latest", "Design", "Return to the latest revision", "", "design.latest"),
    ("design.feedback", "Design", "Draft feedback for the proposal author", "", "design.feedback"),
    ("design.export", "Design", "Export Artifacts to a local HTML file", "", "design.export"),
    ("design.import", "Design", "Import a variant as an unpublished draft", "", "design.import"),
    ("design.html", "Design", "Inspect design HTML", "", "design.html"),
    ("design.css", "Design", "Inspect design CSS", "", "design.css"),
    ("design.purpose", "Design", "Inspect element purposes", "", "design.purpose"),
    ("design.publish", "Design", "Focus Save design for confirmation", "", "design.publish"),
    ("snapshots", "Session", "Snapshots: capture a window or screen", "Ctrl+Alt+S", "snapshots"),
    ("dictation", "Session", "Start or stop dictation", "Ctrl+Alt+V", "dictation"),
    ("recording.stop", "Session", "Stop recording", "Ctrl+Alt+R", "recording.stop"),
    ("recording.keep", "Session", "Stop recording and keep without sending", "", "recording.keep"),
    ("recording.mark", "Session", "Mark this moment in the recording", "", "recording.mark"),
    ("recording.draw", "Session", "Switch between drawing and interaction", "", "recording.draw"),
    ("test.first", "Session", "Run first test", "Ctrl+Shift+T", "test.first"),
    ("terminal.copy", "Terminal", "Copy selection", "Ctrl+Shift+C", "terminal.copy"),
    ("terminal.paste", "Terminal", "Paste", "Ctrl+Shift+V", "terminal.paste"),
    ("terminal.external", "Terminal", "Open checkout in external terminal", "Ctrl+Alt+X", "terminal.external"),
    ("terminal.reload", "Terminal", "Reload terminal configuration", "", "terminal.reload"),
    ("find.file", "Editor", "Find file in checkout", "Ctrl+P", "find.file"),
    ("find.grep", "Editor", "Search text in checkout", "Ctrl+Shift+F", "find.grep"),
    ("thread.jump.1", "Threads", "Jump to sidebar row 1", "Ctrl+1", "thread.jump.1"),
    ("thread.jump.2", "Threads", "Jump to sidebar row 2", "Ctrl+2", "thread.jump.2"),
    ("thread.jump.3", "Threads", "Jump to sidebar row 3", "Ctrl+3", "thread.jump.3"),
    ("thread.jump.4", "Threads", "Jump to sidebar row 4", "Ctrl+4", "thread.jump.4"),
    ("thread.jump.5", "Threads", "Jump to sidebar row 5", "Ctrl+5", "thread.jump.5"),
    ("thread.jump.6", "Threads", "Jump to sidebar row 6", "Ctrl+6", "thread.jump.6"),
    ("thread.jump.7", "Threads", "Jump to sidebar row 7", "Ctrl+7", "thread.jump.7"),
    ("thread.jump.8", "Threads", "Jump to sidebar row 8", "Ctrl+8", "thread.jump.8"),
    ("thread.jump.9", "Threads", "Jump to sidebar row 9", "Ctrl+9", "thread.jump.9"),
    ("pane.focusLeft", "Session", "Focus pane left", "Ctrl+Alt+ArrowLeft", "pane.focusLeft"),
    ("pane.moveLeft", "Session", "Move pane left", "Ctrl+Alt+Shift+ArrowLeft", "pane.moveLeft"),
    ("pane.focusRight", "Session", "Focus pane right", "Ctrl+Alt+ArrowRight", "pane.focusRight"),
    ("pane.moveRight", "Session", "Move pane right", "Ctrl+Alt+Shift+ArrowRight", "pane.moveRight"),
    ("pane.focusUp", "Session", "Focus pane up", "Ctrl+Alt+ArrowUp", "pane.focusUp"),
    ("pane.moveUp", "Session", "Move pane up", "Ctrl+Alt+Shift+ArrowUp", "pane.moveUp"),
    ("pane.focusDown", "Session", "Focus pane down", "Ctrl+Alt+ArrowDown", "pane.focusDown"),
    ("pane.moveDown", "Session", "Move pane down", "Ctrl+Alt+Shift+ArrowDown", "pane.moveDown"),
    ("reload", "General", "Reload Rune UI", "", "reload"),
    ("plugins", "General", "Plugins and themes", "", "plugins"),
    ("settings:layout", "General", "Edit Rune layout", "", "settings:layout"),
    ("config.edit", "General", "Edit Rune config", "", "config.edit"),
    ("config.reload", "General", "Reload Rune config", "", "config.reload"),
    ("config.check", "General", "Check Rune config", "", "config.check"),
    ("config.diagnostics", "General", "Rune diagnostics", "", "config.diagnostics"),
    ("config.inspect", "General", "Inspect shortcut", "", "config.inspect"),
    ("config.help", "General", "Rune API reference", "", "config.help"),
    ("layout.reset", "General", "Reset workspace layout", "", "layout.reset"),
    ("layout.inspect", "General", "Inspect active components", "", "layout.inspect"),
    ("skills", "Views", "Skills", "", "skills"),
    ("machines", "Views", "Machines", "", "machines"),
    ("hub.history", "Views", "Hub history", "", "hub.history"),
    ("updates", "Views", "Updates", "", "updates"),
    ("terminals", "Views", "Running terminals", "", "terminals"),
    ("chat", "Views", "Return to current session", "", "chat"),
    ("chat.find", "Threads", "Find in conversation", "Ctrl+F", "chat.find"),
    ("test.results", "Views", "Show test results", "", "test.results"),
    ("side_chat", "Threads", "New side chat", "", "side_chat"),
    ("rename", "Threads", "Rename thread", "", "rename"),
    ("session.changes", "Threads", "Review workspace changes", "", "session.changes"),
    ("session.stop", "Threads", "Stop thread", "", "session.stop"),
    ("session.restart", "Threads", "Restart thread", "", "session.restart"),
    ("session.archive", "Threads", "Archive thread", "", "session.archive"),
    ("add_project", "Threads", "Add project", "", "add_project"),
    ("clone_project", "Threads", "Clone repository from URL", "", "clone_project"),
    ("review.repositories", "Views", "Browse forge repositories", "", "review.repositories"),
    ("review.workspace", "Views", "Open the current pull request diff", "", "review.workspace"),
    ("new_project", "Threads", "Create project", "", "new_project"),
    ("copy_title", "Threads", "Copy thread title", "", "copy_title"),
    ("copy_branch", "Threads", "Copy current branch", "", "copy_branch"),
    ("toggle_sidebar", "Workspace", "Toggle sidebar", "", "toggle_sidebar"),
    ("focus_input", "Workspace", "Go to message input", "", "focus_input"),
    ("scroll_to_end", "Workspace", "Scroll to latest message", "", "scroll_to_end"),
    ("focus_editor", "Workspace", "Focus editor", "", "focus_editor"),
    ("focus_chat", "Workspace", "Focus conversation", "", "focus_chat"),
    ("close_editor", "Workspace", "Hide editor", "", "close_editor"),
    ("close_terminal", "Workspace", "Hide terminal", "", "close_terminal"),
    ("focus_terminal", "Workspace", "Focus terminal", "", "focus_terminal"),
    ("columns", "Workspace", "Arrange in columns", "", "columns"),
    ("rows", "Workspace", "Arrange in rows", "", "rows"),
    ("grid", "Workspace", "Arrange in a grid", "", "grid"),
    ("layout", "Workspace", "Choose pane layout", "", "layout"),
    ("tab_mode", "Workspace", "Arrange as tabs", "", "tab_mode"),
    ("open_editor", "Workspace", "Open editor", "", "open_editor"),
    ("zoom_chat", "Workspace", "Zoom conversation", "", "zoom_chat"),
    ("more", "Workspace", "More session actions", "", "more"),
    ("tabs", "Workspace", "Choose a tab", "", "tabs"),
    ("editor.split", "Editor", "Split editor", "", "editor.split"),
    ("editor.runQuery", "Editor", "Run SQL selection", "", "editor.runQuery"),
    ("editor.complete", "Editor", "Complete symbol", "", "editor.complete"),
    ("editor.references", "Editor", "Find references", "", "editor.references"),
    ("editor.rename", "Editor", "Rename symbol", "", "editor.rename"),
    ("editor.codeAction", "Editor", "Code actions", "", "editor.codeAction"),
    ("editor.mode", "Editor", "Switch input mode", "", "editor.mode"),
    ("editor.symbols", "Editor", "Go to symbol", "", "editor.symbols"),
    ("editor.commands", "Editor", "Editor commands", "", "editor.commands"),
    ("editor.connection", "Editor", "Choose database connection", "", "editor.connection"),
    ("editor.languageServer", "Editor", "Manage language server", "", "editor.languageServer"),
    ("editor.diagnostics", "Editor", "Show diagnostics", "", "editor.diagnostics"),
    ("editor.reload", "Editor", "Compare or reload file from disk", "", "editor.reload"),
}

pub fn find(id: &str) -> Option<&'static ActionInfo> {
    ACTIONS.iter().find(|c| c.id == id || c.target == id)
}

/// Window-local focus requests never run a control or look up a daemon
/// action. Restrict mappings to plain element keys, never paths or code.
pub fn focus_key(id: &str) -> Option<&str> {
    let key = id.strip_prefix("focus:")?;
    (!key.is_empty()
        && key.len() <= 160
        && key.bytes().all(|c| c.is_ascii_alphanumeric() || b"._-:".contains(&c)))
        .then_some(key)
}

pub fn canonical(id: &str) -> &str {
    find(id).map_or(id, |c| c.id)
}

pub fn target(id: &str) -> &str {
    find(id).map_or(id, |c| c.target)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn focus_targets_use_a_single_local_key() {
        assert_eq!(focus_key("focus:settings-keyboard"), Some("settings-keyboard"));
        assert_eq!(focus_key("focus:key-edit-custom:new"), Some("key-edit-custom:new"));
        for bad in ["focus:", "focus:a/b", "focus:one two", "focus:cmd()", "foo:bar", "focus:1\n"] {
            assert_eq!(focus_key(bad), None);
        }
        assert_eq!(focus_key(&format!("focus:{}", "a".repeat(161))), None);
    }

    #[test]
    fn public_ids_and_legacy_targets_round_trip() {
        for action in ACTIONS {
            assert_eq!(canonical(action.id), action.id);
            assert_eq!(canonical(action.target), action.id);
            assert_eq!(target(action.id), action.target);
        }
    }
}
