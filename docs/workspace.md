# Workspace, sessions and capture

Design canvas, voice, attachments, session panes, the editor, settled threads, snapshots, the embedded browser and the Android emulator.

## Design canvas

Open **Artifact** in the session toolbar to keep the design editor beside the chat. **Browser** and **Artifact** are alternative dock modes; **Design canvas** opens the same editor as a full page. The focused session selects the project and chat. The project daemon stores one versioned document shared with its agents and paired devices. Draw on the 1200 × 800 surface, edit HTML and CSS and use **Purpose** to describe elements with an HTML id. Missing ids keep their notes. Preview supports a subset of static elements and inline styling. It excludes scripts and external resources. **Save design** publishes the draft. Unsaved changes stay in this app window. Independent changes to HTML, CSS, individual purposes and new pen strokes merge into the draft on refresh. If two people change the same field differently, copy your draft before reloading.

The default **Visual** mode adds **Knap**, **Inputfelt** and **Tekst** without requiring HTML/CSS. Components can be moved, scaled, annotated and deleted. Independent edits to different component ids merge; concurrent edits to the same component require review. **Avanceret HTML/CSS** remains available for advanced editing.

Focus a purpose field on desktop or edit it on a tablet to highlight the matching element in the preview. If an id appears more than once, all matches share the same purpose. Give each element a unique id to describe separate actions. The highlight is local and is never saved to the design.

Use **Add to chat** to prepare a request for an unpublished design. Agents use `design_propose` with the current revision. Under **Proposals**, preview a submission, dismiss it, or choose **Use as draft**. Save to publish the draft and remove that proposal. Independent edits since the proposal merge into the preview. Conflicting edits require a fresh proposal. Each project keeps up to 20 proposals. Agents can still publish directly with `design_update`, so asking for a proposal is a workflow choice, not an access restriction.

Open **History** after saving to inspect up to 50 earlier revisions on the project machine. **Restore as draft** brings back HTML, CSS, purposes and pen strokes together. Review and choose **Save design** to create a new revision. History starts when you first save with an updated daemon. Agents can call `design_history` and pass a returned number to `design_read` as `revision`.

In a paired phone or tablet, select **Sketch** beside a project on the Sessions screen. Add strokes with touch or a pen and tap **Share strokes**. Use **Review** on mobile to preview agent proposals and earlier revisions, inspect their source and notes, or publish a new revision after confirmation. Choose **Agent** to share pending strokes and prepare an editable message in a project chat. Use **Purpose** to add a note by HTML id or edit an existing one. The same static preview sits under the drawing on desktop and tablet. Touches reach the pen layer. The tablet lists HTML ids under **Purpose**. The tablet refreshes the drawing and notes every few seconds. On the desktop, **Add to chat** saves the design and prepares a message to the selected chat. Review and send it. Saturn MCP tools `design_read` and `design_update` use the project's current revision. Updates preserve the drawing and any omitted fields. Hub member keys do not expose the canvas.

## Talk to the orchestrator

On the phone's home screen tap **Talk**. It opens the orchestrator bot on a machine you paired directly, usually your Hub, and starts listening. Pause to end your turn. The bot's answer is read aloud while it is written, and then it listens again, so approvals and new work can be handled without touching the phone. Tap the circle to pause, to cut in while it speaks, or to stop it while it works. A failed message is also said aloud and can be sent again. **New** starts a new thread. **Bots › Talk** does the same for any other bot.

Choose any language the phone can recognize. **On device** never sends your voice off the phone and needs the phone's offline model for that language, which **Download for offline use** requests on Android 13 or later. **Online allowed** lets the phone's speech service use the network. Answers use the phone's text-to-speech voice for the same language. The transcript is sent to the bot as a normal message.

The screen stays on while you talk. Saturn stops listening when you leave the screen, lock the phone or go about a minute or more without speaking.

## Voice dictation

In the mobile composer tap **Dictate**. Pick Danish or English for on-device recognition where available. Android requires version 13 or later for this path. Install the offline language model on your device. If local recognition fails, the app leaves the choice of server processing to you. **Server…** records up to a minute and asks where to send the audio after stopping. Choose the session machine or its Hub. Discarding the recording or leaving the recording screen cancels the draft recording. Rebuild the native app after updating the speech and audio modules.

