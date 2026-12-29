# Reading and reusing a reply

Saturn draws Markdown in the [native Rune desktop](../prototypes/rune/src/chat/markdown.rs). The same renderer serves private and shared documents, the wiki, reviews and both [standalone Spaces clients](../clients/spaces/README.md). A small host interface supplies links, images and permitted actions for each application. Rendering a document never runs code.

## Find a passage

Press **Ctrl+F** in a conversation or its composer. The command ID is `chat.find`. A customized binding or an unbound command takes precedence. An editor or terminal with focus keeps its own Find shortcut.

Type a phrase, then press **Enter** for the next match or **Shift+Enter** for the previous one. Matches wrap. The current result has a stronger highlight. Jumping opens folded work and details in the matched message and scrolls the result into view, including rows outside the mounted part of a long thread. **Escape** closes Find and restores manual folds.

Find uses visible prompt text, formatted replies, plan headings and bodies, notices, reasoning and tool details. The visibility preferences apply. It can reveal a match above the short tail of a tool's output. It counts individual occurrences, with a limit of 10,000 matches per search. It does not search the attached contents of prompts, other sessions or hidden prompt metadata.

## Quote a reply

Select part of an assistant reply. Use **Quote** for a Markdown block quote in the draft or **Ask in side chat** to start a separate conversation. **Copy** takes the selected text. Ctrl/Cmd+C keeps the source form where possible, including complete nested list items, their indentation and emphasis. Selecting a word within an emphasized phrase copies just the selected word.

**Cite** attaches the passage to the draft with a separate comment. Select **Show source** to return to the exact occurrence. If the reply has since changed, Saturn searches for the same passage and uses a fingerprint of its surroundings to resolve duplicates. If the result is still ambiguous, it leaves the draft intact and reports the missing reference. Collapse an individual note, remove it or press Ctrl/Cmd+Enter in the comment to send through the normal composer.

The model receives the quoted text and your comment after the typed prompt. For example, a quote and comment attached to “Check the test too” produce this prompt.

```text
Check the test too.

Earlier assistant response:
> Parsing accepts blank rows.

Add a regression case.
```

Each thread holds up to 64 citations. A quote and its comment each allow 8,000 UTF-16 code units. When [draft recovery](rune-inventory.md#threads-windows-and-draft-recovery) is active the quote and comment are stored in plain text, alongside source ranges and fingerprints. They share the original prompt's file permissions, identity checks and space limit. Recovery never sends a message.

## Code, diagrams and formulas

- Code blocks include syntax coloring, a language label, **Copy code** and per-block **Wrap** or **Unwrap**. A fence can carry a filename, `file="src/app.rs"`, `filename` or `title`. Unrecognized syntax stays legible as plain text.
- A complete HTML fence offers **Preview** where the [Browser package](rune-browser.md) is available. The static preview excludes active scripts and external resources.
- A single-line `sh`, `bash`, `zsh`, `fish` or `shell` command in a completed assistant reply can offer **Run in terminal**. Read the entire command and checkout before confirming. Even one line can perform multiple actions. Confirmation starts a new terminal on the originating machine. It never writes to a terminal already in use. The desktop rechecks the exact reply, session identity, access mode, project, checkout and idle status before sending input. Control characters, line continuations and incomplete fences are excluded. Documents, previews, sample conversations and read-only chats never offer this execution path.
- Use **Source** on a Mermaid diagram to inspect its definition. Choose **Diagram** to switch back, **Expand** for a scrollable viewer and the plus or minus control to change magnification. Click the percentage to reset. **Escape** closes the viewer. Unsupported or invalid diagrams retain the source. Rune implements a subset of Mermaid, including flowcharts, sequence, class, state and entity diagrams. The preview limit is 100,000 UTF-8 bytes.
- Write `$L_1$` or `\(L_1\)` inline. Place `$$` or `\[` and `\]` around a display. Prices, escaped markers and incomplete expressions remain text. The bundled RaTeX typesetter and KaTeX fonts run locally. Unsupported TeX keeps a readable fallback. A desktop worker uses a bounded WebAssembly interpreter. The browser build loads its workers and math assets only from the same Spaces server. It needs no external script service.

## Tables and links

Hover over a table and choose **Copy table**. In the web client the button stays visible for touch input. The menu supports aligned **Chat** output, **Markdown**, **CSV**, **HTML** and **PNG**. Arrow keys move through the menu. Escape cancels. PNG uses the whole table, including columns currently out of view. Very large tables, unusually wide cells or insufficient clipboard permissions can prevent copying. Use CSV for tables too large to rasterize. A PNG uses an embedded monospaced font with limited glyph coverage.

A link to `src/app.rs:12:3` or `src/app.rs#L12C3-L15C4` opens the first location in the originating workspace. Absolute paths must be inside the checkout. The owning daemon checks the file boundary. Right-click a supported link for additional actions, including copying its target. **Open in external editor** uses the configured editor. Saturn thread links resolve against known sessions and machines. Document links such as `#page-7` stay in the current library.

A remote image is an explicit link and causes no background request. The desktop can display an assistant's local images through the restricted image API. See [image controls](rune-media.md). The standalone Spaces clients can follow web and page links only. They have no machine credentials, editor or terminal access.

## Verification

Run the following from the repository root in the [Rune desktop test environment](../prototypes/rune/README.md).

```sh
cargo build --locked -p saturn-cli -p saturn-daemon
cargo test --locked --manifest-path prototypes/rune/Cargo.toml --bin saturn-rune-demo
cargo build --locked --manifest-path prototypes/rune/Cargo.toml --bin saturn-rune-demo
python3 -B prototypes/rune/bench/markdown.py --no-snapshots
python3 -B prototypes/rune/bench/browser.py --only html
```

The [desktop fixture](../prototypes/rune/bench/markdown.py) starts an authenticated local daemon, a throwaway repository, an echoing CLI and a private X display. It selects rendered text with real mouse drags, pastes clipboard output back into the app, sends a citation, follows links and checks the filesystem after a confirmed command. It also checks that a stale confirmation and a cancellation execute nothing. Omit `--no-snapshots` to capture the views. Run the [Spaces tests](../clients/spaces/README.md#verify-the-clients) to verify the same renderer in the member desktop and web builds.
