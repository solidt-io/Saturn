import { canCapture, openSnapshots, snap } from "../snapshots.ts";
import {useImageSend} from "./HeldSend.tsx";
import { promptMenu } from "./PromptMenu.tsx";
import { defaultModel } from "../favorites.ts";
import {draftKey,draftInfo,updateDraft,emptyDraft} from "../newThreadDrafts.ts";
import { readText,persist,recover } from "../composerRecovery.ts";
import { PromptStash } from "./PromptStash.tsx";
import { confirmSheet } from "../ui/Confirm.tsx";
import { lazy } from "solid-js";
const RichPrompt = lazy(() => import("./RichPrompt.tsx"));
import { chooseDestination, placement, recordPlacement } from "../chatPlacement.ts";
import { withThreads, threadDrag, droppedThreads } from "../threadLinks.ts";
import { attach } from "../editors.ts";
import { AccessPicker, effectiveAccess } from "./AccessPicker.tsx";
import { For, Show, createEffect, createMemo, createSignal, on, onCleanup, onMount } from "solid-js";
import { DEFAULT_ACCESS } from "@saturn/protocol";
import type { Access, Attachment, Effort, Project, SessionView } from "@saturn/protocol";
import { activeSession, agentsOf, attempt, call, callOn, connOf, currentProject, machineName, machineOf, openSession, setSt, st, toast } from "../state.ts";
import type { ComposerSeed } from "../state.ts";
import { pasteAtCaret, IMAGE_TYPES, PendingStrip, usePending } from "./Images.tsx";
import { FileChips, usePendingFiles } from "./Files.tsx";
import { Segmented } from "../ui/Segmented.tsx";
import { Popover } from "../ui/Popover.tsx";
import { prefs } from "../prefs.ts";
import { ModelPicker, effortOptions, listedModel } from "./ModelPicker.tsx";
import { groupProjects } from "../groups.ts";
import { machineIcon } from "../machines.ts";

const LAST_KEY = "saturn.composer";

export const ACCESS: { value: Access; label: string; title: string }[] = [
  {
    value: "readonly", label: "Read only", title: "Discuss without editing files.",
  },
  {
    value: "ask",
    label: "Ask first",
    title: "Works in the checkout and asks before anything else.",
  },
  {
    value: "auto",
    label: "Auto",
    title: "The agent's own reviewer approves safe actions and blocks risky ones; you are only asked when it is unsure.",
  },
  {
    value: "full",
    label: "Full access",
    title: "Runs commands and edits files without asking.",
  },
];

/** What a new session starts with: the last selection, or the defaults fixed in Settings › Thread. */
export function remembered(): {
  agent: string;
  model: string;
  effort?: Effort | null;
  view?: SessionView;
} | null {
  const p = prefs();
  if (p.new_session === "fixed" && p.default_agent) return { agent: p.default_agent, model: p.default_model, view: p.default_view };
  try {
    return JSON.parse(localStorage.getItem(LAST_KEY) ?? "null");
  } catch {
    return null;
  }
}

function Icon(p: { d: string; size?: number }) {
  return (
    <svg
      width={p.size ?? 14}
      height={p.size ?? 14}
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      stroke-width="1.9"
      stroke-linecap="round"
      stroke-linejoin="round"
      aria-hidden="true"
    >
      <path d={p.d} />
    </svg>
  );
}

const ICONS = {
  chevron: "m6 9 6 6 6-6",
  branch: "M6 3v12M18 9a3 3 0 1 0 0-6 3 3 0 0 0 0 6ZM6 21a3 3 0 1 0 0-6 3 3 0 0 0 0 6ZM18 9a9 9 0 0 1-9 9",
  folder: "M3 7a2 2 0 0 1 2-2h4l2 2h8a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2Z",
  attach: "m21.44 11.05-9.19 9.19a6 6 0 0 1-8.49-8.49l8.57-8.57A4 4 0 1 1 18 8.84l-8.59 8.57a2 2 0 0 1-2.83-2.83l8.49-8.48",
  image: "M3 6a2 2 0 0 1 2-2h14a2 2 0 0 1 2 2v12a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2ZM9 11a2 2 0 1 0 0-4 2 2 0 0 0 0 4ZM21 16l-5.5-5.5L5 20",
  send: "M12 19V5M5 12l7-7 7 7",
  check: "m5 12 5 5 9-10",
  close: "M6 6l12 12M18 6 6 18",
  layers: "m12 3 9 5-9 5-9-5ZM3 13l9 5 9-5",
};

/** "new" gives the session a worktree and branch of its own; "branch" works on a chosen branch, in the checkout when it is the one checked out. */
type Workspace = "new" | "branch";

