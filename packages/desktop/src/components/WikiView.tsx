import { lazy, For, Show, on, createEffect, createMemo, createResource, createSignal } from "solid-js";
import type { WikiFile } from "@saturn/protocol";
import { attempt, call, openSession, setSt, st, toast } from "../state.ts";
import { shortPath } from "../format.ts";
import { Icon, PageTitle } from "../ui/Icon.tsx";
import { Segmented } from "../ui/Segmented.tsx";
import { confirmSheet } from "../ui/Confirm.tsx";
import { Markdown } from "./Markdown.tsx";
import { openSettings } from "./SettingsView.tsx";
import { ModelPicker } from "./ModelPicker.tsx";

// Unlike interactive chat commands, these must exit after a single prompt.
const wikiCommands = new Map([
  ["claude", "claude -p --permission-mode acceptEdits --model {model} {prompt}"],
  ["codex", "codex exec --sandbox workspace-write -m {model} {prompt}"],
  ["pi", "pi -p --model {model} {prompt}"],
  ["gemini", "gemini --approval-mode auto_edit -m {model} -p {prompt}"],
  ["opencode", "opencode run --model {model} {prompt}"],
  ["cursor", "cursor-agent -p --model {model} {prompt}"],
]);

const DocumentEditor=lazy(()=>import("./DocumentEditor.tsx"));

const TIME = /^([01]?\d|2[0-3]):[0-5]\d$/;

