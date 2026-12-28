# Code review

Pull request review, diffs, reviewers and GitHub / Forgejo setup.

## Forge

**Code review** (Ctrl+Shift+G) lists what waits on you across your GitHub and Forgejo accounts: pull requests where your review is requested, your own pull requests with CI and review state, and issues assigned to you. Filter by repository, author, branch, title or number. Saturn matches cloned repositories to projects by their remote URL.

Read the description and discussion in **Summary**, review comments in **Timeline**, and inspect the commit history in **Commits**. **Code** shows changed files and line comments in unified or split view. Mark files **Viewed** to track progress locally for this revision. Reading the review leaves your working copy alone.

Choose **Reviewers** on a PR to see pending requests. Search for people and teams with repository access, or enter an exact username. Review the additions and removals and select **Save reviewers** to send them to the host. **Cancel** discards your selection. Your account needs permission to change review requests.

With Vim mode enabled, **Space R** opens the reviewer picker in Code review. Use **J** and **K** (Shift held) for the next and previous inbox item, **j** and **k** to scroll, and **c** to open Code. In the diff, **j** and **k** move by line, **J** and **K** switch files, **]c** and **[c** jump between hunks, **gg** and **G** go to the ends, **v** toggles Viewed, and **Enter** opens the selected line in a local checkout. Press **q** to return to Summary.

- **Review with agent** checks the branch out in a hidden worktree, opens a shell there and opens the composer with a review prompt and the diff against the base branch attached. The prompt tells the agent not to push or comment.
- **Open in Saturn** opens the editor with a PR tab in a separate worktree at the fetched head. Open files from the diff or jump to a new line number or linked comment. Returning to the same revision reuses the worktree and preserves edits. Local edits are separate from the committed diff.
- **Approve** submits an approving review under your account, after a confirmation.
- **Start from issue** opens the composer on a new `issue-<number>-<title>` branch with the issue in the prompt.
- **Clone repository** clones a repo into the configured clone directory and adds it as a project.

GitHub goes through the `gh` CLI, so `gh auth login` is all it needs. A Forgejo or Gitea instance needs a token with read access to repositories, issues and the user, plus write on pull requests if you want Approve:

```toml
[forge]
clone_dir = "~/src"         # default ~/dev

[forge.github]
enabled = false             # GitHub is on by default; set this to hide it

[forge.home]
kind = "forgejo"
url = "https://git.example.com"
token_file = "~/.config/saturn/forgejo-token"   # or token_env = "FORGEJO_TOKEN"
```

The list refreshes when you open Forge if it is older than three minutes, or with Refresh.

