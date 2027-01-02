import { For, Show, createResource, createSignal, onMount } from "solid-js";
import { Portal } from "solid-js/web";
import type { Session } from "@saturn/protocol";
import { callOn, connOf, machineName, openSession, st } from "../state.ts";
import { Icon } from "../ui/Icon.tsx";
import { Terminal } from "./Terminal.tsx";

interface Shell {
  session: Session;
  name: string;
  via?: { hub: string | null; name: string };
}

const active = (s:Session) => s.view === "terminal" && s.status !== "exited" && !s.archived;

async function discover() {
  const hubs = [null, ...Object.keys(st.machines)].filter(hub => (hub ? st.machines[hub]?.conn : st.conn) === "open");
  const groups = await Promise.all(hubs.map(async hub => {
    const envs = await callOn(hub, "hub.environments", {}).catch(() => []);
    return (await Promise.all(envs.filter(e => e.online).map(async ({name}) => {
      const sessions = await callOn(hub,"hub.call",{name,method:"sessions.list",params:{}}).catch(() => []) as Session[];
      return sessions.filter(active).map(session => ({session, name, via:{hub,name}}));
    }))).flat();
  }));
  return groups.flat();
}

export function RunningTerminals(props: { rail?: boolean }) {
  const [open, setOpen] = createSignal(false);
  return <>
    <button class={props.rail ? "nav-rail-btn" : "icon-btn"} title="Running terminals" aria-label="Running terminals" onClick={() => setOpen(true)}>
      <Icon name="terminal" size={15} />
    </button>
    <Show when={open()}><Portal><Picker close={() => setOpen(false)} /></Portal></Show>
  </>;
}

function Picker(p:{close:()=>void}) {
  let dialog!: HTMLDialogElement;
  const [remote,{refetch}] = createResource(discover);
  const [selected, select] = createSignal<Shell>();
  const entries = () => {
    const seen = new Map<string,Shell>();
    for (const session of Object.values(st.sessions)) {
      if (active(session) && connOf(session.id) === "open") seen.set(session.id,{session,name:machineName(session.id)});
    }
    for (const entry of remote() ?? []) if (!seen.has(entry.session.id)) seen.set(entry.session.id,entry);
    return [...seen.values()].sort((a,b) => b.session.lastActivity - a.session.lastActivity);
  };
  onMount(() => dialog.showModal());
  return <dialog class="modal running-terminals" classList={{connected:!!selected()}} ref={dialog} aria-label="Running terminals"
    onCancel={e => {e.preventDefault(); p.close();}}>
    <div class="section-head">
      <h2>{selected() ? selected()!.name + " · " + selected()!.session.title : "Running terminals"}</h2>
      <Show when={!selected()}><button class="linkish" onClick={() => void refetch()}>Refresh</button></Show>
      <button class="btn small" onClick={p.close}>{selected() ? "Detach" : "Close"}</button>
    </div>
    <Show keyed when={selected()} fallback={<>
      <p class="hint">Reconnect to a running terminal. Other connected clients share the same shell and input.</p>
      <For each={entries()} fallback={<p class="muted">{remote.loading ? "Checking environments…" : "No running terminals found."}</p>}>
        {entry => <button class="ns-item ns-desc" onClick={() => {
          if (entry.via) select(entry);
          else { p.close(); openSession(entry.session.id); }
        }}>
          <span><b>{entry.name} · {entry.session.title}</b><span class="muted small mono">{entry.session.cwd}</span></span>
          <span class="muted small">{entry.via ? "via " + (entry.via.hub ?? st.hello?.machine ?? "Hub") : "Direct"}</span>
        </button>}
      </For>
    </>}>
      {entry => <div class="remote-shell"><Terminal id={entry.session.id} via={entry.via} visible focused /></div>}
    </Show>
  </dialog>;
}