export function WikiForm(p: { onDone?: () => void; compact?: boolean }) {
  const w = () => st.wiki;
  const [path, setPath] = createSignal(w()?.path ? shortPath(w()!.path!, st.hello?.home) : "~/wiki");
  const [remote, setRemote] = createSignal(w()?.remote ?? "");
  const [syncAt, setSyncAt] = createSignal(w()?.sync.at ?? "");
  const defaultRun = () => st.agents.some(a => a.chat === "codex" && a.installed !== false)
    ? "codex exec --sandbox workspace-write {prompt}"
    : st.agents.some(a => a.chat === "claude" && a.installed !== false) ? "claude -p --permission-mode acceptEdits {prompt}" : "";
  const [run, setRun] = createSignal(w()?.maintainer.run ?? (w()?.path ? "" : defaultRun()));
  const [at, setAt] = createSignal(w()?.maintainer.at ?? (run() && !w()?.path ? "03:00" : ""));
  const [enabled, setEnabled] = createSignal(!!run());
  const [prAuto, setPrAuto] = createSignal(w()?.maintainer.prAuto ?? false);
  const [model, setModel] = createSignal(w()?.maintainer.model ?? "");
  const agents = createMemo(() => st.agents.filter((a) => wikiCommands.has(a.name))
    .sort((a, b) => Number(b.installed !== false) - Number(a.installed !== false)));
  const agent = () => {
    if (run() === "codex exec --sandbox workspace-write {prompt}") return "codex";
    if (run() === "claude -p --permission-mode acceptEdits {prompt}") return "claude";
    return agents().find((a) => wikiCommands.get(a.name) === run())?.name ?? "";
  };
  const pick = (name: string, id: string) => {
    setRun(wikiCommands.get(name)!);
    setModel(id);
  };
  const [busy, setBusy] = createSignal(false);

  const valid = () => (!syncAt() || TIME.test(syncAt())) && (!enabled() || ((!at() || TIME.test(at())) && run().includes("{prompt}")));

  const save = async () => {
    setBusy(true);
    const r = await attempt(
      call("wiki.setup", {
        path: path(),
        remote: remote().trim() || null,
        syncAt: syncAt().trim() || null,
        prAuto: enabled() && prAuto(),
        maintainerModel: enabled() && run().includes("{model}") ? model() || null : null,
        maintainerRun: enabled() ? run().trim() : null,
        maintainerAt: enabled() ? at().trim() || null : null,
      }),
    );
    setBusy(false);
    if (r) {
      setSt("wiki", r);
      toast("Wiki saved");
      p.onDone?.();
    }
  };

  return (
    <div class="wiki-form">
      <div class="group">
        <label class="form-row">
          <span class="form-label">
            Folder
            <small>Plain markdown in a git repo. Created if it does not exist.</small>
          </span>
          <input value={path()} onInput={(e) => setPath(e.currentTarget.value)} spellcheck={false} />
        </label>
        <label class="form-row">
          <span class="form-label">
            Git remote
            <small>Optional. Backs the wiki up and shares it between your machines; each saturnd pulls and pushes.</small>
          </span>
          <input value={remote()} onInput={(e) => setRemote(e.currentTarget.value)} placeholder="git@github.com:you/wiki.git" spellcheck={false} />
        </label>
        <label class="form-row">
          <span class="form-label">Git sync daily at</span>
          <input value={syncAt()} onInput={(e) => setSyncAt(e.currentTarget.value)} placeholder="03:30" class="short" />
        </label>
      </div>
      <div class="group">
        <label class="form-row">
          <span class="form-label">
            LLM Wiki
            <small>Set up a wiki bot on this machine. Requires the CLI below and a signed-in account.</small>
          </span>
          <input type="checkbox" checked={enabled()} onChange={(e) => {
            setEnabled(e.currentTarget.checked);
            if (enabled() && !run()) {
              pick(agents()[0]?.name ?? "claude", "");
              if (!at()) setAt("03:00");
            }
          }} />
        </label>
        <Show when={enabled()}>
          <label class="form-row">
            <span class="form-label">
              PR Auto
              <small>Include PR status from all Forge accounts in the bot prompt and synced wiki.</small>
            </span>
            <input type="checkbox" checked={prAuto()} onChange={(e) => setPrAuto(e.currentTarget.checked)} />
          </label>
          <Show when={agents().length}>
            <div class="form-row">
              <span class="form-label">
                Wiki model
                <small>{agent() || "Custom command. Picking a model replaces the command."}</small>
              </span>
              <ModelPicker
                agents={agents()}
                agent={agent() || "Custom"}
                model={agent() ? model() : ""}
                label="Wiki agent and model"
                title="Wiki agent and model"
                reasoning={false}
                effort={null}
                pickModel={pick}
                pickEffort={() => {}}
              />
            </div>
          </Show>
          <label class="form-row">
            <span class="form-label">
              Maintainer command
              <small>
                Any CLI that takes a prompt and exits. It runs in the wiki folder as a normal session, and Saturn commits and syncs afterwards.
              </small>
            </span>
            <input
              value={run()}
              onInput={(e) => {
                setRun(e.currentTarget.value);
                if (!run().includes("{model}")) setModel("");
              }}
              placeholder="claude -p --permission-mode acceptEdits {prompt}"
              spellcheck={false}
            />
          </label>
          <Show when={!agent() && run().includes("{model}")}>
            <label class="form-row">
              <span class="form-label">Custom model ID</span>
              <input value={model()} onInput={(e) => setModel(e.currentTarget.value.trim())} />
            </label>
          </Show>
          <label class="form-row">
            <span class="form-label">Run maintainer at (blank for manual only)</span>
            <input value={at()} onInput={(e) => setAt(e.currentTarget.value)} placeholder="03:00" class="short" />
          </label>
        </Show>
      </div>
      <Show when={!run() && defaultRun()}>
        <button type="button" class="btn" onClick={() => {
          setEnabled(true);
          setRun(defaultRun());
          if (!at()) setAt("03:00");
        }}>Use {defaultRun().split(" ")[0]} daily at {at() || "03:00"}</button>
      </Show>
      <Show when={!valid()}>
        <div class="error-text">Times are HH:MM, and the command needs {"{prompt}"}.</div>
      </Show>
      <div class="modal-actions">
        <Show when={p.onDone}>
          <button class="btn" onClick={() => p.onDone?.()}>
            Skip
          </button>
        </Show>
        <button class="btn primary" disabled={busy() || !valid() || !path().trim()} onClick={() => void save()}>
          {w()?.path ? "Save" : "Create wiki"}
        </button>
      </div>
    </div>
  );
}

type Tab = "pages" | "agents";
type Mode = "write" | "preview";

const AGENTS = "AGENTS.md";
const SKILL = /^skills\/([^/]+)\/SKILL\.md$/;
const SLUG = /^[a-z0-9][a-z0-9-]*$/;
const BOARD = /^projects\/[^/]+\/tasks\//;

const [tab, setTab] = createSignal<Tab>("pages");
const [open, setOpen] = createSignal<string | null>(null);
const [mode, setMode] = createSignal<Mode>("write");
let dirty = false;

async function discard(): Promise<boolean> {
  return !dirty || confirmSheet({ title: "Discard your changes?", body: `${open()} has edits that are not saved.`, ok: "Discard", danger: true });
}

async function select(path: string | null): Promise<void> {
  if (path === open() || !(await discard())) return;
  dirty = false;
  setOpen(path);
}