export function Composer() {
  const cur = activeSession();
  const last = remembered();
  const seed: ComposerSeed | null = st.seed ? JSON.parse(JSON.stringify(st.seed)) : null;
  const sideChat = !!seed?.workspaceId && st.sessions[seed.workspaceId]?.view === "chat";
  const [projectId, setProjectId] = createSignal(seed?.projectId ?? currentProject()?.id ?? "");
  const [workspace, setWorkspace] = createSignal<Workspace>(seed?.workspaceId || seed?.branch ? "branch" : "new");
  const [branch, setBranch] = createSignal(seed?.branch ?? "");
  const [base, setBase] = createSignal("");
  const [current, setCurrent] = createSignal<string | null>(null);
  const [git, setGit] = createSignal(true);
  const [legacy, setLegacy] = createSignal(false);
  const [extra, setExtra] = createSignal<Attachment[]>(seed?.attachments ?? []);
  const [branches, setBranches] = createSignal<string[]>([]);
  const [bq, setBq] = createSignal("");
  // Uninstalled agents stay pickable: the binary may live on a PATH the daemon does not see.
  const agents = createMemo(() => agentsOf(projectId()).filter(a=>!sideChat || a.chat === "codex" || a.chat === "claude" || a.chat === "pi").sort((a, b) => Number(b.installed !== false) - Number(a.installed !== false)));
  const [agent, setAgent] = createSignal(seed?.agent ?? last?.agent ?? agents()[0]?.name ?? "claude");
  const [model, setModel] = createSignal(seed?.agent ? (seed.model ?? "") : (last?.model ?? ""));
  const [selectedEffort, setEffort] = createSignal<Effort | null>(seed?.agent ? null : (last?.effort ?? null));
  const draftId = () => draftKey(projectId(),seed?.workspaceId);
  const seeded = !!seed?.prompt || !!seed?.attachments.length;
  const [prompt, setPrompt] = createSignal(seeded ? seed?.prompt ?? "" : readText(draftId()));
  let submitted = false;
  const [restoring,setRestoring]=createSignal(false);

  let generation=0;
  function saveDraft(){
    if(seeded || !projectId() || restoring() || submitted)return;
    const id=draftId();
    const files=docs.list(),pics=images.list().map(({name,upload})=>({name,upload}));
    const count=files.length+pics.length;
    try{
      const old=draftInfo(id);
      updateDraft(id,prompt(),{agent:agent(),model:model(),time:Date.now(),plan:planning(),count});
      if(old?.count || count)void persist(id,{files,images:pics,queue:[]}).catch(()=>toast("Could not save draft attachments.","error"));
    }catch{toast("Could not save your new thread draft on this device.","error");}
  }
  async function loadDraft(){
    if(seeded || !projectId())return;
    const ticket=++generation;
    const id=draftId(),info=draftInfo(id);
    setPrompt(readText(id));
    setPlanning(!!info?.plan);
    setRestoring(!!info?.count);
    if(!info?.count)return;
    try{
      const saved=await recover(id);
      if(disposed || ticket!==generation)return;
      if(!saved)throw Error("Missing attachments");
      images.restore(saved.images);
      await docs.add(saved.files);
    }catch{
      if(!disposed && ticket===generation)toast("Could not restore the draft attachments.","error");
    }finally{if(ticket===generation)setRestoring(false);}
  }
  function changeProject(id:string){
    if(id===projectId())return;
    saveDraft();
    if(!seeded){images.clear();docs.clear();}
    setProjectId(id);
    void loadDraft();
    requestAnimationFrame(grow);
  }
  onMount(()=>{
    void loadDraft();
    window.addEventListener("pagehide",saveDraft);
    onCleanup(()=>window.removeEventListener("pagehide",saveDraft));
  });
  onCleanup(saveDraft);
  const sent = () => {
    submitted = true;
    if(!seeded){
      try{updateDraft(draftId(),"");}catch{toast("Could not clear the saved draft.","error");}
      void persist(draftId(),emptyDraft()).catch(()=>toast("Could not clear saved attachments.","error"));
    }
    setSt("composer",false);
  };
  const [view, setView] = createSignal<SessionView>(seed?.workspaceId || prefs().new_session !== "fixed" ? "chat" : last?.view ?? "chat");
  const [access, setAccess] = createSignal<Access>(sideChat ? "readonly" : DEFAULT_ACCESS);
  const images = usePending(edit => setPrompt(edit));
  const intake=useImageSend(images);
  const preparing=intake.preparing;
  const docs = usePendingFiles();
  let picker!: HTMLInputElement;
  const [rich, setRich] = createSignal(false);
  const toggleRich = () => {
    if (!setRich(v => !v)) requestAnimationFrame(() => { ta.focus(); grow(); });
  };
  let ta!: HTMLTextAreaElement;
  const [preview, setPreview] = createSignal("");
  const [busy, setBusy] = createSignal(false);
  const [attachFails, setAttachFails] = createSignal(false);
  const [dragging, setDragging] = createSignal(false);

  const agentDef = createMemo(() => agents().find((a) => a.name === agent()));
  const effort = () => {
    const selected = selectedEffort();
    return selected && effortOptions(agentDef()?.chat, model(), agentDef()?.efforts).includes(selected) ? selected : null;
  };
  const project = createMemo(() => st.projects.find((p) => p.id === projectId()));
  const groups = createMemo(() => groupProjects(st.projects, machineOf));
  const group = createMemo(() => groups().find((g) => g.projects.some((p) => p.id === projectId())));
  /** One project per machine: the repo can be added twice on one machine, but it runs in the same place. */
  const envs = createMemo(() => {
    const seen = new Map<string, Project>();
    for (const p of group()?.projects ?? []) {
      const m = machineOf(p.id) ?? "";
      if (!seen.has(m) || p.id === projectId()) seen.set(m, p);
    }
    return [...seen.values()];
  });
  const pickGroup = (key: string) => {
    const g = groups().find((x) => x.key === key);
    if (!g) return;
    const here = machineOf(projectId());
    changeProject((g.projects.find((p) => machineOf(p.id) === here) ?? g.projects[0]).id);
  };
  const [planning,setPlanning]=createSignal(false);
  const canPlan=()=>!sideChat && asChat() && agentDef()?.chat!=="acp";
  const asChat = () => view() === "chat" && !!agentDef()?.chat;
  const remember = !seed || seed.useProjectPlacement;
  const preference = () => "saturn.autoChat." + group()?.key;
  const modes = [
    {id:"online", label:"Automatic", hint:"Balance across available online machines"},
    {id:"always", label:"Always on only", hint:"Balance only across machines that normally stay on"},
  ] as const;
  const [auto, setAuto] = createSignal<"online" | "always" | null>(null);
  const modeName = () => modes.find(m => m.id === auto())?.label;
  createEffect(on(() => group()?.key, () => {
    try {
      const mode = remember && localStorage.getItem(preference());
      setAuto(mode === "online" || mode === "always" ? mode : null);
    }
    catch { setAuto(null); }
  }));
  const canBalance = () => !seed?.workspaceId && asChat() && workspace() === "new" && !legacy();
  const automatic = () => auto() !== null && canBalance();
  const hosts = () => envs().filter(p => {
    const policy = placement(machineOf(p.id));
    return policy.enabled && connOf(p.id) === "open" && (auto() !== "always" || policy.alwaysOn);
  });
  let disposed = false;
  onCleanup(() => { disposed = true; });
  const close = () => setSt("composer", false);

  // The chat view shows images to the agent itself; anything else, or any file for a CLI, goes as a path.
  const addFiles = (files: File[]) => {
    const pics = asChat() ? files.filter((f) => IMAGE_TYPES.includes(f.type)) : [];
    if (pics.length) {
      const ticket=generation;
      void intake.add(pics,()=>!disposed && ticket===generation);
    }
    const rest = files.filter((f) => !pics.includes(f));
    if (rest.length) void docs.add(rest);
  };

  const lastFailed = createMemo(() => {
    if (!cur || cur.projectId !== projectId()) return null;
    return (st.runs[cur.id] ?? []).find((r) => r.status === "failed" || r.status === "error") ?? null;
  });

  const attachments = (): Attachment[] => {
    const r = lastFailed();
    if (!attachFails() || !r) return extra();
    const lines = r.failures.map((f) => `${f.file ?? "?"}:${f.line ?? ""} ${f.name} — ${f.message}`.trim());
    return [
      ...extra(),
      {
        kind: "test",
        label: `${r.name}: ${r.failed} failed`,
        value: `${r.command} failed in ${r.cwd}\n${lines.join("\n")}`,
      },
    ];
  };

  // Agents load after the composer can open, so the first model is filled in once they arrive.
  createEffect(
    on(agentDef, (def) => {
      if (!def) return;
      if (!model() && def.models.length) setModel(defaultModel(def));
      else setModel(listedModel(def.models, model()));
    }),
  );
  // A project on another machine offers that machine's agents.
  createEffect(
    on(agents, (list) => {
      const a = list.find((x) => x.name === agent()) ?? list[0];
      if (!a || a.name === agent()) return;
      setAgent(a.name);
      setModel(defaultModel(a));
      setEffort(null);
    }),
  );
  const pick = (a: string, m: string) => {
    if (a !== agent() || m !== model()) setEffort(null);
    setAgent(a);
    setModel(m);
  };

  createEffect(
    on(projectId, async (pid) => {
      if (!pid) return;
      setBranches([]);
      setBase("");
      const r = await call("projects.branches", { id: pid }).catch(() => null);
      if (!r || pid !== projectId()) return;
      setBranches(r.branches);
      setCurrent(r.current);
      setBase(r.default ?? r.current ?? "");
      setLegacy(r.default === undefined);
      const isGit = !!r.current || r.branches.length > 0;
      setGit(isGit);
      if (!isGit) setWorkspace("branch");
      if (!branch() || seed?.projectId !== pid) setBranch(r.current ?? "");
    }),
  );

  const place = () => {
    if (workspace() === "new")
      return { label: "New worktree", hint: "A worktree and branch of its own, named from the prompt, so it never shares a folder with another session" };
    const b = branch().trim();
    if (!b || b === current()) return { label: "Current checkout", hint: "Works in the project's own folder, next to anything else working there" };
    if (branches().includes(b)) return { label: `Worktree · ${b}`, hint: `Works in a worktree on ${b}, so the checkout stays as it is` };
    return { label: `New worktree · ${b}`, hint: `Creates ${b} in a hidden worktree and runs the repo's setup` };
  };
  /** A saturnd from before `worktree` would ignore it and work in the checkout, so it gets a branch name it understands. */
  const legacyBranch = () => {
    const words =
      prompt()
        .toLowerCase()
        .match(/[a-z0-9]+/g) ?? [];
    const name = `saturn/${words.slice(0, 5).join("-").slice(0, 40).replace(/-+$/, "") || "session"}`;
    let b = name;
    for (let n = 2; branches().includes(b); n++) b = `${name}-${n}`;
    return b;
  };
  /** Sessions still open on the branch this one would work on, which would then share its folder. */
  const sharing = createMemo(() => {
    if (workspace() === "new") return [];
    const b = branch().trim() || current();
    return Object.values(st.sessions).filter((s) => s.projectId === projectId() && !s.archived && s.status !== "exited" && s.branch === b);
  });
  const shownBranches = createMemo(() => {
    const q = bq().trim().toLowerCase();
    return branches().filter((b) => !q || b.toLowerCase().includes(q));
  });
  const fresh = () => {
    const q = bq().trim();
    return q && !branches().includes(q) ? q : null;
  };

  createEffect(() => {
    const a = agent();
    const m = model();
    const pr = prompt();
    const att = attachments();
    const acc = effectiveAccess(agentDef()?.chat, access());
    const reasoning = effort();
    if (asChat()) return;
    const machine = machineOf(projectId());
    let stale = false;
    const timer = setTimeout(async () => {
      const r = await callOn(machine, "compose.preview", {
        agent: a,
        model: m,
        prompt: pr,
        attachments: att,
        access: acc,
        effort: reasoning ?? undefined,
      }).catch((e: Error) => ({ display: e.message }));
      if (!stale) setPreview(r.display);
    }, 120);
    onCleanup(() => {
      stale = true;
      clearTimeout(timer);
    });
  });

  const grow = () => {
    ta.style.height = "auto";
    ta.style.height = `${Math.min(ta.scrollHeight, 320)}px`;
  };
  onMount(() =>
    requestAnimationFrame(() => {
      grow();
      ta.focus();
      ta.setSelectionRange(ta.value.length, ta.value.length);
    }),
  );
  onCleanup(() => setSt("seed", null));

  // Create each worktree in turn so equal prompt-derived branch names cannot
  // race. Each agent starts working as soon as its own session is ready.
  type Target = {agent:string; model:string; effort:Effort|null};
  const [also,setAlso] = createSignal<Target[]>([]);
  const canCompare = () => canBalance() && !automatic() && git();
  const currentTarget = () => ({agent:agent(),model:model(),effort:effort()});
  const same = (a:Target,b:Target) => a.agent===b.agent && a.model===b.model && a.effort===b.effort;
  const duplicate = () => also().some(t=>same(t,currentTarget()));
  const targetName = (t:Target) => [t.agent, t.model||"default", t.effort].filter(Boolean).join(" · ");
  createEffect(on([projectId,canCompare],()=>setAlso([])));
  const ready = (recording = false) => !restoring() && !preparing() && !busy() && !duplicate() && (!automatic() || (!!base() && hosts().length > 0)) && !!agentDef() && (!sideChat || (asChat() && ["codex","claude","pi"].includes(agentDef()?.chat ?? ""))) && !!projectId() && (recording || !!prompt().trim() || (asChat() && images.list().length > 0) || docs.list().length > 0);
  const canRecord = () => asChat() && !sideChat && !planning() && !also().length && !snap.recording && !snap.working &&
    !prompt().trim() && !images.list().length && !docs.list().length && !extra().length;
  const start = async (recording = false) => {
    if (recording && !canRecord()) return;
    if(intake.hold(()=>[projectId(),generation,agent(),model(),effort(),view(),workspace(),branch(),base(),auto(),
      access(),planning(),also(),prompt(),docs.list(),attachFails(),extra()],()=>void start()))return;
    const plan=planning();
    if(plan && (!canPlan() || also().some(t=>agents().find(a=>a.name===t.agent)?.chat==="acp"))) return toast("Choose Claude, Codex or Pi chat for plan mode.","error");
    const imgs = asChat() ? images.uploads() : [];
    if (!ready(recording)) return;
    setBusy(true);
    const chosen = { agent: agent(), model: model(), effort: effort(), view: view() };
    const balance = automatic();
    const pref = preference();
    const request = {
      projectId: projectId(),
      ...(workspace() !== "new"
        ? { branch: branch().trim() || undefined }
        : legacy()
          ? { branch: legacyBranch() }
          : { worktree: true, base: base() || undefined }),
      agent: chosen.agent,
      model: chosen.model,
      effort: chosen.effort ?? undefined,
      prompt: prompt(),
      ...(recording ? {recordingDraft:true} : {}),
      attachments: attachments(),
      ...(imgs.length ? { images: imgs } : {}),
      view: asChat() ? "chat" as const : "terminal" as const,
      access: sideChat ? "readonly" as const : agentDef()?.chat ? effectiveAccess(agentDef()?.chat, access()) : undefined,
    };
    if (balance) {
      const destination = await attempt(chooseDestination(hosts(), chosen.agent, chosen.model, agentDef()!.chat!, base()));
      if (disposed || !destination) { setBusy(false); return; }
      request.projectId = destination;
    }
    if (sideChat || request.prompt.includes("saturn://thread/")) {
      const expanded = await attempt(withThreads(request.prompt, sideChat ? seed?.workspaceId : undefined));
      if (expanded === undefined || disposed || request.prompt !== prompt()) { setBusy(false); return; }
      request.prompt = expanded;
    }
    const comparisons = also();
    if (comparisons.length) {
      const targets = [chosen,...comparisons];
      if (!canCompare() || !targets.every(t=>agents().some(a=>a.name===t.agent && a.chat))) {
        setBusy(false);
        toast("Choose available chat models and a new worktree.","error");
        return;
      }
      const yes = await confirmSheet({
        title:"Start "+targets.length+" chats?",
        body: "Each model gets this prompt and its attachments in a separate worktree. Each run may incur charges. " +
          targets.map(targetName).join(", "),
        ok: "Start "+targets.length+" chats",
      });
      if (!yes || disposed) { setBusy(false); return; }
      for (const [index,target] of targets.entries()) {
        if (disposed) return;
        const driver = agents().find(a=>a.name===target.agent)?.chat;
        const started = driver && await attempt(docs.start({...request, agent:target.agent, model:target.model,
          effort:target.effort??undefined, access:effectiveAccess(driver,request.access??"ask")},()=>disposed,plan));
        if (!started) {
          // A retry must only dispatch targets that did not start.
          pick(target.agent,target.model);
          setEffort(target.effort);
          setAlso(targets.slice(index+1));
          setBusy(false);
          toast(index+" of "+targets.length+" chats started. The unsent models remain in the draft.","error");
          return;
        }
        setSt("sessions",started.id,started);
        if (!index) openSession(started.id);
      }
      setBusy(false);
      sent();
      toast(targets.length+" chats started in separate worktrees");
      return;
    }
    const s = await attempt(docs.start(request, () => disposed,plan));
    setBusy(false);
    if (!s) return;
    if (balance) {
      recordPlacement(request.projectId);
      toast("Chat started on " + machineName(request.projectId));
    }
    if (remember && canBalance()) {
      try {
        if (balance) localStorage.setItem(pref, auto()!);
        else localStorage.removeItem(pref);
      } catch {}
    }
    try {
      localStorage.setItem(LAST_KEY, JSON.stringify(chosen));
    } catch {}
    setSt("sessions", s.id, s);
    sent();
    if (seed?.workspaceId) attach(seed.workspaceId, s.id, seed.split);
    else openSession(s.id);
    if (recording) await openSnapshots(s.id);
  };

  const replaceDraft = (text:string) => {
    setPrompt(text);
    ta.focus();
    grow();
  };
  const openButton = (label:string) => ta.closest(".ns-card")?.querySelector<HTMLButtonElement>('button[aria-label="'+label+'"]')?.click();
  const menu = promptMenu("",()=>ta,()=>replaceDraft(ta.value),()=>[
    ...(canPlan()?[{id:"plan",detail:planning()?"Exit plan mode":"Plan before implementing",run:()=>setPlanning(v=>!v)}]:[]),
    {id:"model",detail:"Choose agent and model",run:()=>openButton("Agent and model")},
    {id:"attach",detail:"Attach files or images",run:()=>picker.click()},
    {id:"stash",detail:"Restore a saved prompt",run:()=>openButton("Prompt stash")},
    ...(agentDef()?.chat && !sideChat ? [{id:"access",detail:"Change approval mode",run:()=>openButton("Access")}] : []),
    ...(canCompare() ? [{id:"compare",detail:"Compare models in separate worktrees",run:()=>openButton("Compare models")}] : []),
  ],projectId);
  const files = (e: DragEvent) => [...(e.dataTransfer?.files ?? [])];

  return (
    <div class="overlay top" onPointerDown={(e) => e.target === e.currentTarget && close()}>
      <section class="sheet new-session" aria-labelledby="composer-h">
        <div class="sheet-head">
          <h1 id="composer-h">{seed?.workspaceId && seed.projectId === projectId() ? sideChat ? "New side chat" : "New chat tab" : "New thread"}</h1>
          <p class="muted small">{sideChat ? "A separate conversation. Use Handoff to share selected messages with the main chat." : asChat() ? "A chat with the agent. Its own CLI is one switch away." : `Starts ${agent()}'s own CLI in a terminal.`}</p>
          <button class="icon-btn sheet-close" onClick={close} aria-label="Close" title="Close (Esc)">
            <Icon d={ICONS.close} size={14} />
          </button>
        </div>
        <div class="ns-inner" inert={busy() || restoring()}>
          <div
            classList={{ "ns-card": true, dragging: dragging() }}
            onDragOver={(e) => {
              if (!e.dataTransfer?.types.some(t=>t==="Files" || t===threadDrag)) return;
              e.preventDefault();
              setDragging(true);
            }}
            onDragLeave={(e) => e.currentTarget === e.target && setDragging(false)}
            onDrop={(e) => {
              setDragging(false);
              const refs=droppedThreads(e.dataTransfer);
              if(refs){e.preventDefault();setPrompt(v=>(v?v+" ":"")+refs+" ");grow();return;}
              const f = files(e);
              if (!f.length) return;
              e.preventDefault();
              addFiles(f);
            }}
          >
            <Show when={images.list().length || docs.list().length || extra().length || lastFailed()}>
              <div class="ns-attached">
                <PendingStrip images={images} />
                <Show when={docs.list().length || extra().length || lastFailed()}>
                  <div class="chips">
                    <FileChips files={docs} />
                    <For each={extra()}>
                      {(a) => (
                        <button class="chip on" onClick={() => setExtra(extra().filter((x) => x !== a))} title={`${a.value}\nClick to remove`}>
                          ✓ {a.label} ×
                        </button>
                      )}
                    </For>
                    <Show when={lastFailed()}>
                      <button classList={{ chip: true, on: attachFails() }} onClick={() => setAttachFails(!attachFails())}>
                        {attachFails() ? "✓ " : "+ "}Attach failing {lastFailed()!.name} ({lastFailed()!.failed})
                      </button>
                    </Show>
                  </div>
                </Show>
              </div>
            </Show>

            <Show when={sideChat}><p class="hint">Read-only side chat · Includes recent messages from the main thread. Select Codex, Claude or Pi. Use Handoff to send findings back.</p></Show>
            <intake.Banner/>
            <menu.Menu />
            <Show when={rich()}><RichPrompt menu={menu} label="Prompt" value={prompt()} change={setPrompt} files={(list,insert) => asChat() ? images.paste(list,addFiles,insert) : addFiles([...list])} send={() => void start()} /></Show>
            <textarea
              style={{ display: rich() ? "none" : undefined }}
              ref={ta}
              class="ns-prompt"
              rows={3}
              value={prompt()}
              aria-label="Prompt"
              placeholder={asChat() ? "Ask anything, # PRs, @ files, $ skills, / commands" : "Ask anything"}
              onInput={(e) => {
                setPrompt(e.currentTarget.value);
                menu.update();
                grow();
              }}
              onKeyDown={(e) => {
                if (menu.handle(e,e.shiftKey)) {e.preventDefault();e.stopPropagation();return;}
                if (e.key !== "Enter" || e.shiftKey || e.isComposing) return;
                e.preventDefault();
                void start();
              }}
              onPaste={(e) => {
                const f = [...(e.clipboardData?.files ?? [])];
                if (!f.length) return;
                e.preventDefault();
                if (asChat()) images.paste(e.clipboardData!.files, addFiles, value => pasteAtCaret(ta, value));
                else addFiles(f);
              }}
            />

            <div class="ns-toolbar">
              <div class="ns-tools">
                <Show when={agentDef()?.chat}>
                  <Show when={!sideChat}>
                  <Segmented<SessionView>
                    label="Show as"
                    value={view()}
                    onChange={setView}
                    options={[
                      { id: "chat", label: "Chat" },
                      { id: "terminal", label: "Terminal" },
                    ]}
                  />
                  </Show>
                  <Show when={canPlan() || planning()}><button type="button" class="plan-toggle" aria-pressed={planning()} disabled={busy()} title="Inspect and plan without editing files" onClick={()=>setPlanning(v=>!v)}>Plan</button></Show>
                  <Show when={!sideChat && !planning()} fallback={<span class="tag">Read only</span>}>
                  <AccessPicker driver={agentDef()?.chat} value={access()} change={setAccess} />
                  </Show>
                </Show>
              </div>

              <div class="ns-tools">
                <PromptStash draft={prompt()} replace={replaceDraft} docs={docs} images={images} disabled={busy() || !asChat()}/>
                <button type="button" class="format-toggle" aria-label="Rich text" title="Toggle rich text or Markdown source" aria-pressed={rich()} onClick={toggleRich}>Aa</button>
                <Show when={canCapture() && canRecord()}>
                  <button type="button" class="btn small" disabled={!ready(true)} onClick={() => void start(true)}
                    title="Start a chat with a screen recording. Choose a window or display next.">Record</button>
                </Show>
            <button class="ns-tool icon" onClick={() => picker.click()} aria-label="Attach files" title="Attach files (or paste or drop them)">
                  <Icon d={ICONS.attach} size={16} />
                </button>
                <input
                  ref={picker}
                  type="file"
                  multiple
                  hidden
                  onChange={(e) => {
                    addFiles([...(e.currentTarget.files ?? [])]);
                    e.currentTarget.value = "";
                    ta.focus();
                  }}
                />
                <Show when={canCompare()}>
                  <button type="button" class="ns-tool" aria-label="Compare models" title="Keep this model and choose another" disabled={duplicate()}
                    onClick={()=>setAlso(items=>[...items,currentTarget()])}>＋</button>
                </Show>
                <ModelPicker agents={agents()} agent={agent()} model={model()} effort={effort()} pickModel={pick} pickEffort={setEffort} />
                <button class="ns-send" disabled={intake.held() || (!ready() && !preparing())} onClick={() => void start()} aria-label="Start thread" title="Start (Enter)">
                  <Show when={busy()} fallback={<Icon d={ICONS.send} size={16} />}>
                    <span class="ns-spin" aria-hidden="true" />
                  </Show>
                </button>
              </div>
            </div>
          </div>

          <Show when={also().length}>
            <div class="compare-models">
              <For each={also()}>{target=>
                <button class="ns-tool" title="Remove from comparison" onClick={()=>setAlso(items=>items.filter(t=>t!==target))}>{targetName(target)} ×</button>
              }</For>
              <span class="muted small">{duplicate()?"Choose another model or effort to compare.":(also().length+1)+" chats · separate worktrees"}</span>
            </div>
          </Show>
          <Show when={automatic()}>
            <p class="hint">
              {hosts().length ? modeName() + " · " + hosts().map(p => machineName(p.id)).join(", ") + ". Uses the destination’s copy of this branch." + (remember ? " Remembered for this project." : "") : "No matching machine online. Check Settings → Environments or choose a machine manually."}
            </p>
          </Show>
          <div class="ns-context">
            <label class="ns-tool ns-select" title="Project">
              <Icon d={ICONS.folder} />
              <select disabled={sideChat} value={group()?.key ?? ""} onChange={(e) => pickGroup(e.currentTarget.value)} aria-label="Project">
                <Show when={!groups().length}>
                  <option value="">No projects yet</option>
                </Show>
                <For each={groups()}>{(g) => <option value={g.key}>{g.name}</option>}</For>
              </select>
              <Icon d={ICONS.chevron} size={12} />
            </label>

            <Show when={group() && !sideChat}>
              <Popover
                label="Environment"
                title="The machine the session runs on"
                face={
                  <>
                    <Show when={!automatic()} fallback={<span>{modeName()}</span>}>
                      <span aria-hidden="true">{machineIcon(machineName(projectId()))}</span>
                      <span>{machineName(projectId())}</span>
                    </Show>
                  </>
                }
              >
                {(done) => (
                  <>
                    <For each={envs()}>
                      {(p) => (
                        <button
                          role="menuitemradio"
                          aria-checked={!automatic() && p.id === projectId()}
                          classList={{ "ns-item": true, "ns-desc": true, on: !automatic() && p.id === projectId() }}
                          onClick={() => {
                            setAuto(null);
                            changeProject(p.id);
                            done();
                            ta.focus();
                          }}
                        >
                          <span>
                            <b>
                              {machineIcon(machineName(p.id))} {machineName(p.id)}
                            </b>
                            <span class="muted small mono">{p.repos[0]?.path}</span>
                          </span>
                          <Show when={!automatic() && p.id === projectId()}>
                            <Icon d={ICONS.check} />
                          </Show>
                        </button>
                      )}
                    </For>
                    <Show when={canBalance()}>
                      <For each={modes}>{mode => (
                        <button class="ns-item ns-desc" classList={{on:auto() === mode.id}} role="menuitemradio"
                          aria-checked={auto() === mode.id} onClick={() => {setAuto(mode.id); done(); ta.focus();}}>
                          <span><b>{mode.label}</b><span class="muted small">{mode.hint}</span></span>
                          <Show when={auto() === mode.id}><Icon d={ICONS.check} /></Show>
                        </button>
                      )}</For>
                    </Show>
                  </>
                )}
              </Popover>
            </Show>

            <Show when={project()}>
              <Popover
                label="Working directory"
                title={place().hint}
                onOpen={() => setBq("")}
                face={
                  <>
                    <Icon d={workspace() === "new" ? ICONS.layers : ICONS.branch} />
                    <span classList={{ "ns-place": true, fresh: place().label !== "Current checkout" }}>{place().label}</span>
                  </>
                }
              >
                {(done) => {
                  const choose = (w: Workspace, b = "") => {
                    setWorkspace(w);
                    if (w === "branch") setBranch(b);
                    done();
                    ta.focus();
                  };
                  const local = () => workspace() === "branch" && (!branch() || branch() === current());
                  return (
                    <>
                      <Show when={git()}>
                        <button
                          role="menuitemradio"
                          aria-checked={workspace() === "new"}
                          classList={{ "ns-item": true, "ns-desc": true, on: workspace() === "new" }}
                          onClick={() => choose("new")}
                        >
                          <span>
                            <b>New worktree</b>
                            <span class="muted small">A branch and folder of its own, named from the prompt</span>
                          </span>
                          <Show when={workspace() === "new"}>
                            <Icon d={ICONS.check} />
                          </Show>
                        </button>
                      </Show>
                      <button
                        role="menuitemradio"
                        aria-checked={local()}
                        classList={{ "ns-item": true, "ns-desc": true, on: local() }}
                        onClick={() => choose("branch", current() ?? "")}
                      >
                        <span>
                          <b>Current checkout</b>
                          <span class="muted small">
                            The project's own folder
                            <Show when={current()}>
                              , on <span class="mono">{current()}</span>
                            </Show>
                          </span>
                        </span>
                        <Show when={local()}>
                          <Icon d={ICONS.check} />
                        </Show>
                      </button>
                      <Show when={git()}>
                        <input
                          class="ns-branch-search"
                          ref={(el) => queueMicrotask(() => el.focus())}
                          value={bq()}
                          onInput={(e) => setBq(e.currentTarget.value)}
                          onKeyDown={(e) => {
                            if (e.key !== "Enter") return;
                            e.preventDefault();
                            const b = fresh() ?? shownBranches()[0];
                            if (b) choose("branch", b);
                          }}
                          placeholder="Or work on a branch: search, or name a new one"
                          aria-label="Search branches"
                          spellcheck={false}
                        />
                        <div class="ns-branches">
                          <Show when={fresh()}>
                            <button role="menuitem" class="ns-item" onClick={() => choose("branch", fresh()!)}>
                              <span>
                                Create <b class="mono">{fresh()}</b>
                              </span>
                              <span class="muted small">new worktree</span>
                            </button>
                          </Show>
                          <For each={shownBranches().filter((b) => b !== current())}>
                            {(b) => (
                              <button
                                role="menuitemradio"
                                aria-checked={workspace() === "branch" && branch() === b}
                                classList={{ "ns-item": true, on: workspace() === "branch" && branch() === b }}
                                onClick={() => choose("branch", b)}
                              >
                                <span class="mono">{b}</span>
                                <span class="muted small">worktree</span>
                              </button>
                            )}
                          </For>
                        </div>
                      </Show>
                    </>
                  );
                }}
              </Popover>
            </Show>

            <Show when={project() && workspace() === "new" && branches().length}>
              <Popover
                label="Start from"
                title="The branch the new worktree starts from"
                onOpen={() => setBq("")}
                face={
                  <span class="muted">
                    from <span class="mono">{base() || "HEAD"}</span>
                  </span>
                }
              >
                {(done) => (
                  <>
                    <input
                      class="ns-branch-search"
                      ref={(el) => queueMicrotask(() => el.focus())}
                      value={bq()}
                      onInput={(e) => setBq(e.currentTarget.value)}
                      onKeyDown={(e) => {
                        if (e.key !== "Enter" || !shownBranches().length) return;
                        e.preventDefault();
                        setBase(shownBranches()[0]);
                        done();
                      }}
                      placeholder="Search branches"
                      aria-label="Search branches"
                      spellcheck={false}
                    />
                    <div class="ns-branches">
                      <For each={shownBranches()}>
                        {(b) => (
                          <button
                            role="menuitemradio"
                            aria-checked={base() === b}
                            classList={{ "ns-item": true, on: base() === b }}
                            onClick={() => {
                              setBase(b);
                              done();
                              ta.focus();
                            }}
                          >
                            <span class="mono">{b}</span>
                            <Show when={b === current()}>
                              <span class="muted small">checked out</span>
                            </Show>
                          </button>
                        )}
                      </For>
                    </div>
                  </>
                )}
              </Popover>
            </Show>

            <span class="ns-hint muted">
              <Show when={sharing().length}>
                <span
                  class="ns-shared"
                  title={sharing()
                    .map((x) => x.title)
                    .join("\n")}
                >
                  {sharing().length === 1 ? `“${sharing()[0].title}” works in this folder too` : `${sharing().length} threads work in this folder too`}
                </span>
              </Show>
              <Show
                when={!sharing().length && !asChat() && preview()}
                fallback={<Show when={!sharing().length}>Enter to start · Shift+Enter for a new line</Show>}
              >
                <span class="mono ns-preview" title={preview()}>
                  {preview()}
                </span>
              </Show>
            </span>
          </div>
        </div>
      </section>
    </div>
  );
}
