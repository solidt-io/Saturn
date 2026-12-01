import { For, Show, createMemo, createResource, createSignal } from "solid-js";
import type { WorktreeInfo, Worktrees } from "@saturn/protocol";
import { attempt, callOn, machineName, st, toast } from "../state.ts";
import { agoText, shortPath } from "../format.ts";
import { machineIcon } from "../machines.ts";
import { Segmented } from "../ui/Segmented.tsx";
import { Row, Toggle } from "./ThreadPane.tsx";

const IDLE = ["0", "3", "7", "14", "30"] as const;

/** Why the cleanup leaves a worktree, or what it will do with it. */
function verdict(w: WorktreeInfo, rules: Worktrees): { text: string; tone: "" | "ok" | "warn" } {
  if (w.sessions)
    return {
      text: `${w.sessions} open ${w.sessions === 1 ? "session" : "sessions"}`,
      tone: "",
    };
  if (w.dirty) return { text: "Uncommitted changes", tone: "warn" };
  if (w.merged) return { text: "Merged · goes with its branch", tone: "ok" };
  if (rules.idleDays && Date.now() - w.lastActivity >= rules.idleDays * 86_400_000) return { text: "Idle · goes, branch stays", tone: "ok" };
  return { text: "Unmerged work", tone: "" };
}

export function WorktreesPane() {
  const machines = createMemo(() => [null, ...Object.keys(st.machines).filter((m) => st.machines[m]?.conn === "open")]);
  const [machine, setMachine] = createSignal<string | null>(null);
  const [data, { mutate, refetch }] = createResource(machine, (m) => callOn(m, "worktrees.list", {}), { initialValue: undefined });
  const [busy, setBusy] = createSignal(false);
  const name = (p: string) => st.projects.find((x) => x.id === p)?.name ?? p;
  const home = () => (machine() ? st.machines[machine()!]?.hello?.home : st.hello?.home);

  const set = async (patch: { cleanup?: boolean; idleDays?: number }) => {
    const r = await attempt(callOn(machine(), "worktrees.set", patch));
    if (r) mutate(r);
  };
  const clean = async () => {
    setBusy(true);
    const r = await attempt(callOn(machine(), "worktrees.clean", {}));
    setBusy(false);
    if (!r) return;
    toast(r.removed.length ? `Removed ${r.removed.length} ${r.removed.length === 1 ? "worktree" : "worktrees"}` : "Nothing to remove");
    void refetch();
  };

  return (
    <>
      <Show when={machines().length > 1}>
        <Segmented<string>
          label="Machine"
          value={machine() ?? ""}
          onChange={(v) => setMachine(v || null)}
          options={machines().map((m) => ({
            id: m ?? "",
            label: `${machineIcon(m ?? st.hello?.machine)} ${m ?? machineName(null)}`,
          }))}
        />
      </Show>
      <h2 class="label">Cleanup</h2>
      <div class="group">
        <Show when={data()} fallback={<p class="group-note">{data.error ? String(data.error.message ?? data.error) : "Loading…"}</p>}>
          {(d) => (
            <>
              <Row
                label="Remove worktrees by themselves"
                hint="Every hour and when a session is archived. Only worktrees Saturn made, with no open session and nothing uncommitted."
              >
                <Toggle label="Remove worktrees by themselves" checked={d().cleanup} onChange={(on) => void set({ cleanup: on })} />
              </Row>
              <Row
                label="Also when idle for"
                hint="A merged branch goes at once. An unmerged one keeps its branch, so the worktree can come back when its session is opened."
              >
                <Segmented<string>
                  label="Also when idle for"
                  value={String(d().idleDays)}
                  onChange={(v) => void set({ idleDays: Number(v) })}
                  options={IDLE.map((v) => ({
                    id: v,
                    label: v === "0" ? "Never" : `${v} days`,
                  }))}
                />
              </Row>
              <Row label="Clean up now" hint="Runs the same rules at once, also with the automatic cleanup off.">
                <button class="btn small" disabled={busy()} onClick={() => void clean()}>
                  {busy() ? "Cleaning…" : "Clean up now"}
                </button>
              </Row>
            </>
          )}
        </Show>
      </div>
      <h2 class="label">Worktrees</h2>
      <div class="group">
        <For each={data()?.list ?? []} fallback={<p class="group-note">{data() ? "Saturn has no worktrees here." : ""}</p>}>
          {(w) => {
            const v = () => verdict(w, data()!);
            return (
              <div class="group-row provider-row">
                <div class="grow">
                  <div class="provider-name">
                    {name(w.projectId)} · <span class="mono">{w.branch ?? "detached"}</span>
                  </div>
                  <div class="provider-sub mono" title={w.path}>
                    {shortPath(w.path, home())} · {agoText(w.lastActivity)}
                  </div>
                </div>
                <span
                  classList={{
                    chip: true,
                    ok: v().tone === "ok",
                    warn: v().tone === "warn",
                  }}
                >
                  {v().text}
                </span>
              </div>
            );
          }}
        </For>
      </div>
      <p class="hint">
        Set under <span class="mono">[worktrees]</span> in config.toml as <span class="mono">cleanup</span> and <span class="mono">idle_days</span>.
      </p>
    </>
  );
}