const isGuide = (path: string | null) => path === AGENTS || (path !== null && SKILL.test(path));

async function switchTab(t: Tab): Promise<void> {
  if (t === tab()) return;
  const want = t === "agents" ? AGENTS : null;
  if (isGuide(open()) !== (t === "agents")) await select(want);
  if (isGuide(open()) === (t === "agents") || open() === null) setTab(t);
}

function pageName(path: string): { name: string; dir: string } {
  const i = path.lastIndexOf("/");
  return { name: path.slice(i + 1).replace(/\.md$/, ""), dir: i < 0 ? "" : path.slice(0, i) };
}

function Editor(p: { path: string; onRemoved(): void }) {
  const [file, { refetch }] = createResource(
    () => p.path,
    (path) => call("wiki.read", { path }),
  );
  const [text, setText] = createSignal("");
  const [base, setBase] = createSignal<WikiFile | null>(null);
  const [busy, setBusy] = createSignal(false);
  const changed = () => base() !== null && text() !== base()!.text;

  createEffect(() => {
    const f = file();
    if (!f) return;
    setBase(f);
    setText(f.text);
  });
  createEffect(() => (dirty = changed()));

  const save = async () => {
    if (!changed() || busy()) return;
    setBusy(true);
    const f = await attempt(call("wiki.write", { path: p.path, text: text(), updatedAt: base()!.updatedAt || null }));
    setBusy(false);
    if (f) {
      setBase(f);
      toast(`Saved ${p.path}`);
    }
  };

  const remove = async () => {
    if (
      !(await confirmSheet({
        title: `Delete ${p.path}?`,
        body: "The file is removed from the wiki folder. Git keeps it until the next sync.",
        ok: "Delete",
        danger: true,
      }))
    )
      return;
    if (await attempt(call("wiki.remove", { path: p.path }))) {
      dirty = false;
      p.onRemoved();
    }
  };

  return (
    <div class="wiki-editor">
      <div class="wiki-editor-head">
        <div class="wiki-editor-title">
          <h2>{pageName(p.path).name}</h2>
          <span class="muted">
            {p.path}
            {changed() ? " · edited" : ""}
          </span>
        </div>
        <Segmented<Mode>
          label="Editor"
          value={mode()}
          onChange={setMode}
          options={[
            { id: "write", label: "Write" },
            { id: "preview", label: "Preview" },
          ]}
        />
        <button class="icon-btn" title="Reload from disk" aria-label="Reload from disk" onClick={async () => (await discard()) && void refetch()}>
          <Icon name="refresh" size={14} />
        </button>
        <Show when={p.path !== AGENTS || base()?.updatedAt}>
          <button class="icon-btn" title="Delete page" aria-label="Delete page" onClick={() => void remove()}>
            <Icon name="trash" size={14} />
          </button>
        </Show>
        <button class="btn primary" disabled={!changed() || busy()} onClick={() => void save()}>
          Save
        </button>
      </div>
      <Show when={file.error}>
        <div class="error-text">{(file.error as Error).message}</div>
      </Show>
      <Show when={base()}>
        <DocumentEditor preview={()=>setMode("preview")} path={p.path} text={text()} change={setText} save={()=>void save()} visible={mode()==="write"}/>
        <Show when={mode()==="preview"}>
          <div class="wiki-preview">
            <Show when={text().trim()} fallback={<p class="muted">Nothing written yet.</p>}>
              <Markdown text={text()} />
            </Show>
          </div>
        </Show>
      </Show>
    </div>
  );
}

function NewItem(p: { label: string; placeholder: string; check(v: string): string | null; create(v: string): Promise<void> }) {
  const [editing, setEditing] = createSignal(false);
  const [v, setV] = createSignal("");
  const problem = () => (v().trim() ? p.check(v().trim()) : null);
  const done = async () => {
    if (!v().trim() || problem()) return;
    await p.create(v().trim());
    setV("");
    setEditing(false);
  };
  return (
    <Show
      when={editing()}
      fallback={
        <button class="wiki-item wiki-new" onClick={() => setEditing(true)}>
          <Icon name="plus" size={13} />
          {p.label}
        </button>
      }
    >
      <input
        class="wiki-new-input"
        ref={(el) => queueMicrotask(() => el.focus())}
        aria-label={p.label}
        placeholder={p.placeholder}
        value={v()}
        spellcheck={false}
        onInput={(e) => setV(e.currentTarget.value)}
        onBlur={() => !v().trim() && setEditing(false)}
        onKeyDown={(e) => {
          if (e.key === "Enter") void done();
          if (e.key === "Escape") setEditing(false);
        }}
      />
      <Show when={problem()}>
        <div class="error-text wiki-new-error">{problem()}</div>
      </Show>
    </Show>
  );
}