Set **Settings › Snapshots › Speech language** to Auto, Dansk or English for server dictation and narration. On mobile, tap the language before submitting a server recording. In a Linux desktop chat choose **Dictate** or press **Ctrl+Alt+V** to start and stop. The default PulseAudio input is captured on the desktop for up to one minute. **Discard** or switching away while recording cancels capture. When using a remote session, choose between the primary daemon and the session machine before recording. Stopping sends the audio to the displayed machine and appends the transcript to your draft for review. Use a private connection or WSS for remote audio.

The desktop needs `parec`. The chosen daemon needs `ffmpeg`, `whisper-cli` and `SATURN_WHISPER_MODEL` pointing to a multilingual whisper.cpp model. The Nix environment supplies the programs. Supply your own model. Temporary audio is removed when processing ends.

## Attachments and linked chats

Type **#** in a new or existing chat to list pull requests for the current checkout’s origin. Type a number or a word from the title to filter the loaded results. Use **Load older pull requests** to include earlier pages. Choose with a click, Enter or Tab to insert a reference such as #33. Escape keeps the text unchanged. The lookup runs on the machine that owns the session or project and uses the configured GitHub or Forgejo account. New threads use the project’s first repository.

Pasting an image into a new or existing chat adds a thumbnail and inserts a filename reference at the caret, replacing selected text. Removing the thumbnail removes its reference. Saturn hides the generated skills catalogue from echoed prompts and prompt history. The agent still receives the catalogue.

The desktop composer streams up to ten files totalling 1 GiB per batch. Wait for the upload to finish before closing the session.

Right-click a chat in the sidebar and choose **Copy thread**. Paste the link into another chat and confirm sharing when you send. Saturn includes recent user and assistant text from up to five threads, dividing 80,000 characters between them. The agent receives a snapshot at send time. Links in that snapshot are not followed.

Use **Resume once** to retry after the next usage reset or **Night mode · repeat** to retry after each reset. Choose **Auto-resume off** to stop automatic retries.

## Session tabs and panes

In Tabs mode, press **Ctrl+Alt+A**, release it, then choose **T** for a terminal, **E** for an editor or **S** for a side chat. To split the current window, press **V** (side by side) or **−** (stacked) before choosing the pane type. For example, **Ctrl+Alt+A**, **V**, **E** opens an editor alongside the current pane.

After **Ctrl+Alt+A**, use **1–9** to select a window, **N** or **Shift+N** to cycle windows, **H J K L** to move focus, **,** to rename the session or **P** to open Snapshots.

A desktop session starts with a main chat by default. Choose **+ Side chat** for a separate conversation in that project. The composer starts on the focused checkout and lets you choose a different worktree. Two chats on the same checkout can both edit the same files.

Click **Handoff** in a side chat or type `/handoff Implement the approach we discussed`. Review the selected user and assistant messages, edit the instruction and choose **Add to main draft**. The latest exchange is selected initially. The main chat keeps its existing draft. Review and send when ready. Handoff transfers text only. It does not merge branches, copy files or automatically send a message.

Use **+** on the inner tab bar to open a terminal, add an editor, attach another chat or shell from the same project and machine, or detach a tab into its own session. Hidden tabs can be reopened there. **Split terminal** opens a shell in the focused checkout. Choose columns, rows, grid or tabs above the panes. Drag pane labels to reorder them. Drag the divider between two panes or focus it with Tab and use the arrow keys to resize. Double-click to reset. Layouts and tab groups are saved on this desktop.

| Shortcut | Action |
| --- | --- |
| Ctrl+Shift+Space | Control the windows with plain keys |
| Ctrl+C | The same, outside terminals and editors and with nothing selected |
| Ctrl+Alt+T | Split terminal |
| Ctrl+Alt+E | Toggle editor |
| Ctrl+Alt+Arrow | Focus a neighboring pane |
| Ctrl+Alt+Shift+Arrow | Swap with a neighboring pane |
| Ctrl+Alt+Enter | Zoom or restore |
| Ctrl+Alt+L | Cycle layout |
| Ctrl+Alt+W | Hide focused secondary pane |

While you control the windows, a bar lists the keys and the focused pane has a frame. Arrows or **H J K L** focus a pane, and with Shift they move it. **1–9** go to a pane, **+** and **−** resize two panes, **Z** zooms, **Space** changes the layout, **T** splits a terminal, **E** toggles the editor, **X** hides the pane, and **N** and **P** switch session tabs. **Esc** or Enter returns to the pane.

### Session editor

