import { For, Show, createSignal } from "solid-js";
import type { PlanUsage, ResetOutcome } from "@saturn/protocol";
import { callOn, st } from "../state.ts";
import { confirmSheet } from "../ui/Confirm.tsx";

type Report = PlanUsage & { machine: string | null };
const messages: Record<ResetOutcome, string> = {
  reset: "Reset applied.",
  nothingToReset: "No eligible allowance to reset. No credit was used.",
  noCredit: "No reset credits are available.",
  alreadyRedeemed: "This credit was already redeemed.",
};

export function BankedResets(p: { reports: Report[] }) {
  const [busy, setBusy] = createSignal("");
  const [notice, setNotice] = createSignal("");
  const host = (r: Report) => r.machine ?? st.hello?.machine ?? "This machine";

  async function redeem(r: Report) {
    const { provider, accountKey, machine } = r;
    const count = r.resetCredits?.count;
    if (busy() || !count || !accountKey) return;
    const label = r.label + " · " + host(r);
    const ok = await confirmSheet({
      title: "Use a reset credit?",
      body: `Use one of ${count} banked resets for ${label}? This applies to the eligible limits on this account, not just the selected window. It cannot be undone.`,
      ok: "Use credit",
    });
    if (!ok) return;
    setBusy(accountKey);
    setNotice("");
    try {
      const result = await callOn(machine, "usage.redeem", { provider, accountKey, count });
      setNotice(label + " · " + messages[result.outcome] + (result.refreshed ? "" : " Refresh to check the latest limits."));
    } catch (e) {
      setNotice(label + " · " + (e instanceof Error ? e.message : "Reset not confirmed. Refresh limits."));
    } finally {
      setBusy("");
    }
  }

  return <>
    <For each={p.reports.filter(r => !r.error && r.resetCredits?.count)}>{r =>
      <div class="q-panel banked-reset">
        <b>{r.label}</b>
        <span>{r.resetCredits!.count} banked reset{r.resetCredits!.count === 1 ? "" : "s"}</span>
        <span class="muted small">{host(r)}
          <Show when={r.resetCredits!.expiresAt}>{at => " · Next expiry " + new Date(at()).toLocaleString()}</Show>
        </span>
        <Show when={r.accountKey} fallback={<span class="muted small">Verify account in Codex to redeem</span>}>
          <button class="btn small" disabled={!!busy()} onClick={() => void redeem(r)}>
            {busy() === r.accountKey ? "Redeeming…" : "Redeem reset"}
          </button>
        </Show>
      </div>
    }</For>
    <Show when={notice()}><div role="status" class="hint">{notice()}</div></Show>
  </>;
}
