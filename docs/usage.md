# Usage

Plan limits, machine load, token and cost records.

## Usage

The Usage page and `saturn status` show plan limits for supported providers, plus CPU, RAM, load and running agents on the machine:

| Provider | Source | Limits |
| --- | --- | --- |
| Claude Code | Local signed-in CLI via `get_usage` and live rate-limit events | Reported windows, including model-specific limits |
| Codex | Local `codex app-server` via `account/rateLimits/read` and updates, asked once per [extra Codex account](agents.md#more-than-one-codex-account) | Reported windows |
| Antigravity | `agy -p /usage`, so agy must be signed in | per model group |
| Mistral Vibe | `MISTRAL_API_KEY`, `~/.vibe/.env` or the `ai.mistral.vibe` keyring entry | month |
| Grok | `GROK_AUTH` or `~/.grok/auth.json` | credits |
| Cursor | `CURSOR_AUTH_TOKEN` or `CURSOR_API_KEY` | month |
| OpenCode Go | `~/.local/share/opencode/auth.json` or `OPENCODE_API_KEY` | per window |

Sign in with the vendor CLI on each environment. Claude Code and Codex handle their own credentials. Saturn asks them for usage metadata without sending a prompt. An unavailable or incompatible CLI may report no limits. Other providers may use `secret-tool` to read keyring entries.

On a paired phone, open **Machines › Usage** on the desired machine. The selected period and model apply to recorded activity. Plan limits show the latest available windows for the whole account. Hub connections use the existing socket.

For JSON on one environment, run `saturn usage limits`, `saturn usage tokens` or `saturn usage cost`. The latter two group records by UTC day, provider and model. They default to today in UTC. For an inclusive range use e.g. `saturn usage cost --since 2026-12-01 --until 2026-12-14`. CLI and mobile use reported costs and bundled reference rates. Custom price overrides apply only on the desktop where you set them.

On **Usage › Agents**, filter by environment, provider, session or model. Select today, 24 hours, 7 days, 30 days or 90 days. The 24-hour view includes the current partial hour and 23 previous hourly buckets. The other views use local calendar days. With focus outside a form, press **C** for cost, **T** for tokens or **L** for limits. **Ctrl+Shift+1** through **4** select 24 hours, 7 days, 30 days and 90 days respectively. Cache savings estimate the difference between regular and cached input rates. Missing rates are marked separately. Switch the chart between processed tokens and estimated cost. Cache hit is the fraction of total input served from cache. Codex estimates for supported models use [standard short-context rates](https://developers.openai.com/api/docs/pricing/) from December 2026 with 30-minute cache writes. They omit speed and long-context adjustments. Model prices override USD rates per million tokens on this desktop. Reset removes the override. Unpriced records count towards activity and are flagged separately. A single user turn can produce several records across models or tool calls. Estimates cover recorded Saturn chat turns on responding machines, exclude outside CLI history and do not represent subscription invoices.

