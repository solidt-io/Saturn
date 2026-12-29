# Usage

Plan limits, machine load, token and cost records.

## Usage

The Usage page and `saturn status` show plan limits for supported providers, plus CPU, RAM, load and running agents on the machine:

| Provider | Source | Limits |
| --- | --- | --- |
| Claude Code | Local signed-in CLI via `get_usage` and live rate-limit events | Reported windows, including model-specific limits |
| Codex | Local `codex app-server` via `account/rateLimits/read` and updates, asked once per [extra Codex account](agents.md#more-than-one-codex-account) | Reported windows |
| Antigravity | `agy -p /usage`, so agy must be signed in | per model group |
| Mistral Vibe provider package | Signed-in Vibe app-server session on the host | Month, week and reported pay-as-you-go setting |
| Mistral API and Vibe CLI probe | `MISTRAL_API_KEY`, `~/.vibe/.env` or the `ai.mistral.vibe` keyring entry | month |
| Grok | `GROK_AUTH` or `~/.grok/auth.json` | credits |
| Cursor | `CURSOR_AUTH_TOKEN` or `CURSOR_API_KEY` | month |
| OpenCode Go | `~/.local/share/opencode/auth.json` or `OPENCODE_API_KEY` | per window |

Sign in with the vendor CLI on each environment. Claude Code and Codex handle their own credentials. Saturn asks them for usage metadata without sending a prompt. An unavailable or incompatible CLI may report no limits. Other providers may use `secret-tool` to read keyring entries.

A chat using an installed [provider](rune-providers.md) has a plan button above the composer when the adapter supports usage. It shows current account windows separately from the model context. Select it to open the corresponding machine and provider in **Usage**. Editing a draft or changing tabs never sends a request to the model. The composer reads cached data with `usage.get` and `cachedOnly: true`. Opening the dashboard or refreshing it can query signed-in provider tools.

A live provider update replaces all of that provider’s previous budget windows. A missing budget removes the previous snapshot, including its billing setting. Live snapshots expire after five minutes. **Pay-as-you-go on** reflects a provider report that extra usage may be billed. **Off** requires an explicit false value. **Unknown** means a budget arrived without the setting. The interface shows **No plan limits reported** when no budget was provided. Window percentages may exceed 100. Remaining capacity stops at zero. Once a window has reset, the previous percentage is no longer shown as current.

On a paired phone, open **Machines › Usage** on the desired machine. The selected period and model apply to recorded activity. Plan limits show the latest available windows for the whole account. Hub connections use the existing socket.

For JSON on one environment, run `saturn usage limits`, `saturn usage tokens` or `saturn usage cost`. The latter two group records by UTC day, provider and model. They default to today in UTC. For an inclusive range use e.g. `saturn usage cost --since 2026-12-01 --until 2026-12-14`. CLI and mobile use reported costs and bundled reference rates. Custom price overrides apply only on the desktop where you set them.

On **Usage › Agents**, filter by environment, provider, session or model. Select today, 24 hours, 7 days, 30 days or 90 days. The 24-hour view includes the current partial hour and 23 previous hourly buckets. The other views use local calendar days. With focus outside a form, press **C** for cost, **T** for tokens or **L** for limits. **Ctrl+Shift+1** through **4** select 24 hours, 7 days, 30 days and 90 days respectively. Cache savings estimate the difference between regular and cached input rates. Missing rates are marked separately. Switch the chart between processed tokens and estimated cost. Cache hit is the fraction of total input served from cache. Codex estimates for supported models use [standard short-context rates](https://developers.openai.com/api/docs/pricing/) from December 2026 with 30-minute cache writes. They omit speed and long-context adjustments. Model prices override USD rates per million tokens on this desktop. Reset removes the override. Unpriced records count towards activity and are flagged separately. A single user turn can produce several records across models or tool calls. Estimates cover recorded Saturn chat turns on responding machines, exclude outside CLI history and do not represent subscription invoices.


## Read the numbers

Open **Cost breakdown** for provider totals and each model's exact input, output, cached input and cache write counts. Saturn keeps an amount reported by the provider as a subtotal. It can split a rate estimate by token type only when a price table is available. If a provider priced only part of a group, Saturn shows the reported subtotal together with the number of unpriced records. An explicit local price override recalculates all records for that model. A dash means no price was available.

The CLI's `usage cost` report keeps the existing daily and total fields. `costBreakdown.reported` identifies the number of priced records and their reported USD subtotal. `costBreakdown.estimated` counts the records priced from the bundled table and splits their USD cost by token type. `costUsd` includes both groups and is null when no price is available.

`usage limits` includes a status for each plan and window. Valid windows remain visible even if another window failed. An expired or unavailable window has `remaining: null`. `providerSnapshot: true` identifies a complete provider budget. The optional `overageEnabled` field preserves the distinction between an unknown setting and an explicit false value.

## Verification

Run the [native usage fixture](../prototypes/rune/bench/usage.py) with `python3 -B bench/usage.py --no-snapshots` from `prototypes/rune` after building the desktop binary. It uses two loopback machines and private Xvfb with deterministic account data. It covers shared account detection, identical session ids on separate machines, a stale reply racing a newer event, model price overrides, five time periods, keyboard shortcuts and all three compute history spans. The [Vibe integration](../prototypes/rune/bench/vibe.py) separately exercises the packaged provider with a loopback model. The shared [accounting](../crates/saturn-base/src/meter.rs), [daemon](../crates/saturn-daemon/src/core/meter.rs) and [CLI](../crates/saturn-cli/src/usage.rs) have deterministic tests for stale budgets, partial amounts and missing data.
