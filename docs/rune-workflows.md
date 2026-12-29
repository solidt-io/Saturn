# Headless workflows

Saturn runs workflows on the machine that owns the session. A workflow is a list of typed, named actions declared in Rune. The daemon records a complete plan and one dispatch ID per step before starting work. A second window can observe the same run. Closing either window has no effect on its jobs or approvals.

The [standard package](../packages/rune/orchestration/) ships two definitions. Each is a normal API 1 package. They can run with Tasks disabled and without a personal `init.rn`.

| Workflow | Input | Default steps |
| --- | --- | --- |
| `saturn.implement` | Prompt and session | Delegate to a child agent, run the first configured suite, then ask for a read-only review. If the project has no suites, the optional test is recorded as skipped. |
| `saturn.review-failure` | Prompt, session, failed test run and optional failure index | Capture the selected failure and current Git patch. Start a read-only reviewer in an independent worktree with the same patch. |

## Inspect and run

Choose an active session on the target machine. The CLI requires an explicit session for a new workflow. Ask the daemon for the current definitions and an execution preview.

```sh
saturn workflow list
saturn workflow preview saturn.implement --session "$session" \
  --prompt 'Use the shared HTTP client' --worktree
```

The preview returns the resolved steps, agents, models, suite names, access levels, current revision and a `preview` digest. A preview has no durable job ID and starts no work. Keep both the digest and revision to require exactly the previewed inputs. Use an identifier unique to this submission.

```sh
saturn workflow run saturn.implement --session "$session" \
  --prompt 'Use the shared HTTP client' --worktree \
  --revision "$revision" --preview-id "$preview" --request-id "$submission"
saturn workflow get "$run"
saturn workflow runs --session "$session"
```

If a launch reply is lost, repeat the same request with the same `--request-id`. The daemon returns the existing run, even after an upgrade. It rejects different inputs under that ID. A request without an ID is a new submission.

The implementation workflow uses the parent checkout by default. `--worktree` makes an independent checkout at the parent's current Git commit. It starts clean. The failure workflow additionally restores the captured uncommitted changes, including non-ignored untracked files. Review the patch in its preview before starting the reviewer. The worker's access is limited to the requested parent access. A read-only chat requires a supported chat driver.

```sh
saturn workflow preview saturn.review-failure --session "$session" \
  --test-run "$test" --failure-index 0 --prompt 'Explain this failure'
```

Failure indices start at zero. Omit the index for a run without structured failures. Only failed or errored runs from the selected session are accepted. A changed patch invalidates the approval digest. A changing checkout during validation invalidates the evidence. Git capture fails explicitly on patches over 2 MiB or more than 256 untracked files. Without a Git repository, an ordinary shared-checkout workflow can run and records no Git evidence.

## Extend the standard package

The [team-lint example](../examples/rune/extensions/team-lint/) moves review before the main test and inserts a named lint check. It requires a suite called `lint` in the project's Saturn configuration. Copy the example directory into the local Saturn configuration directory under `extensions/team-lint`. The default root is `~/.config/saturn` or `$SATURN_HOME/config` when overridden.

```sh
saturn package install team-lint --editable
saturn package install team-lint --editable --approve "$approval"
saturn workflow list
```

Inspect the first command's requested grants and checksum before using its `approval` value in the second command. Editable installations permit subsequent changes to the Rune source. Changes to manifests, migration files, identities or grants require a new package decision.

```rust
pub fn setup() {
    let flow = workflows::extend("saturn.implement");
    flow.move_before("review", "test");
    flow.insert_before("test", "team.lint", "checks.lint");
}
```

The active order is now implement → review → lint → test. Changing a local file affects future runs after a stable save. `saturn workflow reload` checks editable packages on demand. A syntax error, removed anchor or incompatible replacement keeps the last valid combination and returns diagnostics. `saturn workflow list` includes the source package, version, file and line for every applied declaration.

To rerun the selected suite before reviewing a failure, a package with `workflows.extend` and `tests.run` may declare the following setup. This continues to review a reproduced failure and retains its failed report. Starting any further test still requires the live grant.

```rust
pub fn setup() {
    let flow = workflows::extend("saturn.review-failure");
    flow.insert_before("review", "team.retry", "tests.selected");
    flow.configure("team.retry", "on_failure", "continue");
}
```

Disable the extension to return to the current upstream order. This removes its future declarations. To remove an entire definition, first disable extensions referring to that definition. Preview the package operation and supply its hash to confirm.

```sh
saturn package disable team-lint
saturn package disable team-lint --approve "$approval"
```

## Preview a package upgrade

Run `saturn package upgrade orchestration` to inspect a release's manifest, checksum and grant changes. After reviewing it, authorize registration in a temporary generation to see the resulting order. The preview runs trusted setup code. It leaves installations, active runs and databases unchanged.

```sh
saturn workflow preview-upgrade orchestration --approve "$approval"
saturn package upgrade orchestration --approve "$approval"
```

The approval must match the package operation, candidate code and current profile. Include `--editable` on each command if it formed part of the package upgrade preview. A failed composition reports the file and line of the conflicting declaration. Refresh the package preview after resolving the conflict. Disabling an extension restores the current base for new runs.

## Public Rune API 1

