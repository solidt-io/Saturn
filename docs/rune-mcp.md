# Saturn MCP profiles

An MCP profile controls what one agent sees through Saturn's MCP server. The owning daemon loads the Rune packages, resolves a profile for the authenticated session and executes its tools. Headless tools run with the desktop closed. [Browser navigation](rune-browser.md) needs a local desktop to accept the handoff.

The same Rust runtime remains available through the normal owner API when every MCP tool is hidden. These settings apply to Saturn's MCP endpoint. An agent's shell access, other servers and built-in tools have their own permissions. Anyone holding the daemon's owner token can still administer Saturn. Keep that token out of prompts and plugins.

## Choose a profile

`standard` collects contributions from enabled packages with the `mcp.standard` grant. `empty` has no tools, prompts, resources or instructions. Custom profiles use `package/name` identifiers.

Selections take precedence in this order.

1. An explicit session selection.
2. The current role in this project. A role defaults to the session's agent name. Use `role` to set a stable role independently of the model.
3. The project selection.
4. `standard`.

```sh
saturn mcp profile inspect --parent "$session"
saturn mcp profile set session empty --parent "$session"
saturn mcp profile reset session --parent "$session"
saturn mcp profile set project standard --parent "$session"
saturn mcp profile role reviewer --parent "$session"
saturn mcp profile set role empty --parent "$session"
saturn mcp profile reset role --parent "$session"
saturn mcp profile reset-role --parent "$session"
```

`--parent` defaults to `SATURN_SESSION`. Pass `--revision N` from the inspector to reject stale configuration changes. Reset removes the selection at that level. Choose `standard` explicitly to override an inherited custom profile. A missing or replaced installation produces an empty catalog with a diagnostic. Restore the original installation or explicitly select its replacement.

## Try two roles in one workspace

Use the [team profiles](../examples/rune/extensions/team-mcp/) and [result filter](../examples/rune/extensions/team-summary/). Copy both example directories under the owner's Saturn configuration directory, in `extensions/`. The usual root is `$XDG_CONFIG_HOME/saturn` or `~/.config/saturn`. With `SATURN_HOME` it is `$SATURN_HOME/config`. Repository files do not activate packages or select profiles.

First inspect the proposed grants, executable source and migrations. Repeat each installation with its returned approval digest after review.

```sh
saturn package install team-summary --editable
saturn package install team-summary --editable --approve "$summary_digest"
saturn package install team-mcp --editable --workspace "$project"
saturn package install team-mcp --editable --workspace "$project" --approve "$team_digest"

saturn mcp profile role implementation --parent "$developer"
saturn mcp profile set role team-mcp/implementation --parent "$developer"
saturn mcp profile role reviewer --parent "$reviewer"
saturn mcp profile set role team-mcp/reviewer --parent "$reviewer"
```

The implementation agent sees a replacement `delegate`. The handler chooses an available CLI according to the requested language, supplies a new branch and asks for approval. `team-summary` turns the result into a child ID and a status query. Its only grant is `mcp.intercept`.

The reviewer sees `read_patch` and `report_finding`, a review resource and a file prompt. Approved findings go into the package's own SQLite store for this project. Read the findings from an owner client.

```sh
saturn package run team-mcp findings --session "$reviewer"
```

A third profile, `team-mcp/failure`, exposes only `review_change`. It invokes the same [failure review workflow](rune-workflows.md) as the CLI. The user can approve this specific workflow without publishing the underlying delegation tools to the caller.

## Write a package

Create `extensions/notes/plugin.toml` in the configuration directory.

```toml
api = 1
id = "notes"
name = "Review notes"
version = "1.0.0"
grants = ["mcp.publish", "mcp.instructions"]

[entry]
mcp = "mcp.rn"
```

Add `extensions/notes/mcp.rn` alongside it.

```rust
pub fn setup() {
    mcp::tool("note", "Prepare a review note.",
        #{
            "type": "object",
            "properties": #{"text": #{"type": "string", "maxLength": 1000}},
            "required": ["text"],
            "additionalProperties": false,
        }, note);
    mcp::prompt("review", "Review one file", "Review {{path}} and write a short note.");
    mcp::resource("rules", "notes://review/rules", "text/plain", "Give a file and line.");
    mcp::instructions("Use note to prepare a finding.");

    let profile = mcp::profile("review", "Review only", "empty");
    profile.include("notes");
    profile.rename("note", "prepare_finding");
}

fn note(ctx) {
    mcp::reply(#{ message: ctx.arguments.text })
}
```

