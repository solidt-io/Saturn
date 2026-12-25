import { configurePlacement, placement } from "../chatPlacement.ts";
import { Resources } from "./Resources.tsx";
import { HubSettingsPane } from "./Hub.tsx";
import { For, Show, createSignal } from "solid-js";
import type { Hello, SyncPart } from "@saturn/protocol";
import type { Conn } from "../state.ts";
import { addBack, attempt, callOn, setSt, st, toast } from "../state.ts";
import { ICONS, machineIcon, setMachineIcon } from "../machines.ts";
import { prefs } from "../prefs.ts";
import { PARTS, syncNow, syncStatus, syncing } from "../sync.ts";
import { confirmSheet } from "../ui/Confirm.tsx";
import { agoText } from "../format.ts";
import { Icon } from "../ui/Icon.tsx";
import { Row as FormRow, Toggle, set } from "./ThreadPane.tsx";
import { openSettings } from "./SettingsView.tsx";

interface Row {
  name: string;
  where: string;
  conn: Conn;
  cpu: number | null;
  error: string | null;
  version: string | null;
  here: boolean;
}

const STATE: Record<Conn, string> = { open: "Connected", connecting: "Connecting…", closed: "Offline" };

/** The version with the commit of an installed build, so two builds of the same version tell apart. */
function versionOf(h: Hello | null | undefined): string | null {
  if (!h) return null;
  return h.commit ? `${h.version} (${h.commit.slice(0, 7)})` : h.version;
}

