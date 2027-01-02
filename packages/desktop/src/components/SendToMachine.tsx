import { For, Show, createMemo, createResource, createSignal, onCleanup, onMount } from "solid-js";
import type { ChatItem, Session } from "@saturn/protocol";
import { defaultModel } from "../favorites.ts";
import { agentsOf, callOn, connOf, machineName, machineOf, openSession, setSt, st, toast } from "../state.ts";
import { prepareSnapshot, copySnapshot, release } from "../gitTransfer.ts";
import { repoKey } from "../groups.ts";
import { excerpts, handoffText, type Excerpt } from "../sideChat.ts";
import { MessageSelection } from "./ChatHandoff.tsx";

interface Source {
  machine: string | null;
  session?: Session;
  messages: Excerpt[];
  status: string;
}

const [source, review] = createSignal<Source>();

function prepare(s: Source) {
  if (!s.messages.length) return toast("No saved text is available for this chat.", "error");
  review(s);
}

export function sendSaved(machine: string, id: string, copy: {at: number; items: ChatItem[]}) {
  prepare({machine, session: st.sessions[id], messages: excerpts(copy.items), status: "Hub copy · " + new Date(copy.at).toLocaleString()});
}

export async function sendToMachine(session: Session) {
  const id = session.id;
  const machine = machineOf(id);
  const online = connOf(id) === "open";
  const chat = online ? await callOn(machine, "chat.get", {id}).catch(() => null) : null;
  const items = excerpts(chat?.items ?? []);
  if (items.length) {
    prepare({machine, session, messages:items, status: chat?.busy || !chat?.ready ? "In progress · response may be incomplete" : "Conversation snapshot"});
    return;
  }
  const cached = excerpts(st.chats[id]?.items ?? []);
  if (cached.length) {
    prepare({machine, session, messages:cached, status:"Last visible messages · may be incomplete"});
    return;
  }
  const copy = machine && await callOn(null, "hub.history.read", {name:machine, session:id}).catch(() => null);
  if (machine && copy) sendSaved(machine, id, copy);
  else toast("No chat text available. Reconnect the source and open the conversation first.", "error");
}

export function SendToMachine() {
  return <Show keyed when={source()}>{s => <Transfer source={s} />}</Show>;
}