Use the pencil button or **Ctrl+Alt+E** to open the editor. Choose a file from the tree, press **Ctrl+P** to search, or type a path relative to the session. Vim mode starts enabled for new profiles. Change it in **Settings → Keyboard → Vim mode**. This setting applies to session files, Skills, AGENTS.md, Wiki pages and Code review. The colored status line at the bottom of each Vim buffer shows its current mode and a shortcut. Press **Space** in normal mode to see the available commands. Type a key or click a command. **Backspace** goes up one level and **Esc** dismisses the menu. **Ctrl+S** and Vim's `:w` save. **Add to chat** puts the selection or current line in the session's message draft.

| Keys | Action |
| --- | --- |
| Ctrl+H / Ctrl+L | Focus the file tree / buffer |
| Ctrl+B or Space E | Show or hide the tree |
| J / K, H / L, Enter | Move, collapse or expand folders, open a file |
| Q / Esc in the tree | Hide the tree / return to the buffer |
| Space S F / Space S . | Find files / recent files |
| Space S G / Space S W | Search the Git working copy / look up the word under the cursor |
| Space Space / Space / | Switch buffers / find a line in the buffer |
| Space W / Space X | Save / close the active buffer |

Use the Space sequences in Vim normal mode. Working-copy search is literal and case-insensitive. It includes untracked files that Git does not ignore and returns up to 150 matches.

Open several paths to switch buffers without losing edits. The last selected path reopens from disk after restart. Unsaved changes and undo history stay in memory. Save before closing the app. Existing UTF-8 files up to 2 MiB are supported. If an agent changes the file, save refuses to overwrite it. Copy unsaved edits before reopening the file.


## Project threads and Settled

Click **Needs you** or **Working** above the sidebar to filter its thread list while keeping your current chat open. Click the same button again or choose **Clear filter** to return to the list.

On desktop, **Projects** groups agent threads by project. Use **Projects › … › Show standalone terminals** to include independent shells and commands in the sidebar. Click a project name to see recent activity or start a thread. The clock beside **Projects** opens thread history. Each project also folds out its own settled threads under the open ones. **Settled** at the bottom of the sidebar folds out the threads you settled in every project, newest first, and brings in more as you scroll. Click one to open it again, or use its menu to continue in a new thread or read the summary. Archiving alone does not write a summary.

In **Settings › Thread**, choose **Detailed**, **Compact** or **Standard**. Drag fields between rows or move them with the arrow keys. Choose **All threads together** for one list across projects. Tap **Ctrl+Tab** to return to the last thread, or hold Ctrl and press Tab to browse recent threads. Shift reverses the order. Escape cancels the switch. In a workspace with several panes these shortcuts move between panes.

In chat, type `$` for skills on the selected machine. Expand **Worked for** to review completed steps. Find in conversation also reveals matching steps. **Workspace changes** shows uncommitted files in the session directory, including edits made outside the conversation. Expand a file and click a line number to quote it in the draft. This leaves the file untouched and lets you edit the question before sending.

Choose `/clear` to make the next message start a fresh chat with the same project files, provider, model and access setting. The previous chat remains available. Choose **Keep current chat** to cancel before sending.

Use **Plan** or choose `/plan` in a Claude, Codex or Pi chat to inspect the project with read-only tools. Pick **Revise** to draft a follow-up, or **Implement plan** to put the proposal in the composer and return to the thread’s usual access setting. Review the draft before sending it. You can also copy the proposal, download Markdown or save a new Markdown file in the session directory. Saving never replaces an existing file.

**Changes during this turn** compares Git workspace content before and after a reply. This includes other edits made at the same time. It does not count unrelated changes that were already present. Open a file to quote a line or confirm **Undo change**. Saturn checks the file contents before applying undo or redo. Rewinding a conversation still leaves the files alone.

Turn previews are kept in the local daemon database for up to 200 replies and 4 MiB per session. Binary, large and common credential files are omitted. Git-ignored untracked files are excluded. Folders without Git and very large working sets can lack a preview. A preview contains source text, so treat the database with the same care as the workspace.

When a session is done, **Settle** (Ctrl+Shift+E, the session panel, or `saturn settle` inside it) writes a markdown file to the project's wiki folder, stops the session and archives it:

```
~/wiki/projects/<project>/sessions/2026-11-24-add-rate-limiting.md
```