function rows(): Row[] {
  const here: Row = {
    name: st.hello?.machine ?? "saturnd",
    where: "This machine",
    conn: st.conn,
    cpu: st.usage?.machine.cpu ?? null,
    error: null,
    version: versionOf(st.hello),
    here: true,
  };
  return [
    here,
    ...Object.values(st.machines).map((m) => ({
      name: m.name,
      where: m.url,
      conn: m.conn,
      cpu: m.conn === "open" ? (m.usage?.machine.cpu ?? null) : null,
      error: m.error,
      version: versionOf(m.hello),
      here: false,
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

async function remove(name: string): Promise<void> {
  const yes = await confirmSheet({
    title: `Remove ${name}?`,
    body: `Saturn stops showing ${name} and deletes the token it saved for it. Nothing on ${name} changes.`,
    ok: "Remove",
    danger: true,
  });
  if (!yes) return;
  if (await attempt(callOn(null, "machines.remove", { name }))) {
    if (prefs().sync_to.includes(name)) set({ sync_to: prefs().sync_to.filter((n) => n !== name) });
    toast(`Removed ${name}`);
  }
}

/** Every machine with its state and icon, and how to add one. */
function ChatPlacement(p: { machine: string | null; name: string }) {
  const policy = () => placement(p.machine);
  return (
    <div class="chat-placement">
      <label>
        <Toggle label={p.name + " Always on"} checked={policy().alwaysOn} onChange={alwaysOn => configurePlacement(p.machine, {alwaysOn})} />
        Always on
      </label>
      <label>
        <Toggle label={p.name + " Auto chats"} checked={policy().enabled} onChange={enabled => configurePlacement(p.machine, {enabled})} />
        Auto chats
      </label>
      <Show when={policy().enabled} fallback={<span class="muted">Manual selection only</span>}>
        <label>Chats
          <select aria-label={p.name + " automatic chat limit"} value={policy().limit}
            onChange={e => configurePlacement(p.machine, {limit:Number(e.currentTarget.value)})}>
            <For each={Array.from({length:32}, (_, i) => i + 1)}>{n => <option value={n}>{n}</option>}</For>
          </select>
        </label>
        <label>CPU below
          <select aria-label={p.name + " automatic CPU ceiling"} value={policy().maxCpu ?? 0}
            onChange={e => configurePlacement(p.machine, {maxCpu:Number(e.currentTarget.value) || null})}>
            <option value="0">Any</option>
            <For each={[50,60,70,80,85,90,95,100]}>{n => <option value={n}>{n}%</option>}</For>
          </select>
        </label>
        <label>Free RAM
          <select aria-label={p.name + " automatic minimum memory"} value={policy().minFreeMiB}
            onChange={e => configurePlacement(p.machine, {minFreeMiB:Number(e.currentTarget.value)})}>
            <option value="0">Any</option>
            <For each={[1,2,4,8,16,32,64]}>{n => <option value={n * 1024}>{n} GiB</option>}</For>
          </select>
        </label>
      </Show>
    </div>
  );
}

export function MachineList(p: { manage?: boolean }) {
  const mine = () => versionOf(st.hello);
  const other = (v: string | null) => !!v && !!mine() && v !== mine();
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
                  <div class="machine-where">
                    {r.where}
                    <Show when={r.version}> · Saturn {r.version}</Show>
                  </div>
                </div>
                <Show when={other(r.version)}>
                  <span class="chip warn" title={`This machine runs Saturn ${mine()}. Update both to the same build under Updates.`}>
                    Other version
                  </span>
                </Show>
                <span class="machine-state">
                  <span class={`dot conn conn-${r.conn}`} aria-hidden="true" />
                  {STATE[r.conn]}
                  <Show when={r.cpu !== null}> · {r.cpu!.toFixed(0)}% CPU</Show>
                </span>
                <Show when={p.manage && !r.here && st.configured.includes(r.name)}>
                  <button class="icon-btn" onClick={() => void remove(r.name)} aria-label={`Remove ${r.name}`} title="Remove">
                    <Icon name="trash" size={14} />
                  </button>
                </Show>
              </div>
              <Show when={p.manage}><ChatPlacement machine={r.here ? null : r.name} name={r.name} /></Show>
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
    </>
  );
}

function AddMachine() {
  const [name, setName] = createSignal("");
  const [url, setUrl] = createSignal("");
  const [token, setToken] = createSignal("");
  const [mutual, setMutual] = createSignal(true);
  const [busy, setBusy] = createSignal(false);
  const add = async (e: SubmitEvent) => {
    e.preventDefault();
    setBusy(true);
    const n = name().trim().toLowerCase();
    const ok = await attempt(callOn(null, "machines.add", { name: name(), url: url(), token: token() }));
    const back = ok && mutual() ? await addBack(url().trim(), token().trim()).then(() => null, (e: Error) => e.message) : null;
    setBusy(false);
    if (!ok) return;
    if (back) toast(`Added ${n}, but ${n} cannot see this machine: ${back}`, "error");
    else toast(mutual() ? `Added ${n}, and ${n} sees this machine too` : `Added ${n}`);
    setName("");
    setUrl("");
    setToken("");
  };
  return (
    <form class="group add-machine" onSubmit={(e) => void add(e)} aria-label="Add a machine">
      <FormRow label="Name" hint="How it shows in the sidebar.">
        <input value={name()} onInput={(e) => setName(e.currentTarget.value)} placeholder="odin" aria-label="Machine name" required />
      </FormRow>
      <FormRow label="Address" hint="Where its saturnd listens.">
        <input value={url()} onInput={(e) => setUrl(e.currentTarget.value)} placeholder="ws://odin:7318" aria-label="Address" required />
      </FormRow>
      <FormRow label="Token" hint="Run saturn token on that machine.">
        <input type="password" value={token()} onInput={(e) => setToken(e.currentTarget.value)} aria-label="Token" autocomplete="off" required />
      </FormRow>
      <FormRow label="Both ways" hint="Adds this machine on the other one too, with this machine's token.">
        <Toggle label="Both ways" checked={mutual()} onChange={setMutual} />
      </FormRow>
      <div class="form-row form-actions">
        <span class="hint">The token is saved next to config.toml, readable only by you.</span>
        <button class="btn primary" type="submit" disabled={busy() || !name().trim() || !url().trim() || !token().trim()}>
          Add machine
        </button>
      </div>
    </form>
  );
}

function SyncSection() {
  const remotes = () => Object.keys(st.machines).sort();
  const toggle = <T extends string>(list: T[], v: T, on: boolean): T[] => (on ? [...new Set([...list, v])] : list.filter((x) => x !== v));
  const can = () => prefs().sync_parts.length && prefs().sync_to.some((n) => st.machines[n]?.conn === "open");
  return (
    <>
      <h2 class="label">Sync</h2>
      <div class="group">
        <For each={PARTS}>
          {(x) => (
            <FormRow label={x.label} hint={x.hint}>
              <Toggle
                label={`Sync ${x.label}`}
                checked={prefs().sync_parts.includes(x.id)}
                onChange={(on) => set({ sync_parts: toggle<SyncPart>(prefs().sync_parts, x.id, on) })}
              />
            </FormRow>
          )}
        </For>
      </div>
      <div class="group">
        <For each={remotes()} fallback={<div class="group-row muted">Add a machine above to sync with it.</div>}>
          {(n) => (
            <div class="form-row">
              <span class="form-label">
                <span>
                  {machineIcon(n)} {n}
                </span>
                <Show when={syncStatus()[n]}>
                  {(s) => (
                    <small classList={{ "sync-bad": !s().ok }}>
                      {s().text} · {agoText(s().at)}
                    </small>
                  )}
                </Show>
              </span>
              <span class="form-ctl">
                <Toggle label={`Sync to ${n}`} checked={prefs().sync_to.includes(n)} onChange={(on) => set({ sync_to: toggle(prefs().sync_to, n, on) })} />
              </span>
            </div>
          )}
        </For>
        <FormRow label="Keep in sync" hint="Send each change here to the machines above a moment later.">
          <Toggle label="Keep in sync" checked={prefs().sync_auto} onChange={(on) => set({ sync_auto: on })} />
        </FormRow>
        <div class="form-row form-actions">
          <span class="hint">Copies from this machine to the others. Plugin files are added or replaced, never deleted.</span>
          <button class="btn" disabled={!can() || syncing()} onClick={() => void syncNow()}>
            <Icon name="sync" size={13} /> {syncing() ? "Syncing…" : "Sync now"}
          </button>
        </div>
      </div>
    </>
  );
}

export function EnvironmentsPane() {
  return (
    <>
      <p class="hint">Mark machines that normally stay powered on as Always on. Auto chats allows placement while connected. These desktop preferences do not control power.</p>
      <MachineList manage />
      <Resources />
      <HubSettingsPane />
      <h2 class="label">Add a machine</h2>
      <AddMachine />
      <SyncSection />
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
          <button
            class="btn"
            onClick={() => {
              close();
              openSettings("environments");
            }}
          >
            Environments…
          </button>
          <button class="btn primary" onClick={close}>
            Done
          </button>
        </div>
      </div>
    </div>
  );
}