Install and approve `notes` using the package commands above, then select `notes/review`. A declaration remains private until a selected profile publishes it. A package can offer several profiles. Declare dependencies on any package whose tools, profiles or hooks must exist for registration to succeed.

### Declarations

| API | Effect |
| --- | --- |
| `mcp::tool(id, description, schema, callback)` | A Rune handler returns a single decision. |
| `mcp::bind(id, action, description, schema)` | A direct binding invokes one of the daemon actions below. |
| `mcp::format(id, callback)` | Format this package's own declared tool result before profile filters. |
| `mcp::before(id, callback)` and `mcp::after(id, callback)` | Declare named interceptors. Both require `mcp.intercept`. The selected profile explicitly attaches each one. |
| `mcp::prompt(id, description, template)` | Provide a text prompt. Each `{{argument}}` requires one string. Substitution occurs once. |
| `mcp::resource(id, uri, mime, text)` | Publish a static text resource under a URI. |
| `mcp::instructions(text)` | Append a block of instructions with `mcp.instructions`. |
| `mcp::priority(number)` | Order contributions to `standard`. Higher numbers appear first. Equal values follow dependency order. |
| `mcp::profile(id, label, base)` | Derive a selectable profile from `empty`, `standard` or another installed profile. |

Each schema describes an object. Properties support standard primitive types, type lists, `properties`, `required`, `additionalProperties`, `items`, `enum`, `description`, numeric minimum and maximum, text length and array count bounds. Unsupported keywords fail registration. A top-level property's `enum` may be `["@agents"]` or `["@skills"]`. Descriptions can use `@agents` or `@skills`. The host resolves these against the available chat CLIs and wiki skills. Instruction blocks containing `@wiki-guide` or `@wiki-skills` appear only when that source is available. Skill and guide contributions require `wiki.read`.

### Composition

A profile handle applies operations in script order. `include(package)` adds that package's declarations, including resources, prompts and instructions. `publish("package/id", publicName)` adds just one tool. Modify the public catalog with `hide(name)`, `rename(name, newName)`, `describe(name, text)`, `replace(name, "package/id")`, `clear_instructions()` and `instructions(text)`.

`wrap(name, "package/hook")` installs a hook. Before hooks run in registration order. Result hooks unwind in reverse order, including across provider redirects. `allow_route(name, otherPublicName)` permits a runtime redirect between two visible tools. Registration rejects duplicate public names, competing replacements, cycles, hidden destinations and unknown providers.

### Callback decisions

A tool and its hooks receive `ctx.arguments`, `ctx.tool`, `ctx.provider`, `ctx.role`, `ctx.sessionId`, `ctx.projectId`, `ctx.profile`, `ctx.agents` and `ctx.callId`. A result hook also receives `ctx.result` and `ctx.text`. A publisher formatter gets the original result, text, tool, provider and call ID. Treat arguments and result fields as untrusted input.

| Decision | Available to |
| --- | --- |
| `mcp::next(args)` | A before hook may continue once with validated arguments. |
| `mcp::approve(args)` | A before hook may require the owner's approval of the final operation. |
| `mcp::route(name, args)` | A tool or before hook may use an explicitly allowed edge. |
| `mcp::call(action, args)` | A tool may propose one granted daemon action. |
| `mcp::reply(value)` | A tool, formatter or result hook may return text or JSON. |
| `mcp::reject(reason)` | Any callback may reject. The daemon reports a tool error. |

Scripts register synchronously. A callback runs with 50,000 Rune instructions and a 2 MiB VM allocation budget. Tool arguments are limited to 256 KiB. A route may cross at most four edges and each tool may have up to eight hooks. For several durable operations, [define a workflow](rune-workflows.md) and call `workflows.run` by ID.

### Host actions

The [bundled packages](../packages/rune/) contain the runnable API 1 schemas. Every action is checked against the publisher's grants. A hook changing the final arguments or routing to a privileged provider needs the corresponding grant as well.

