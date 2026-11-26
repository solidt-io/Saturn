import { For, Show, createSignal } from "solid-js";
import type { Conn } from "../state.ts";
import { setSt, st } from "../state.ts";
import { ICONS, machineIcon, setMachineIcon } from "../machines.ts";

interface Row {
  name: string;
  where: string;
  conn: Conn;
  cpu: number | null;
  error: string | null;
}

const STATE: Record<Conn, string> = { open: "Connected", connecting: "Connecting…", closed: "Offline" };

function rows(): Row[] {
  const here: Row = {
    name: st.hello?.machine ?? "saturnd",
    where: "This machine",
    conn: st.conn,
    cpu: st.usage?.machine.cpu ?? null,
    error: null,
  };
  return [
    here,
    ...Object.values(st.machines).map((m) => ({
      name: m.name,
      where: m.url,
      conn: m.conn,
      cpu: m.conn === "open" ? (m.usage?.machine.cpu ?? null) : null,
      error: m.error,
    })),
  ];
}

function IconPicker(p: { name: string; done: () => void }) {
  const pick = (icon: string) => {
    setMachineIcon(p.name, icon);
    p.done();
  };
  return (
    <div class="icon-pick" role="group" aria-label={`Icon for ${p.name}`}>
      <For each={ICONS}>
        {(i) => (
          <button classList={{ "icon-choice": true, on: machineIcon(p.name) === i }} onClick={() => pick(i)} aria-label={i}>
            {i}
          </button>
        )}
      </For>
      <input
        class="icon-own"
        placeholder="Other"
        aria-label="Any emoji"
        maxLength={8}
        onKeyDown={(e) => {
          const v = e.currentTarget.value.trim();
          if (e.key === "Enter" && v) pick(v);
        }}
      />
      <button class="btn plain small" onClick={() => pick("")}>
        Reset
      </button>
    </div>
  );
}

/** Every machine with its state and icon, and how to add one. */
export function MachineList() {
  const [editing, setEditing] = createSignal<string | null>(null);
  return (
    <>
      <div class="group">
        <For each={rows()}>
          {(r) => (
            <div class="machine-row">
              <div class="machine-line">
                <button
                  class="machine-icon"
                  onClick={() => setEditing(editing() === r.name ? null : r.name)}
                  aria-label={`Change icon for ${r.name}`}
                  aria-expanded={editing() === r.name}
                >
                  {machineIcon(r.name)}
                </button>
                <div class="grow">
                  <div class="machine-title">{r.name}</div>
                  <div class="machine-where">{r.where}</div>
                </div>
                <span class="machine-state">
                  <span class={`dot conn conn-${r.conn}`} aria-hidden="true" />
                  {STATE[r.conn]}
                  <Show when={r.cpu !== null}> · {r.cpu!.toFixed(0)}% CPU</Show>
                </span>
              </div>
              <Show when={r.error && r.conn !== "open"}>
                <div class="machine-error">{r.error}</div>
              </Show>
              <Show when={editing() === r.name}>
                <IconPicker name={r.name} done={() => setEditing(null)} />
              </Show>
            </div>
          )}
        </For>
      </div>
      <p class="hint">
        Add a machine to config.toml with a copy of its token, which saturnd keeps in <span class="mono">~/.local/state/saturn/token</span> on that machine.
      </p>
      <pre class="machines-example">{`[machines.odin]\nurl = "ws://odin:7318"\ntoken_file = "~/.config/saturn/odin.token"\nicon = "🛰️"`}</pre>
    </>
  );
}

export function MachinesSheet() {
  const close = () => setSt("machinesOpen", false);
  return (
    <div class="overlay top" onClick={(e) => e.target === e.currentTarget && close()}>
      <div class="modal machines-sheet" role="dialog" aria-modal="true" aria-labelledby="machines-h">
        <h2 id="machines-h">Machines</h2>
        <p class="modal-sub">Sessions from every machine show in the sidebar. Click an icon to change it.</p>
        <MachineList />
        <div class="modal-actions">
          <button class="btn primary" onClick={close}>
            Done
          </button>
        </div>
      </div>
    </div>
  );
}