async function create(path: string, text: string): Promise<void> {
  const f = await attempt(call("wiki.read", { path }));
  if (!f) return;
  if (f.updatedAt === 0 && !(await attempt(call("wiki.write", { path, text, updatedAt: null })))) return;
  await select(path);
  setMode("write");
}

function Pages() {
  const [filter, setFilter] = createSignal("");
  const [pages] = createResource(
    () => [st.wikiRev, st.wiki?.sync.lastRun] as const,
    () => call("wiki.pages", {}),
  );
  const shown = createMemo(() => {
    const q = filter().trim().toLowerCase();
    return (pages() ?? []).filter((x) => x.path !== AGENTS && !SKILL.test(x.path) && !BOARD.test(x.path) && (!q || x.path.toLowerCase().includes(q)));
  });
  return (
    <>
      <input
        class="wiki-filter"
        type="search"
        placeholder="Filter pages"
        aria-label="Filter pages"
        value={filter()}
        onInput={(e) => setFilter(e.currentTarget.value)}
      />
      <div class="wiki-items">
        <For each={shown()} fallback={<p class="muted wiki-empty">{pages.loading ? "Loading…" : filter() ? "No page matches." : "No pages yet."}</p>}>
          {(x) => (
            <button classList={{ "wiki-item": true, on: open() === x.path }} onClick={() => void select(x.path)}>
              <span class="wiki-item-name">{pageName(x.path).name}</span>
              <Show when={pageName(x.path).dir}>
                <span class="wiki-item-sub">{pageName(x.path).dir}</span>
              </Show>
            </button>
          )}
        </For>
      </div>
      <NewItem
        label="New page"
        placeholder="notes/topic"
        check={(v) => (v.startsWith("/") || v.split("/").some((c) => !c || c.startsWith(".")) ? "Use a path inside the wiki, like notes/topic" : null)}
        create={(v) => {
          const path = v.endsWith(".md") ? v : `${v}.md`;
          return create(path, `# ${pageName(path).name}\n\n`);
        }}
      />
    </>
  );
}

function Agents() {
  const [guide] = createResource(
    () => [st.wikiRev, st.wiki?.sync.lastRun] as const,
    () => call("wiki.guide", {}),
  );
  return (
    <>
      <p class="hint wiki-guide-hint">
        Every agent Saturn starts gets AGENTS.md and can read these skills. Nothing is written to your agents' own config folders.
      </p>
      <div class="wiki-items">
        <button classList={{ "wiki-item": true, on: open() === AGENTS }} onClick={() => void select(AGENTS)}>
          <span class="wiki-item-name">AGENTS.md</span>
          <span class="wiki-item-sub">{guide()?.agents ? "Shared with every session" : "Empty"}</span>
        </button>
        <div class="wiki-section">Skills</div>
        <For each={guide()?.skills ?? []} fallback={<p class="muted wiki-empty">{guide.loading ? "Loading…" : "No skills yet."}</p>}>
          {(k) => (
            <button classList={{ "wiki-item": true, on: open() === k.path }} onClick={() => void select(k.path)}>
              <span class="wiki-item-name">{k.name}</span>
              <Show when={k.description}>
                <span class="wiki-item-sub">{k.description}</span>
              </Show>
            </button>
          )}
        </For>
      </div>
      <NewItem
        label="New skill"
        placeholder="release-checklist"
        check={(v) =>
          !SLUG.test(v) ? "Lowercase letters, digits and dashes" : guide()?.skills.some((k) => k.name === v) ? "A skill with that name exists" : null
        }
        create={(v) => create(`skills/${v}/SKILL.md`, `---\nname: ${v}\ndescription: \n---\n\n`)}
      />
    </>
  );
}

function Toolbar() {
  const w = () => st.wiki;
  return (
    <>
      <button
        class="btn"
        onClick={async () => {
          const r = await attempt(call("wiki.sync", {}));
          if (r) toast(`Sync: ${r.sync.lastResult}`);
        }}
      >
        Sync now
      </button>
      <Show when={w()?.maintainer.run}>
        <button
          class="btn"
          onClick={async () => {
            const s = await attempt(call("wiki.maintain", {}));
            if (s) {
              setSt("sessions", s.id, s);
              openSession(s.id);
            }
          }}
        >
          Run maintainer
        </button>
      </Show>
      <button class="icon-btn" title="Wiki settings" aria-label="Wiki settings" onClick={() => openSettings("wiki")}>
        <Icon name="gear" size={14} />
      </button>
    </>
  );
}