Use `entry.workflows = "workflows.rn"` in `plugin.toml`. Registration runs once per profile composition. It cannot dispatch an agent, issue RPCs, inspect a session or read a file. The host resolves all base definitions before extensions in dependency order. Workflow and step IDs use ASCII letters, numbers, underscores, dots and hyphens and begin with a letter or digit.

| Call | Meaning |
| --- | --- |
| `workflows::define(id, label)` | Create a workflow. Requires `workflows.define`. |
| `workflows::extend(id)` | Modify a published workflow. Requires `workflows.extend`. |
| `flow.input("failure")` | Require an explicit failed-run selection. The default input is `"prompt"`. Only the defining package sets the input. |
| `flow.isolate()` | Require a fresh Git worktree. Only the defining package can require this. |
| `flow.step(id, action)` | Append a step with the action's required grant. |
| `flow.requires(id, earlier)` | Declare a required earlier output. Missing, disabled, skipped or later prerequisites block dispatch. |
| `flow.optional(id)` | Allow this package's step to be disabled. |
| `flow.insert_before(anchor, id, action)`, `flow.insert_after(anchor, id, action)` | Insert a new ID at a stable anchor. |
| `flow.move_before(id, anchor)`, `flow.move_after(id, anchor)` | Reorder independently of the dependency list. |
| `flow.replace(id, action)` | Keep the step ID and graph. The replacement needs compatible inputs and outputs. |
| `flow.configure(id, key, value)` | Set a validated option. The configuring package needs the action grant too. |
| `flow.disable(id)` | Remove an optional step. Its ID remains reserved for this composition. |

| Action | Input → output | Capability | Options |
| --- | --- | --- | --- |
| `agents.delegate` | prompt → change | `agents.delegate` | `agent`, `model`, `instructions` |
| `agents.review` | change → review | `agents.delegate` | `agent`, `model`, `instructions`. Read-only access is enforced by Rust. |
| `tests.first` | checkout → testReport | `tests.run` | `on_failure`, either `stop` or `continue` |
| `checks.<suite>` | checkout → testReport | `tests.run` | `on_failure` |
| `tests.selected` | checkout → testReport | `tests.run` | Requires failure input. `on_failure` defaults to `stop`. |
| `workers.enqueue` | prompt → workerReport | `agents.delegate` | `machine`, `sameCommit` as `"true"` or `"false"`, `instructions`. Requires a separate current worker grant on the root chat. |

The default local agent follows the parent agent and model. A session without an agent uses an installed chat-capable agent. A configured test refers to a named Saturn suite. Rune cannot supply a shell command. The daemon pins the test and agent definition digests and checks them again at dispatch.

Setup limits are 64 KiB of source per script, 50,000 VM steps, a 1 MiB Rune allocation budget and 128 KiB of captured declaration data. A workflow supports up to 32 steps and 256 edits. The daemon starts at most 32 active runs and enforces a single active workflow per checkout. The VM shares process memory. Install only trusted code.

## RPC and recovery

These methods require owner access to the daemon. The mobile Hub forwarding list excludes them. Responses for `workflows.preview` and `workflows.run` come from the same resolver used by the CLI.

| Method | Arguments | Result |
| --- | --- | --- |
| `workflows.list`, `workflows.reload` | `{}` | `{revision, workflows, error}` |
| `workflows.preview`, `workflows.run` | `{id, sessionId, prompt, requestId?, revision?, previewId?, worktree?, testRunId?, failureIndex?}` | Pinned workflow, targets and selected context. The run response also contains `runId` and step `dispatchId` values. |
| `workflows.previewUpgrade` | Approved `packages.apply` parameters | Prospective catalog plus `changes` containing the old and new step IDs per affected flow. A fresh installation gets its persistent identity only on activation. |
| `workflows.get` | `{runId}` | Snapshot, captured patch, step statuses, results and child IDs. |
| `workflows.runs` | `{sessionId}` | 100 most recent summaries for this session, without prompts or patches. |
| `workflows.cancel`, `workflows.resume` | `{runId}` | Updated snapshot. |

`workflows.changed` carries `revision` and any diagnostic. `workflows.runChanged` carries `runId`, `sessionId`, `version`, `index` and `status`. Fetch the snapshot on reconnect. A running run keeps its original handlers, arguments and order. The daemon rechecks the installation identity, current grants, session, checkout and target definitions before each new effect.

- `waiting` means the child agent needs attention. Open its chat using the step's dispatch ID. Approvals remain available after disabling the package.
- `paused` means a future step lost authorization. Restore the original grants and use `saturn workflow resume "$run"`. An unrelated installation under the same name cannot inherit the run.
- `uncertain` means the daemon cannot confirm the prior action's outcome. Resume observes that exact dispatch only. A missing result never causes a second launch.
- `saturn workflow cancel "$run"` prevents later steps and cancels pending queue entries. Stopping a child already dispatched requires a separate explicit request.

A Hub worker saves the dispatch ID before starting a fresh checkout. After an interrupted acknowledgement the owner can call `workers.reconcile` with `{parent, job}`. The Hub verifies the original machine identity, project, agent and model before looking up that ID. Older peers can launch once without receipt support. A missing receipt leaves the outcome unresolved and requires manual inspection.

See the [composition tests](../crates/saturn-rune/src/workflows/tests.rs) and [daemon integration tests](../crates/saturn-daemon/tests/workflows.rs) for executable examples.