The file has frontmatter (project, branch, agent, times), your notes, the prompt, commits made during the session and uncommitted changes, the latest result of each test with its failures, and the end of the transcript. A project with its own wiki folder (`projects.update`) uses that instead, and without a wiki the files go to `~/.local/share/saturn/settled/`.

To have an agent write the summary, set a command that reads a prompt and prints markdown. If the template has no `{prompt}`, the prompt arrives on stdin:

```toml
[settle]
run = "claude -p --model haiku"
```

Saturn fills in "What was done", "Decisions" and "Open threads" when it finishes. The daily wiki sync commits the file.

Use ↑ and ↓ to select a session in search, Enter to open it and Escape to return. Restoring an archived session requires selecting Restore first. Open session tabs remain available across pages. Select a tab to return to its chat, editors and terminals. On a Hub with private history enabled, choose **Sessions → Session source → Saved** to read a copy even while its machine is offline.

**Thread history** (Ctrl+Shift+S, or `saturn search <words>`) searches every session, live, archived or settled, by title, prompt and settle summary. A settled session has **Continue**, which opens the composer on the same project, branch and agent with the summary attached.

Preview the destination with `saturn settle --dry-run`. [Settling sessions and moving history](rune-history.md) explains how to preserve earlier notes, configure the optional command and restore a backup.

### Moving from T3 Code

```sh
saturn import t3 --dry-run   # what would come over
saturn import t3
```

This brings the machine's T3 Code threads over as sessions: open ones as open chats, settled ones under **Settled**, and a project for each folder Saturn does not have yet. T3's own data is only read, and running it again only brings what is new. Claude and Codex threads continue the same conversation as long as the agent still has it. Otherwise the text comes over, and your next message points the agent at it. Other agents' threads come over as text; switch to an agent with a chat view to continue one. Subagents' threads are left out.

Continue each thread in one app only, since both would write to the same conversation.

## Snapshots

If an upload fails, reopen Snapshots in the original session and choose **Retry upload**, **Retry and send** or **Discard local copy**. Keep the desktop app open. The retry window lasts 15 minutes from the first upload attempt. Saturn never automatically repeats a delivery to an agent after losing the response. Check the conversation before sending again. Updated servers hide unfinished transfers and clean up stale parts when listing snapshots or starting another upload.

**Snapshots** (Ctrl+Alt+S, or the camera in the title bar) opens a bar above the current session for showing an agent what you see. Pick a window or an entire display, draw on it with a pen, arrows or boxes, then take a **Screenshot** or **Record** it. Saturn lays a see-through window over the one you picked, so the drawing is in the picture. The frame and hint are hidden during capture. An entire display includes all visible apps and notifications, even when switching workspaces.

