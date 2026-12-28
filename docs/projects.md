# Projects, tests, commands and services

How Saturn groups work by project and branch, detects repo commands and tests, and runs Docker Compose for each checkout.

## Tests and commands

Saturn reads what the repo already describes, so there is nothing new to keep in sync:

- scripts in every `package.json`: the root, workspace members (`workspaces` or `pnpm-workspace.yaml`) and folders up to two levels down with their own manifest, such as `e2e/` or `apps/web/`
- `deno.json` tasks, `justfile` and `Makefile` recipes, `composer.json` scripts
- `phpunit.xml`, `Cargo.toml`, `go.mod` and `pyproject.toml` when no script runs their tests

A script counts as a test when its name is `test`, `tests`, `e2e` or `spec`, starts with one of them and a colon (`test:unit`, `e2e:smoke`) or ends in `:test` or `:e2e`. Watch, UI, debug and dev variants (`test:watch`, `test:ui`, `e2e:headed`) are left out of tests and stay commands. Scripts in a subfolder are named after it, like `e2e/test:runtime`, and run inside that folder with the package manager its lockfile points at.

Setup for new worktrees is detected the same way: the right install command for each lockfile (`pnpm install --frozen-lockfile`, `npm ci`, `composer install`, `uv sync` and so on) and `cp -n .env.example .env`.

saturnd takes its environment from your login shell, read the way a terminal reads it (rc files included), when it starts, and adds the usual per-user tool dirs such as `~/.bun/bin`, `~/.cargo/bin` and `/opt/homebrew/bin` that exist. That way setup, terminals and chats find the same tools as your terminal, even when saturnd was started by a launcher or systemd. A failed setup step shows the last lines of its output in the chat.

Tests run with `CI=1`. When a script is a single vitest, Playwright, pytest or phpunit call, Saturn adds a JUnit reporter for that run and reads exact `file:line` locations from it. For anything else (`a && b`, custom runners) it reads the summary line and `file:line` locations from the output. Only files inside the repo are linked, and anything in `node_modules` is skipped. Inside a session, `saturn test e2e/test` runs the same test from the terminal.

### saturn.toml (optional)

You only need a `saturn.toml` to change what was detected. **Override in saturn.toml** in the session panel (or `saturn config suggest`) opens a commented template.

```toml
setup = ["pnpm install", "pnpm db:migrate"]   # replaces the detected setup
hide = ["e2e/test:debug-auth", "lint:fix"]     # drop detected entries

[commands]
dev = "pnpm dev --port 4000"                   # same name overrides the detected one

[tests.e2e]
run = "pnpm playwright test --project=chromium"
dir = "e2e"                                    # run inside a subfolder
report = "results.xml"                         # read this JUnit file instead of the output

[services]
compose = "compose.e2e.yml"
```

`saturn.local.toml` overrides `saturn.toml` and is gitignored, which suits personal ports and flags.

## Projects, branches and worktrees

A project is one or more folders, such as an app plus its infra repo. **Add project** (the + next to Projects) takes folders already on the machine, or clones a git repo: search your GitHub and Forgejo repos, or paste any URL (`https://…`, `git@host:owner/repo.git`, `file://…`) or a GitHub `owner/name`. It is cloned into `forge.clone_dir`, `~/dev` by default. GitHub repos go through `gh` when a GitHub account is set up, so private ones clone with its login; other URLs use plain `git clone` with your SSH keys and credential helper. Pasting a repo that is already cloned there just adds it. A session on the repo's current branch runs in the folder itself. A session on another branch gets a git worktree under `~/.local/share/saturn/worktrees/…`: Saturn creates the branch if it doesn't exist and runs `setup` there. The worktree path stays out of view, and the UI shows only project and branch.


## Services

**Docker Compose** (Ctrl+Shift+D, or the Docker Compose box in the thread panel) runs the docker compose file of the checkout you are in. Saturn uses `compose.yaml`, `compose.yml`, `docker-compose.yml` or `docker-compose.yaml` in the repo root, then a `compose.*.yml` in the root or a package folder, or the file you name in saturn.toml. A `docker-compose.override.yml` next to it is included, as compose itself would.

Every checkout gets its own compose project, `saturn-<project>-<branch>`, so main and a worktree can run side by side. To keep their ports apart, list the port variables and use them in the compose file. Saturn adds 100 per worktree (slot 0 is the main checkout, then 1, 2 and so on) and sets the same variables in every terminal of that checkout, so `pnpm dev` in a worktree gets the shifted ports too:

```toml
# saturn.toml
[services]
compose = "compose.yaml"
ports = { API_PORT = 3000, DB_PORT = 5432 }
```

```yaml
# compose.yaml
services:
  api:
    ports: ["${API_PORT:-3000}:3000"]
```

Ports written straight into the compose file (`"3000:3000"`) are moved too. For a worktree Saturn writes a small override that publishes them 100 higher per slot and drops fixed `container_name`s, so a compose file written for one checkout still runs twice. Ports like `${API_PORT:-3000}` are read from the compose file without listing them in saturn.toml.

The page shows each service with state, ports, CPU, memory and the errors it logged in the last ten minutes, with Up all, Down all (volumes are kept), Rebuild, and Restart, Stop, Start and Shell per service. Shell opens a terminal tab inside the container.

Logs follow live. JSON lines (pino, structlog, zap and the like) are shown as level, message and fields, and plain lines get their level from words like ERROR or `level=warn`. Stack traces from Node, Bun, Python and PHP fold into the line above. Open an entry to see the full JSON and the frames from your own code. A frame opens in your editor, with container paths like `/app/src/x.ts` mapped to the file in the checkout. **Send to agent** opens the composer on the same branch with the error and its stack in the prompt.