function nextRun(at: string, last: number | null) {
  const now = new Date();
  const [hour,minute] = at.split(":").map(Number);
  const slot = new Date(now);
  slot.setHours(hour,minute,0,0);
  if (+slot > +now) slot.setDate(slot.getDate()-1);
  if ((last ?? 0) < +slot && +now - +slot < 12*3600000) return "Due now";
  slot.setDate(slot.getDate()+1);
  return slot.toLocaleString([], {weekday:"short",hour:"2-digit",minute:"2-digit"});
}

export function WikiView() {
  // Only navigation starts a switch. Tracking confirmSheet's own signal here
  // would reopen the discard dialog as soon as it was displayed.
  createEffect(on(() => st.view, async view => {
    if (view !== "skills" && view !== "wiki") return;
    const target = view === "skills" ? "agents" : "pages";
    await switchTab(target);
    if (st.view === view && tab() !== target) setSt("view",tab()==="agents"?"skills":"wiki");
  }));
  const w = () => st.wiki;
  return (
    <Show
      when={w()?.exists}
      fallback={
        <div class="page narrow-page">
          <div class="page-head">
            <PageTitle icon={st.view==="skills"?"skills":"wiki"}>{st.view === "skills" ? "Skills" : "LLM Wiki"}</PageTitle>
          </div>
          <Show when={w()?.path} fallback={<WikiForm />}>
            <p class="error-text">The wiki folder {shortPath(w()!.path!, st.hello?.home)} is missing.</p>
            <WikiForm />
          </Show>
          <p class="hint">
            A folder of markdown in git, shared by you and your agents. It also shows up as a project, so you can open a shell or an agent in it.
          </p>
        </div>
      }
    >
      <div class="wiki-split">
        <nav class="wiki-nav" aria-label="Wiki">
          <Segmented<Tab>
            label="Wiki section"
            value={tab()}
            onChange={(t) => setSt("view", t === "agents" ? "skills" : "wiki")}
            options={[
              { id: "pages", label: "Pages" },
              { id: "agents", label: "Skills" },
            ]}
          />
          <Show when={tab() === "pages"} fallback={<Agents />}>
            <Pages />
          </Show>
        </nav>
        <div class="wiki-main">
          <div class="page-head wiki-head">
            <PageTitle icon={st.view==="skills"?"skills":"wiki"}>{st.view === "skills" ? "Skills" : "LLM Wiki"}</PageTitle>
            <Toolbar />
          </div>
          <Show when={tab() === "pages"}>
            <section class="wiki-status">
              <strong>Wiki bot · {w()!.maintainer.run ? w()!.maintainer.at ? "Daily at " + w()!.maintainer.at : "Manual" : "Off"}</strong>
              <Show when={w()!.maintainer.run && w()!.maintainer.at}>{at =>
                <span>Next run · {nextRun(at(), w()!.maintainer.lastRun)}</span>
              }</Show>
              <Show when={w()!.maintainer.run} fallback={
                <button class="linkish" onClick={() => openSettings("wiki")}>Set up daily maintenance</button>
              }>{command => <span>{command()}</span>}</Show>
              <Show when={w()!.maintainer.lastSession}>{id => <button class="linkish" onClick={() => openSession(id())}>
                Last run · {new Date(w()!.maintainer.lastRun!).toLocaleString()} · {st.sessions[id()]?.status ?? "View thread"}
              </button>}</Show>
              <span>{w()!.isGit ? "Git · " + (w()!.commits ?? 0) + " commits" : "No Git repository"} · {w()!.path} · {w()!.remote || "Local only"}</span>
              <span>Sync commits local changes{w()!.remote ? ", then pulls and pushes to origin" : ""}. {w()!.sync.lastResult}</span>
            </section>
          </Show>
          <Show
            when={open()}
            keyed
            fallback={<div class="empty wiki-none">{tab() === "pages" ? "Pick a page, or make a new one." : "Pick AGENTS.md or a skill."}</div>}
          >
            {(path) => <Editor path={path} onRemoved={() => setOpen(tab() === "agents" ? AGENTS : null)} />}
          </Show>
        </div>
      </div>
    </Show>
  );
}