Choose **Global shortcuts** in the Snapshots bar to request system-wide Stop and Draw controls from the [Linux desktop portal](https://flatpak.github.io/xdg-desktop-portal/docs/doc-org.freedesktop.portal.GlobalShortcuts.html). Saturn requests Ctrl+Alt+R and Ctrl+Alt+Shift+D and displays the triggers assigned by your desktop. These controls can stop a recording or toggle drawing on a selected target. They cannot start recording. Click the bindings again or close Snapshots to release them. The toolbar remains available on desktops without portal support.

In an empty new chat, **Record** creates a thread and opens Snapshots without sending a placeholder message. In an existing chat open Snapshots directly. Select a window or display. The floating toolbar is draggable and prefers another display when available. On a single display anything covering the recorded area, including the toolbar, can appear in the video. Use **Interact** to click through to the app or choose a drawing tool to annotate it.

**Mic** starts off. Enable it before recording to monitor the default PulseAudio input in dBFS. The bar warns about silence or a missing input. The meter monitors the input separately from the encoder. It switches off on stop. **Record** starts a three-second countdown you can cancel. **Stop** or Ctrl+Alt+R finishes the recording. **Discard recording** removes the local capture without uploading.

In a chat, **Stop** sends time-stamped frames, drawing times and the original MP4 path to the chat selected at the start. An agent with file access can inspect additional moments. Releasing the pointer after a drawing stroke saves a JPEG of the captured region. Erasing or cancelling a stroke does not create an image. The numbered JPEGs live in the MP4’s adjacent `.drawings` folder, with the time in milliseconds in each filename. The 60-frame limit applies to sampled video context only. Completed drawings take priority within the 15 MiB message budget. If the full set is larger, the agent receives a selection and the folder path for the rest. If a live capture fails, Saturn can sample the MP4 using the saved timestamps.

There is no recording timer. Keep the target visible. Moving or closing the target or losing the recorder can interrupt capture. Saturn shows the reason and keeps recoverable footage for review. The original stays in Snapshots until deletion or settlement. Video uploads support up to 8 GiB. Sent images and text remain in chat history after settlement.

The session machine needs ffmpeg and ffprobe. For narration, install whisper-cli there and choose a model in **Settings › Voice** or set `SATURN_WHISPER_MODEL` in the daemon environment. Saturn skips transcription for signals at or below −60 dBFS to avoid invented speech. If transcription is unavailable, the message includes a note and the video path. Use the recording menu to retry with or without narration. Temporary audio is removed after processing. Check the conversation before retrying an interrupted submission.

Everything goes to the session's tmp folder on the session's machine, `~/.local/state/saturn/tmp/<session>/snapshots/`, so a session on a server gets the files there too. A screenshot goes into a chat message as an image; terminal sessions receive file paths. The bar keeps the session's snapshots, and from each one you can add it again, copy its path, open it or delete it. When the session is settled, its tmp folder is deleted.

**Settings › Snapshots** sets what happens after a screenshot (add it to the message, or only keep it), a countdown before it is taken, the recording's frame rate, and the pen. Snapshots need Hyprland, with `grim` for screenshots and `wf-recorder` for recordings; the Nix package brings both. Saturn requests continuous capture with `wf-recorder --no-damage` so static windows also produce frames. Window capture records the visible screen region. Keep the target visible and avoid moving it while recording.

## Browser

**Browser** (Ctrl+Shift+O, or the globe in the session's title bar) opens a page beside the session, so you can watch the dev server the agent works on without leaving Saturn. Type an address, or words to search for. Local links from chats, terminals and Forge, such as `localhost:3000` or an address on your private network, open there too; **Settings › Browser** can send every link there, or none.

**Pick** (the arrow in the browser's bar) outlines the element under the pointer. Click one and it goes to the session in front of you: a chat gets a picture of the element, its selector, a filtered HTML excerpt and selected computed CSS properties in the draft, a terminal session gets the picture's path. The picture is kept with the session's snapshots. Esc stops picking.

**Annotate page** (the pencil beside Pick) works with an open chat. Click up to 12 elements in the visible area. Click one again to remove it. Choose **Draw and review** to freeze the visible page, including any private information on screen. You can also skip element selection and draw directly on the screenshot. Use the pen, black out rectangles, undo strokes and write notes for the numbered elements. The page cannot receive pointer input while you draw.

Review the screenshot and the text under **HTML and CSS**. Blacking out pixels leaves text unchanged. Uncheck **Include page details** to omit the URL, title, selectors, HTML and CSS. **Add to draft** appends the image and your notes locally. Check the draft before sending it. **Discard** cancels the review.

The browser is WebKitGTK in the desktop app, with its own cookies and storage under `~/.local/share/saturn/browser`, apart from Saturn and from your other browser. Pages in it don't get Saturn's host or its connection to saturnd. Ctrl+L in a page goes to the address field. Downloads go to your Downloads folder. **Settings › Browser** sets the home page, the search engine and the starting zoom, and clears the site data. In the web UI, links open in a new tab instead.

## Emulator

**Emulator** (Ctrl+Alt+D, or the phone in the title bar) shows an Android emulator beside the session, live, on the machine the session runs on. Pick a running emulator or start an AVD from the list at the top. Click and drag to touch, scroll with the wheel, and type when the screen has focus; Ctrl+V types the clipboard. Back, home and recent apps sit under the screen. The apps button opens or installs the session's own Android app (an Expo `app.json` or a Gradle `applicationId` in the checkout, with the APK it has built) and the other apps you installed.

Since an agent drives the same emulator with `adb -s <serial>`, you see what it does as it does it. **Mark up** (the pencil) takes a full-size screenshot you can draw arrows, boxes and lines on; write what's wrong and send it. A chat gets the picture with your note and the emulator's serial, a terminal session gets the note and the picture's path. It is kept with the session's snapshots.

Closing the pane leaves the emulator running; the power button stops it. Saturn starts emulators headless with gRPC on localhost behind a token, which is how it gets the screen. An emulator started elsewhere without `-grpc` can't be shown, and the pane offers to restart it. **Settings › Emulator** sets the Android SDK, if Saturn doesn't find it in `ANDROID_HOME`, `~/Android/Sdk` or where the AVD last ran from.