function Transfer(p: {source: Source}) {
  const src = p.source;
  let dialog!: HTMLDialogElement;
  const [busy, setBusy] = createSignal(false);
  const [error, setError] = createSignal("");
  const [checked, setChecked] = createSignal(src.messages.map(() => true));
  const [task, setTask] = createSignal("Continue this conversation. Check the destination checkout before making changes and ask about any missing work.");
  const [id, setId] = createSignal("");
  const [agent, setAgent] = createSignal("");
  const [base, setBase] = createSignal("");
  const projects = createMemo(() => st.projects.filter(project =>
    machineOf(project.id) !== src.machine && connOf(project.id) === "open"));
  const origin = st.projects.find(x => x.id === src.session?.projectId)?.repos.find(r => r.name === src.session?.repo)?.remote;
  const match = (project: typeof st.projects[number]) => origin && project.repos.find(r => r.remote && repoKey(r.remote) === repoKey(origin));
  const [include, setInclude] = createSignal(true);
  const [prepared, setPrepared] = createSignal<Awaited<ReturnType<typeof prepareSnapshot>>>();
  const [status, setStatus] = createSignal("");
  const discard = () => {
    const active = prepared();
    if (active) void release(active.route.from, active.snapshot.token);
    setPrepared(undefined);
  };
  onCleanup(discard);
  const destination = () => projects().find(project => project.id === id());
  const repo = () => destination() && (match(destination()!) || destination()!.repos[0]);
  const canSync = () => !!src.session && !!destination() && !!match(destination()!) && connOf(src.session.id) === "open";
  const agents = () => agentsOf(id()).filter(a => a.chat && a.installed !== false);
  const chosen = () => agents().find(a => a.name === agent()) ??
    agents().find(a => a.name === src.session?.agent) ?? agents()[0];
  const [refs] = createResource(() => destination()?.id, async pid => {
    const data = await callOn(machineOf(pid), "projects.branches", {id:pid, repo:repo()?.name}).catch(() => null);
    return {pid, data};
  });
  const branches = () => refs()?.pid === id() ? refs()?.data?.branches ?? [] : [];
  const selectedBase = () => base() || (branches().includes(src.session?.branch ?? "") ? src.session!.branch! : refs()?.data?.default || refs()?.data?.current || "");
  const selected = () => src.messages.filter((_,i) => checked()[i]);
  const ready = () => destination() && chosen() && branches().includes(selectedBase()) && selected().length && task().trim() && !busy();
  const close = () => { if (!busy()) review(undefined); };
  onMount(() => dialog.showModal());

  async function send() {
    if (!ready()) return;
    const dest = destination()!;
    const host = machineOf(dest.id);
    const branch = selectedBase();
    const selectedRepo = repo()!.name;
    const sync = include() && canSync();
    const active = prepared();
    if (active && (!sync || active.route.to !== host || active.route.project !== dest.id || active.route.repo !== selectedRepo || active.route.branch !== branch)) {
      discard();
      setError("Connection or destination changed. Review the transfer again.");
      return;
    }
    const name = machineName(dest.id);
    const def = chosen()!;
    const model = src.session?.agent === def.name && def.models.includes(src.session.model ?? "") ? src.session.model! : defaultModel(def);
    setBusy(true);
    setError("");
    try {
      if (sync && !active) {
        setStatus("Preparing Git snapshot…");
        setPrepared(await prepareSnapshot({from:src.machine, to:host, project:dest.id, repo:selectedRepo, branch, id:src.session!.id}));
        return;
      }
      if (active) {
        setStatus("Transferring Git objects…");
        await copySnapshot(active.route, active.snapshot, n => setStatus("Sending " + n + "%"));
      }
      setStatus("Starting chat…");
      const session = await callOn(host, "compose.start", {
        projectId: dest.id, agent:def.name, model, view:"chat", access:"ask", worktree:true, repo:selectedRepo, base:active?.snapshot.tip ?? branch,
        prompt: handoffText(task(), selected(), src.session?.branch ?? null, "conversation"),
      });
      setSt("sessions", session.id, session);
      review(undefined);
      openSession(session.id);
      toast("Continued on " + name + " in a new chat.");
    } catch (e) {
      setError((e as Error).message + (status() === "Starting chat…" ? " Check " + name + " before retrying to avoid starting a duplicate." : ""));
    } finally { setBusy(false); }
  }

  return (
    <dialog ref={dialog} class="modal wide chat-handoff machine-transfer" aria-label="Send to machine"
      onCancel={e => {e.preventDefault(); close();}}>
      <h2>Send to machine</h2>
      <p class="modal-sub">{src.machine ?? st.hello?.machine} · {src.status}</p>
      <p class="hint">Starts a separate chat in a new worktree with Ask first. The original can keep running. Selected messages travel as text. Terminals and running processes stay on the source.</p>
      <div class="transfer-fields" inert={busy()}>
        <label>Destination
          <select aria-label="Destination" value={id()} onChange={e => {
            discard(); setInclude(true); setError("");
            setId(e.currentTarget.value);
            setBase("");
            setAgent("");
          }}>
            <option value="">Choose machine and project</option>
            <For each={projects()}>{project =>
              <option value={project.id}>{machineName(project.id)} · {project.name}{match(project) ? " · Same repository" : ""}</option>
            }</For>
          </select>
        </label>
        <Show when={destination()}>
          <label>Agent
            <select aria-label="Agent" value={chosen()?.name ?? ""} onChange={e => setAgent(e.currentTarget.value)}>
              <For each={agents()}>{a => <option value={a.name}>{a.name}</option>}</For>
            </select>
          </label>
          <label>{canSync() && include() ? "Compare with" : "Start from"}
            <select aria-label="Start from" value={selectedBase()} onChange={e => { discard(); setBase(e.currentTarget.value); }}>
              <For each={branches()}>{b => <option value={b}>{b}</option>}</For>
            </select>
          </label>
        </Show>
      </div>
      <Show when={!projects().length}><p class="hint">Connect another machine and add a Git project there first.</p></Show>
      <Show when={destination()}>
        <p class="hint">{repo()?.path}</p>
        <Show when={canSync()} fallback={<p class="hint">Text only. Git sync requires an online source and the same repository origin.</p>}>
          <label><input type="checkbox" disabled={busy()} checked={include()} onChange={e => {discard(); setInclude(e.currentTarget.checked);}} /> Include Git history and working files</label>
          <Show when={include()}>
            <p class="hint">Uses the source revision. Includes non-ignored new files and local edits, even in a shared checkout. Check for secrets. Ignored untracked files and submodule contents stay behind.</p>
          </Show>
        </Show>
        <Show when={prepared()}>{a => (
          <div class="sync-review">
            <strong>{a().snapshot.dirty ? "Saturn sync: work in progress" : "Clean checkout"} · {a().snapshot.tip.slice(0,10)} · {(a().snapshot.size / 1048576).toFixed(2)} MiB</strong>
            <p>{a().snapshot.common ? "Changes since " + a().snapshot.common!.slice(0,10) : "No shared base found. Sending full reachable history. Only working changes listed."} · {a().snapshot.count} paths</p>
            <pre>{a().snapshot.files.join("\n")}</pre>
            <Show when={a().snapshot.count > a().snapshot.files.length}>Showing the first 500 paths.</Show>
            <button class="linkish" disabled={busy()} onClick={discard}>Discard snapshot</button>
          </div>
        )}</Show>
        <Show when={!agents().length || (!refs.loading && !branches().length)}>
          <p role="alert">This project needs an installed chat agent and an available Git branch.</p>
        </Show>
      </Show>
      <label class="field">Next instruction
        <textarea disabled={busy()} rows={2} value={task()} onInput={e => setTask(e.currentTarget.value)} />
      </label>
      <MessageSelection messages={src.messages} checked={checked()} setChecked={next => {if (!busy()) setChecked(next);}} />
      <Show when={error()}><p role="alert">{error()}</p></Show>
      <div class="modal-actions">
        <button class="btn" disabled={busy()} onClick={close}>Cancel</button>
        <button class="btn primary" disabled={!ready()} onClick={() => void send()}>{busy() ? status() : include() && canSync() && !prepared() ? "Review Git snapshot" : "Send and open chat"}</button>
      </div>
    </dialog>
  );
}