| Action | Required grant |
| --- | --- |
| `agents.delegate`, `workers.start`, `workers.enqueue` | `agents.delegate` |
| `agents.wait`, `agents.status`, `workers.list`, `workers.pending`, `workers.jobs`, `workers.result`, `sessions.changes`, `workflows.status` | `sessions.read` |
| `agents.send`, `agents.stop`, `agents.switch`, `workers.send` | `agents.control` |
| `workflows.run` | `workflows.run` |
| `browser.open` | `browser.open` |
| `usage.plans` | `usage.read` |
| `documents.markdown.list`, `documents.markdown.get` | `documents.read` |
| `documents.markdown.create`, `documents.markdown.update`, `documents.markdown.review` | `documents.read` and `documents.write` |
| `design.history`, `design.read`, `design.save`, `design.propose` | `design.manage` |
| `wiki.skill` | `wiki.read` |
| `orchestrator.overview`, `.read`, `.start`, `.send`, `.stop`, `.approve`, `.answer`, `.confirm` | `orchestrator.control` and an authorized orchestrator session |
| `command:local-id` | `commands.publish` and the package's own permissions for any storage access |

`agents.delegate` accepts `agent` and `prompt`, with optional `model`, `branch` and `title`. A scripted action may also supply `waitSeconds` from 1 to 3000. The host records the child ID before the wait. `sessions.changes` reads the caller's checkout and optionally one `path`. `command:local-id` runs the publisher's own command with the current session and project. It can use its own approved stores. A nested privileged host action must go through the MCP decision and approval path.

## Approval, reload and recovery

The daemon checks the final provider and arguments after all routing. A changed target, rewritten input, replacement, scripted host call, explicit approval request, agent switch, browser navigation, package command or workflow launch needs a new owner decision. An approval expires after two minutes. Inspect the final arguments and any workflow preview before deciding.

```sh
saturn mcp profile inspect --parent "$session"
saturn mcp profile decide "$approval_id" allow --parent "$session"
saturn mcp profile decide "$another_id" deny --parent "$session"
```

One decision applies to a single pending call. The daemon rechecks the active handler chain at dispatch. Invalid saves keep the last valid generation and report a diagnostic. Disabling a package blocks further privileged operations, including pending approvals. A running child or workflow retains its ID. A failed result hook cannot retry it or change its execution status.

The inspector shows up to 100 audit records. `status` describes the host operation. For a delegation this means submission, with `artifact` giving the child ID. `presentation` tracks returning, rejecting or cancelling the reply separately. The audit ledger stores the caller, role, provider chain and receipt IDs. Approval arguments are held in memory. An interrupted submission can remain `uncertain`. Recover known IDs before starting new work. Clients needing duplicate suppression across connections may supply a stable, session-unique string in `params._meta["saturn/requestId"]`. A repeated ID returns a tool error with the previous receipt when available. The adapter never replays requests automatically.

The adapter follows the [MCP initialization lifecycle](https://modelcontextprotocol.io/specification/2025-06-18/basic/lifecycle), [tool list notifications](https://modelcontextprotocol.io/specification/2025-06-18/server/tools#list-changed-notification) and [request cancellation](https://modelcontextprotocol.io/specification/2025-06-18/basic/utilities/cancellation). It supports protocol versions `2025-06-18`, `2025-03-26` and `2024-11-05`. Older Saturn clients that start with `tools/list` or a minimal handshake receive responses without unsolicited notifications. A changed binding requires a fresh `tools/list` before reuse. Reconnect a client that caches the old catalog, instructions or capabilities when the inspector reports `reconnect`. Saving a script never restarts an agent.

## Owner RPC

| Method | Fields |
| --- | --- |
| `mcp.inspect` | `sessionId` |
| `mcp.preview` | `sessionId`, `scope`, `profile`, optional `revision`. Return the proposed effective inspector without changing stored selections. |
| `mcp.configure` | Same fields as preview. Scope is `project`, `role` or `session`. A null profile clears this scope. |
| `mcp.role` | `sessionId`, `role` or null, optional `revision` |
| `mcp.decide` | `sessionId`, `id`, `allow` |

`mcp.changed` carries `sessionId` and the number of pending requests, or a null session ID for global changes. The adapter uses a separate socket bound by `mcp.open`. That socket can only issue `mcp.request`, `mcp.changes`, `mcp.cancel` and `mcp.close`. Neither tool arguments nor callback decisions can select a different owner or authorize an approval.

Run the [headless integration tests](../crates/saturn-daemon/tests/mcp.rs) with `cargo test -p saturn-daemon --test mcp`.
