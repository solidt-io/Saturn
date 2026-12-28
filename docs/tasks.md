# Tasks and wiki

Local project boards, markdown task files, the shared wiki, AGENTS.md and skills.

## Tasks

Open **Tasks › Docs** for private project pages or **Tasks › Shared tasks › Docs** for team pages. See [Saturn Spaces](spaces.md) for Markdown editing, linked tasks and standalone hosting.

Open **Tasks** and click **+** beside the project name to create a project. Choose a name and a color. Saturn creates a working folder under its data directory in `workspaces/` unless you choose an existing folder. In the project menu you can search by name, switch boards and see each project's task count. The project color follows that project's sessions and is stored on this device.

On the Kanban board, use **Filter by priority** to show urgent, high, medium, low or unprioritized work. Use the project selector for **All projects** or switch to **List** for a compact view. **Overview** shows deadlines, work in progress and items awaiting review. Open a card to edit its details alongside the board. Use **Area** to group related tasks under **Areas** in the sidebar. Each task can have one area and several comma-separated labels. The Markdown key for **Area** is still `module`. **Saved views** remembers a search, filters, sort order and layout on this device.

**History** shows up to 100 changes per task made through Saturn since the upgrade. Direct file edits and earlier changes are outside that history.

The local **Tasks** view keeps track of tasks per project, for work that spans repos or has to wait for something else first. Each task is a markdown file in the wiki, `projects/<project>/tasks/<task>.md` (or under Saturn's data folder when no wiki is set up), so you can also edit it in your editor:

```markdown
---
status: doing
module: Payments
labels: [API, Backend]
work_type: feature
priority: high
due: 2027-01-15
blocked_by: [dinero/api-keys]
created: 2026-11-26
---

# Terminal provider

What it is and why.

## Subtasks

- [x] Sketch the protocol
- [ ] Write the client <!-- saturn session=BsS_gz59 review -->
  > codex: client written, tests pass
```

- **Columns** are Backlog, Ready, Doing, Blocked, Review, CI, Mergeable and Done. A task shows under Blocked while anything in `blocked_by` is not done; refs are `<project>/<task>`, or just `<task>` in the same project. Drag a card to move it. Empty Ready, Blocked, CI and Mergeable columns appear on demand under **Board settings › Show all workflow columns**.
- **Pull requests** move a task on by themselves. Saturn finds the open pull request from the branch a subtask's agent worked on, or from a `pr:` line (a number or URL; set it under **Pull request** in the task). While its checks run or fail the task shows under CI, while it waits for a review under Review, and once checks pass and nobody has asked for changes under Mergeable. A draft leaves the task where it is. Pull requests come from [Forge](forge.md), so this needs a forge account.
- **Subtasks** are the checklist in the file. **Send to agent** starts a chat on one, in the project's folder or a worktree branch, and links the session in the file. The agent marks it for review when it is done and leaves a note; you tick it off with **Approve**. When every subtask is done or in review, the task moves to Review. Only you move a task to Done.
- **Agents** get five MCP tools for the board: `tasks_list`, `task_read`, `task_create`, `task_update` and `task_review`. An agent working on a subtask finds its task without a ref, and can file new tasks it runs into, also in other projects.

## Wiki

The wiki is a plain markdown folder in a git repo that you and your agents share. You can set it up during onboarding, under **Wiki**, or with `saturn wiki setup`.

```toml
[wiki]
path = "~/wiki"

[wiki.sync]
remote = "git@github.com:you/wiki.git"   # backup and sharing between machines
at = "03:30"                             # daily commit + pull --rebase + push

[wiki.maintainer]
pr_auto = false
run = "claude -p --permission-mode acceptEdits --model {model} {prompt}"
model = "sonnet"
at = "03:00"
# prompt = "..."                         # default: merge duplicates, fix links, keep index.md current
```

- **Sync** commits as "Saturn", runs `pull --rebase --autostash`, then pushes. Each machine running saturnd does the same, so the remote is how servers share the wiki. If you only want a local history, leave out `remote`.
- Enable **LLM Wiki** in Wiki settings to configure a bot on this machine. Choose an agent and model with the chat model picker. The bot defaults to the first available preset at 03:00 local time. The picker offers Claude Code, Codex, Pi, Gemini, OpenCode and Cursor when configured. Picking a model replaces a custom command. Sign in to the CLI first or replace the command. Clear the time for manual runs. Turning it off clears the command and schedule.
- **PR Auto** refreshes Forge before each bot run and asks the bot to update `pull-requests.md` with up to 100 open PRs from your Forge inbox. Repository names, PR numbers and status from all accounts go to the configured model and may be shared through wiki sync. If any account fails, Saturn skips the PR snapshot. No PR actions are requested.
- **Maintainer** is any CLI that takes a prompt and exits. It runs in the wiki folder as a normal session, so you can open it and read what it did. Saturn syncs when it finishes.
- Missed runs, for example while the laptop was asleep, catch up within 12 hours. **Sync now** and **Run maintainer** are on the Wiki page, and also available as `saturn wiki sync` and `saturn wiki maintain`.
- The **Wiki** page lists the pages and edits them as markdown, with a preview. Project tasks live under **Tasks**. If a page changed on disk after you opened it, for example because an agent edited it, saving is refused instead of overwriting; reload and edit again.
- The wiki also shows up as a project, so you can open a shell or an agent in it.

### Agents.md and skills

`AGENTS.md` at the top of the wiki and `skills/<name>/SKILL.md` next to it are shared by every agent Saturn starts, whatever the CLI. Edit them on the Wiki page under **Agents**. Saturn's MCP server, which every chat session gets, puts `AGENTS.md` and the list of skills in its instructions and adds a `skill` tool that reads one. A skill's description is the `description:` line of its frontmatter, else its first line of text.

Nothing is written to `~/.claude`, `~/.codex` or other agents' config folders, so agents you start outside Saturn are not affected. Shell sessions where you run an agent CLI yourself do not get them either.

