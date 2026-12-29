# Provider plugins

An agent runs on the machine that owns the session. A model is a choice within that agent. To use a model that your account already offers, select it in the model picker. To add a command or an ACP server, use [agent configuration](agents.md). To support a different protocol, install a provider package on the machine running `saturnd`.

The adapter is a small per-connection Rune program. Saturn owns the child process, session ID, history, approvals, cancellation and connections to the rest of the workspace. The same agent is available to desktop and mobile clients, delegated tasks, bots and headless workflows.

## Mistral Vibe with an existing subscription

1. Install [Mistral Vibe](https://github.com/mistralai/mistral-vibe) on the machine running the chat. The plugin needs `vibe-app-server` with protocol v1. The integration test uses `mistral-vibe` 3.2.9. Make sure the daemon can find the executable on its own `PATH`, particularly when it runs as a service.
2. Run `vibe` as that user. Use [Mistral account sign-in](https://docs.mistral.ai/vibe/code/cli/api-keys-profiles) and choose the intended organization or workspace. On a headless machine use the CLI's device sign-in. Keep the login in Vibe. Never paste credentials into Saturn chat, a package or a project file.
3. In the native Rune desktop, open **Settings → Providers → Mistral Vibe**. **Check setup** validates the adapter and looks for the program without starting it. Choose **Set up → Enable**. Review the resolved executable, arguments, environment names and the session's MCP permission before confirming. The package ships disabled.
4. Go back to **Providers → Refresh models**. Start a thread, choose **Mistral Vibe**, then search for the model. Select DeepSeek if it appears for your account. Choose **Ask** to review tool approvals. You can reopen the model picker from the composer.

Saturn uses the model alias returned by Vibe. The plugin omits local overrides, missing-credential entries and models requiring an upgrade. Only reasoning levels reported by the model and understood by Saturn are offered. The plugin checks the actual model, effort, approval policy and account before sending the first prompt. Each subsequent turn rechecks the active model, requested effort and subscription before the adapter receives the prompt. When you select the default, Saturn saves the resolved alias with the Vibe session. Steering a running turn stays within its current session. An unavailable choice stops the request. It will never select a different model as a substitute.

Vibe 3.2.9 reuses account lookups inside one process for ten seconds. A new turn within 10.5 seconds of the last protocol activity resumes the same session in a fresh Vibe process. This can add startup latency to a quick reply. Saturn does not wait out the cache or repeat the previous prompt. A running turn, its approvals and steering stay connected.

This adapter requires Vibe's account login mode and confirmation of a chat or Mistral Code plan. An API-only account or an unavailable account check stops the connection. A plan does not guarantee access to a particular model or unlimited use. Check [Mistral usage settings](https://docs.mistral.ai/admin/billing-usage/usage-limits/) for allowances and additional billing. When Vibe reports a budget, Saturn shows the monthly and weekly windows separately from model token counts. The composer shows whether pay-as-you-go is on or off when Vibe confirms that setting. An unavailable setting is unknown. A failed account check clears the last snapshot.

The existing **vibe** agent still uses `vibe-acp`. Its login and model behavior belongs to the ACP client. The package **Mistral Vibe** has its own ID `mistral-vibe` and speaks the [app-server protocol](https://github.com/mistralai/mistral-vibe/blob/main/docs/reference/app-server-protocol.md). You can switch agents in an existing thread. Switching alone sends no prompt. Your next message can share previous conversation context with the newly selected agent.

### Headless setup

Run these commands against the daemon that will own the chats. The first enable command prints a review. Replace `HASH` with the approval from that review.

```sh
saturn provider check mistral-vibe
saturn package enable mistral-vibe
saturn package enable mistral-vibe --approve HASH
saturn provider list --refresh
```

`provider check` does not launch a CLI or check your login. `provider list` can run approved programs for model discovery. `list --refresh` requests new catalogs. `[rune].enabled` controls personal `init.rn` scripts separately. Starting `saturnd --no-rune` disables provider registrations and code checks while leaving saved conversations readable.

If the reviewed path stops working after an upgrade, review `saturn package upgrade mistral-vibe` and approve the new preview. Use `saturn package disable mistral-vibe` followed by the same command with `--approve HASH` to stop new connections and turns. An in-flight turn can finish. You can still answer the outstanding approval or stop the turn.

## Create an independent provider

Start with the included [line-chat](../examples/rune/extensions/line-chat) example. It uses `cat` to echo a JSON line on Unix. This lets you verify every step with no credentials, internet access or inference.

```sh
saturn package new my.echo provider
saturn provider check my.echo
saturn provider check my.echo --cases examples/rune/provider-tests/line-chat.json
saturn package install my.echo
saturn package install my.echo --approve HASH
saturn provider list
```

`package new` creates source files under the **local** Saturn configuration directory, typically `~/.config/saturn/extensions/my.echo`. With `SATURN_HOME` the directory is `$SATURN_HOME/config/extensions/my.echo`. Place the directory on the daemon host before checking or installing from a remote CLI. Source discovery grants no permissions. The desktop also offers **Settings → Plugins → Local code → New Rune package → Agent provider**.

Edit `plugin.toml` and `provider.rn`. Re-run the check, review `saturn package upgrade my.echo` and approve the exact snapshot. No Rust build or app restart is required. A provider with process execution permission cannot opt into unattended editable updates. Pin or roll back the package with the same workflow as any other daemon package.

The program runs with your OS user's privileges. **Review the adapter and the external tool as executable code.** A Rune translation step has no shell, arbitrary RPC, networking or filesystem bindings. That restriction does not sandbox the approved CLI. Saturn resolves a single program name from absolute entries in the daemon's path, fixes its canonical path at review and passes fixed arguments. Review changes in the executable itself through your normal software update process. An in-place replacement at the same path is outside the package checksum.

The child starts in the user's home with a restricted environment. The adapter receives the chat's working directory in a typed event. Never use a prompt, repository setting, answer, model ID or tool result to construct a shell command. `providers.launch` is required for the driver. `providers.mcp` additionally exposes the session's MCP server descriptor. Saturn keeps its authentication token out of the descriptor. Only add the `mcp` capability when you forward the descriptor to the intended session.

The plugin receives message text and the selected files necessary to do the work. Do not retain prompts, raw frames, credentials or answers in adapter state. Only emit safe, user-facing text. Treat questions, tool output and provider errors as untrusted display data. A provider's own process can access local files according to its OS permissions. “Ask” relies on that provider honoring its approval protocol.

## Adapter contract v1

The manifest declares `api = 1`, its ID, display name, version and grants. `[entry].provider` names one Rune source file. In `[provider]` set `protocol = 1`, `program`, optional arrays `args` and `env`, and `framing` of `jsonrpc` or `jsonl`. The available `capabilities` are `models`, `preflight`, `effort`, `images`, `interrupt`, `steer`, `resume`, `approvals`, `questions`, `usage`, `mcp`, `compact`, `auto` and `full`. Omit unsupported features. All adapters must honor Ask mode. The first protocol version is chat-only.

If the CLI caches account information across turns, set `reuse_delay_ms` to the cache lifetime plus a small margin. The optional value accepts 1–60,000 milliseconds and requires both `resume` and `preflight`. During this interval the next idle turn opens a fresh process with the confirmed remote session ID. Omit the field for normal connection reuse.

Export `pub fn step(state, event)`. Return `[state, operations]` with an object and an array. A fresh probe and each new connection start with `#{}`. Keep only the IDs, stages and small records needed to translate the next event. Use `provider::get(object, key, fallback)` for absent or null fields, `provider::present(value)` for a null check and `provider::describe(value)` for bounded JSON text as a Result. Use [the Vibe adapter](../packages/rune/mistral-vibe/vibe.rn) for a complete JSON-RPC example.

| Input `kind` | Fields and expected behavior |
| --- | --- |
| `check` | Return zero operations. Both the install path and the offline harness validate this step and the initial operations for a simulated open and any model probe. |
| `probe` | `cwd`, `refresh`. A separate discovery connection must eventually emit `catalog` or `error`. |
| `open` | `cwd`, `access`, `model`, `effort`, `session`, `mcp`. An empty session means new. Configure the requested settings and verify identity before `ready`. The MCP descriptor is nullable. |
| `preflight` | Optional before a new turn. Receives `id` and `hasImages` only. Verify the provider still accepts the requested model and credentials before releasing the prompt. |
| `send`, `steer` | `id`, `text`, `images` with `path` and `mime`. A steer belongs to the active turn. Reject stale or ambiguous targets. |
| `interrupt`, `compact` | Stop the active turn or compact the session, then acknowledge completion. |
| `answer` | The adapter's original `id`, `decision` of `allow`, `always` or `deny`, and nullable `answers` keyed by question ID with arrays of strings. |
| `message` | A JSON-lines child's parsed `message`. |
| `reply` | A matched JSON-RPC `key`, `result` and `error`. |
| `notify`, `request` | JSON-RPC `method` and `params`. Server requests also carry an opaque `id` to use for a response. |

| Output `kind` | Operation |
| --- | --- |
| `write` | Write `message` to a JSON-lines child. |
| `call`, `notify` | Send `method` and `params` to a JSON-RPC child. A call needs a correlation `key`. Saturn assigns wire IDs. |
| `respond`, `reject` | Answer a server request by its opaque `id` with `result` or a method-not-found error. This receipt is separate from the user's permission decision. |
| `catalog` | Return `models` containing unique `id` values and optional `label`, `efforts` and `images`. Optional `message` explains setup problems. |
| `ready` | Optional display `model`, exact `modelId` and the provider `session`. Saturn remembers the resolved default alias and rejects an ID different from the one requested. Resumable providers must return the original session ID on resume. |
| `prepared` | Release a queued turn after preflight by its exact `id`. Errors, cancellation, a different ID or a 20-second timeout stop the connection without delivering the held prompt. |
| `delta` | Append `text` to a turn-local `id`, optionally with `reasoning: true`. |
| `item` | Upsert an assistant, reasoning, tool or notice `item` as defined in the [chat schema](../crates/saturn-base/src/protocol.rs). The adapter cannot manufacture user messages or refer to private image IDs. |
| `ask`, `answered` | Submit `approval` with `id`, `title`, `detail` and optional `questions`. Saturn assigns a fresh UI ID. Settle the original `id` only when acknowledged. |
| `context`, `model` | Publish context tokens `used` and `limit`, or a model `label`. |
| `usage`, `limits` | Report the turn's incremental `used` token counts, or account `windows` containing `label`, `used` as a percentage and an optional `resetsAt` in milliseconds or RFC 3339. Each `limits` event replaces the previous snapshot. Set `overageEnabled` to a boolean if confirmed, omit it or send `null` when unknown. An empty `windows` array with no overage setting clears the report. |
| `notice`, `finish`, `error` | Show a `message`, finish one turn with optional `error`, or close the connection with a safe `message`. |

State is limited to 256 KiB. One callback can produce at most 1,024 operations. The VM gets one million instructions and a 64 MiB Rune allocation budget per step. JSON frames have a 16 MiB ceiling. There are at most 64 outstanding calls and 64 server requests. Native allocations and compiler work are outside the Rune budget. Discovery, opening, protocol calls, writes and interrupt acknowledgements have separate deadlines. A stopped process or invalid frame does not cause an automatic retry.

### Verify an adapter offline

`saturn provider check` checks local candidate source for an external package and the installed snapshot for a bundled one. It simulates opening a chat and, for providers declaring `models`, a catalog probe. `--cases FILE` also replays an array of `{"event": …, "expect": […]}` rows. The expected array must match the complete operation list. State carries across rows until the next `probe` or `open`. Keep files under 64 KiB with at most 128 rows and no real credentials. See [the executable example](../examples/rune/provider-tests/line-chat.json).

Protocol checks are separate from live tests. From a source checkout, run the daemon and adapter suites, then exercise the actual Vibe server in a temporary home. The Python harness requires `websockets`, the native test dependencies and a release of Mistral Vibe. Its synthetic model and subscription servers run on loopback. Test traffic does not use a customer account. When `vibe-acp` is installed next to the app server it tests switching in both directions.

```sh
cargo test --locked -p saturn-daemon -p saturn-rune --test providers
cargo build --locked -p saturn-daemon -p saturn-cli
cd prototypes/rune
cargo build --locked --bin saturn-rune-demo
python3 -B bench/vibe.py --vibe "$(command -v vibe-app-server)" --ui target/debug/saturn-rune-demo
```

The manual **Native Saturn** CI run uses a private Python environment with `mistral-vibe==3.2.9` for the same check. It includes a rapid account change, a resumed session, consent, account limits and the Rune model picker. Keep that version and the cache interval under review when changing the supported server.

An upgrade keeps the current turn attached to its original code. The next turn uses the new approved version. Uninstalling retains the original identity. Reusing an ID does not grant access to the old chats. Restore the original code and directory, find the retained identity in `saturn package list` and review `saturn package install my.echo --reconnect ID` before confirming it. Reading the local transcript works while the provider is absent.
