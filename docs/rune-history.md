# Settling sessions and moving history

## Settle and restore

Open **Settle** in the session menu to inspect the proposed Markdown path and summarizer. Type any notes you want to keep. Inside a Saturn terminal you can also run the following commands. Supply a session ID after `settle` from outside that session.

```sh
saturn settle --dry-run
saturn settle --notes "Keep the cache keyed by project."
saturn search "keyed by project"
```

A preview leaves the session running and creates no file. The daemon chooses the project's own wiki first, then the global wiki under `projects/<project>/sessions/`. Without a wiki it uses `settled/<project>/sessions/` in Saturn's data folder. It adds a suffix when the day's filename is already taken. A restore followed by another settlement keeps both documents.

A successful settlement records the archive flag, timestamp, summary path and search index together. An initial file or database error leaves the session available. Repeating a completed request reports that the session is already settled. The session stops, delegated child sessions are archived and worker access is revoked. Restoring it does not reapprove workers. Use **Restore** to reopen the same session, or **Continue** to prepare a new conversation with the summary attached.

### Optional summary command

Leave `[settle].run` unset for handwritten notes only. To add a summary, configure a command you trust in Saturn's `config.toml`. The process receives the prompt on standard input by default. It runs with the machine account's permissions in the session directory, or beside the note if the session directory is gone.

```toml
[settle]
run = "claude -p --model haiku"
```

For an agent that needs an argument, use a single `{prompt}` word or `--prompt={prompt}`. Never put the placeholder into shell code. Saturn supplies the transcript as data and sets `SATURN_SETTLE=1`. The configured command is responsible for handling its input safely. Standard input also avoids placing the transcript in the process argument list. The prompt contains project details, Git and test information, and up to 10,000 characters from the conversation or terminal. Consider what your chosen agent will receive before enabling it.

The wiki note includes your notes, session facts and up to 12,000 transcript characters, including saved conversation history for a fork or imported chat. A successful command replaces only Saturn's own placeholder. A timeout after five minutes, output over 1 MiB or a nonzero exit reports an error through `session.settled` and leaves the archive intact. The daemon keeps only the last 8 KiB of diagnostics and prints at most 300 characters from the final line. It terminates the command's process group on timeout. If you edit, move or replace a draft while the command runs, Saturn leaves your changes alone and reports that it could not finish that draft. A late job cannot replace the search entry for a more recent settlement.

## Import a T3 Code installation

The import is opt-in. The daemon reads `~/.t3/userdata/statev2.sqlite` by default. Use `--from` to select a different database on that machine. A copy should include the neighboring `attachments/` directory. For a live installation, use its original database or a consistent SQLite backup that includes the latest WAL state.

```sh
saturn import t3 --dry-run
saturn import t3 --dry-run --from /path/to/statev2.sqlite
saturn import t3 --from /path/to/statev2.sqlite
```

The preview shows new projects, open and settled sessions, and which threads only have text history. Existing Saturn projects are matched by repository path. The source database is opened read-only in a single transaction. Deleted threads, subagent threads, orphaned projects and unsafe file identifiers are skipped. Missing or unsupported attachments become named text references. Image reads stay inside the neighboring attachment directory and do not follow links.

Each imported session uses `t3-<thread id>`. Repeating an import skips existing IDs and preserves later changes made in Saturn. Concurrent requests are serialized. Saturn stages Markdown, chat history and images under its data folder, publishes complete files without overwriting existing edits, then commits the projects, sessions, carry-over paths and search index together. File and database write errors roll back the batch. The staging and final folders must support hard links on the same filesystem. If an unrelated file occupies a destination, preserve it somewhere else before retrying.

Claude and Codex can resume an existing native conversation when the machine still has that history. Continue a particular conversation in one app at a time. With text-only history, the first successful send points the agent to the imported transcript. Choose a chat-capable agent if the original provider is unavailable. Imported Markdown lives under `imported/t3/` in Saturn's data directory.

### Keep a reversible copy

For an installation rollback, stop the daemon and clients before taking a copy or restoring it. Preserve Saturn's configuration, state and data folders as a set. With `SATURN_HOME` these are `config/`, `state/` and `data/` under the chosen root. The default locations are `~/.config/saturn`, `~/.local/state/saturn` and `~/.local/share/saturn`, subject to the matching XDG variables. Keep the backup private because it can contain credentials and conversation history. External wiki files and native agent logs live separately.

To restore an earlier installation, stop the daemon again and keep the newer folders under separate names. Restore the complete backup to the original locations before starting Saturn. Check an existing conversation and the project list, then preview the import again. A profile rollback cannot reverse changes already made in an agent's own conversation history, a workspace or an external wiki.

## Verification

The native tests use generated legacy projection tables, fake agent commands, temporary homes and authenticated loopback daemons. They cover concurrent previews and submissions, competing summaries, manual changes, missing native history, write failures and restoration from a cold backup. They do not read a personal installation.

```sh
cargo test --locked -p saturn-tools --lib settle::
cargo test --locked -p saturn-cli --lib preview_settle_and_import
cargo test --locked -p saturn-daemon --test native -- settle:: import:: board::initialize_sync chat::discover_agent
```
