import { For, Show, createMemo, createSignal, onMount } from "solid-js";
import type { ForgeItem, ForgeRepo } from "@saturn/protocol";
import { attempt, call, openSession, setSt, st, toast } from "../state.ts";
import { ago, slugify } from "../format.ts";

type Filter = "needs" | "all" | string;

const COLUMNS: { kind: ForgeItem["kind"]; title: string; empty: string }[] = [
  { kind: "review", title: "Review requested", empty: "No reviews waiting on you" },
  { kind: "pr", title: "Your pull requests", empty: "No open pull requests" },
  { kind: "issue", title: "Issues assigned", empty: "Nothing assigned to you" },
];

function external(url: string): void {
  void window.saturnHost?.openExternal(url);
}

export function forgeBadge(): number {
  return (st.forge?.items ?? []).filter((i) => i.kind === "review" || (i.kind === "pr" && (i.ci === "failure" || i.review === "changes"))).length;
}

function CiDot(p: { ci: ForgeItem["ci"] }) {
  return (
    <Show when={p.ci}>
      <span class={`ci ci-${p.ci}`} title={`CI ${p.ci}`}>
        {p.ci === "success" ? "✓" : p.ci === "failure" ? "✗" : "●"}
      </span>
    </Show>
  );
}

function sessionFor(repo: ForgeRepo, branch: string | null): string | null {
  if (!repo.projectId || !branch) return null;
  const s = Object.values(st.sessions)
    .filter((x) => !x.archived && x.projectId === repo.projectId && x.branch === branch)
    .sort((a, b) => b.lastActivity - a.lastActivity)[0];
  return s?.id ?? null;
}

async function open(it: ForgeItem, mode: "shell" | "diff" | "review"): Promise<void> {
  const r = await attempt(call("forge.open", { forge: it.forge, repo: it.repo, number: it.number, mode }));
  if (!r) return;
  setSt("sessions", r.session.id, r.session);
  openSession(r.session.id);
  if (r.note) toast(r.note);
  if (mode !== "review") return;
  setSt({
    seed: {
      projectId: r.projectId,
      branch: r.branch,
      agent: null,
      model: null,
      prompt: [
        `Review pull request #${it.number} "${it.title}" by ${it.author ?? "unknown"} (${it.url}).`,
        `The branch ${r.branch} is checked out here; the diff against ${it.base ?? "the base branch"} is attached.`,
        "Read the changed code in context and run the tests if that helps. List your findings with file:line, most important first: bugs, then risky changes, then smaller remarks.",
        "Do not push, comment on the pull request or change files.",
      ].join("\n"),
      attachments: r.diffFile ? [{ kind: "file", label: `diff #${it.number}`, value: r.diffFile }] : [],
    },
    composer: true,
  });
}

async function approve(it: ForgeItem): Promise<void> {
  const user = st.forge?.accounts.find((a) => a.id === it.forge)?.user ?? "you";
  if (!window.confirm(`Approve #${it.number} "${it.title}" in ${it.repo} as ${user}?`)) return;
  const ok = await attempt(call("forge.approve", { forge: it.forge, repo: it.repo, number: it.number }));
  if (ok !== undefined) toast(`Approved #${it.number}`);
}

function startFromIssue(repo: ForgeRepo, it: ForgeItem): void {
  if (!repo.projectId) return;
  setSt({
    seed: {
      projectId: repo.projectId,
      branch: `issue-${it.number}-${slugify(it.title, 32)}`,
      agent: null,
      model: null,
      prompt: `Work on issue #${it.number}: ${it.title}\n${it.url}\n\n`,
      attachments: [],
    },
    composer: true,
  });
}

function Item(p: { it: ForgeItem; repo: ForgeRepo }) {
  const it = () => p.it;
  const local = () => !!p.repo.projectId;
  const session = () => sessionFor(p.repo, it().branch);
  const needsClone = "Clone the repo first";
  const meta = () =>
    [
      it().kind === "pr" ? null : it().author,
      it().branch ? `${it().branch}${it().base ? ` → ${it().base}` : ""}` : null,
      it().additions !== null ? `+${it().additions} −${it().deletions ?? 0}` : null,
      ago(it().updatedAt),
    ]
      .filter(Boolean)
      .join(" · ");
  return (
    <div classList={{ fitem: true, draft: it().draft }}>
      <div class="fitem-head">
        <span class="fitem-num mono">#{it().number}</span>
        <span class="fitem-title" title={it().title}>
          {it().title}
        </span>
        <CiDot ci={it().ci} />
      </div>
      <div class="session-meta">
        {meta()}
        <Show when={it().draft}> · draft</Show>
        <Show when={it().fork}> · fork</Show>
      </div>
      <Show when={it().review === "changes" || it().review === "approved" || it().labels.length}>
        <div class="fitem-tags">
          <Show when={it().review === "changes"}>
            <span class="badge badge-bad">changes requested</span>
          </Show>
          <Show when={it().review === "approved"}>
            <span class="badge badge-ok">approved</span>
          </Show>
          <For each={it().labels.slice(0, 4)}>{(l) => <span class="badge">{l}</span>}</For>
        </div>
      </Show>
      <div class="fitem-actions">
        <Show when={it().kind === "review"}>
          <button class="btn small primary" disabled={!local()} title={local() ? "Worktree + session, then the composer with the diff" : needsClone} onClick={() => void open(it(), "review")}>
            Review with agent
          </button>
        </Show>
        <Show when={it().kind !== "issue"}>
          <Show
            when={session()}
            fallback={
              <button class="btn small" disabled={!local()} title={local() ? "Check out in a hidden worktree and open a shell" : needsClone} onClick={() => void open(it(), "shell")}>
                Open in Saturn
              </button>
            }
          >
            <button class="btn small" onClick={() => openSession(session()!)}>
              Go to session
            </button>
          </Show>
          <button class="btn small" disabled={!local()} title={local() ? "Open the diff in your editor" : needsClone} onClick={() => void open(it(), "diff")}>
            Diff
          </button>
        </Show>
        <Show when={it().kind === "review"}>
          <button class="btn small" onClick={() => void approve(it())}>
            Approve
          </button>
        </Show>
        <Show when={it().kind === "issue"}>
          <button class="btn small primary" disabled={!local()} title={local() ? "New session on a branch for this issue" : needsClone} onClick={() => startFromIssue(p.repo, it())}>
            Start session
          </button>
        </Show>
        <button class="btn small" onClick={() => external(it().url)} title="Open in browser">
          ↗
        </button>
      </div>
    </div>
  );
}

export function ForgeView() {
  const [filter, setFilter] = createSignal<Filter>("needs");
  const [q, setQ] = createSignal("");
  const [sel, setSel] = createSignal<string | null>(null);
  const [cloning, setCloning] = createSignal(false);
  onMount(() => void call("forge.get", {}).then((f) => setSt("forge", f), () => {}));

  const key = (r: ForgeRepo) => `${r.forge}:${r.name}`;
  const items = () => st.forge?.items ?? [];
  const matches = (r: ForgeRepo) => {
    const text = q().trim().toLowerCase();
    if (!text) return true;
    if (r.name.toLowerCase().includes(text)) return true;
    return items().some((i) => i.forge === r.forge && i.repo === r.name && (i.title.toLowerCase().includes(text) || `#${i.number}` === text));
  };
  const repos = createMemo(() =>
    (st.forge?.repos ?? []).filter((r) => {
      if (filter() === "needs" && r.attention === 0) return false;
      if (filter() !== "needs" && filter() !== "all" && r.forge !== filter()) return false;
      return matches(r);
    }),
  );
  const current = createMemo(() => repos().find((r) => key(r) === sel()) ?? repos()[0] ?? null);
  const repoItems = (kind: ForgeItem["kind"]) => {
    const r = current();
    if (!r) return [];
    return items()
      .filter((i) => i.kind === kind && i.forge === r.forge && i.repo === r.name)
      .sort((a, b) => b.updatedAt - a.updatedAt);
  };
  const waiting = (r: ForgeRepo) => items().filter((i) => i.forge === r.forge && i.repo === r.name && (i.kind === "review" || i.kind === "issue")).length;

  const clone = async (r: ForgeRepo) => {
    setCloning(true);
    const p = await attempt(call("forge.clone", { forge: r.forge, repo: r.name }));
    setCloning(false);
    if (p) toast(`Cloned to ${p.repos[0]?.path} and added ${p.name}`);
  };

  return (
    <div class="page forge">
      <div class="page-head">
        <h1>Forge</h1>
        <div class="accounts">
          <For each={st.forge?.accounts ?? []}>
            {(a) => (
              <span classList={{ account: true, bad: !!a.error }} title={a.error ?? `${a.kind} · ${a.host}`}>
                {a.id} · {a.error ? "error" : (a.user ?? a.host)}
              </span>
            )}
          </For>
        </div>
        <span class="muted small">{st.forge?.loading ? "Refreshing…" : st.forge?.fetchedAt ? `updated ${ago(st.forge.fetchedAt)}` : ""}</span>
        <button class="btn" disabled={st.forge?.loading} onClick={() => void call("forge.get", { refresh: true }).then((f) => setSt("forge", f))}>
          Refresh
        </button>
      </div>
      <For each={(st.forge?.accounts ?? []).filter((a) => a.error)}>{(a) => <div class="error-text">{`${a.id}: ${a.error}`}</div>}</For>

      <div class="forge-body">
        <div class="forge-repos">
          <input class="search" value={q()} onInput={(e) => setQ(e.currentTarget.value)} placeholder="Search repos, PRs and issues" aria-label="Search forge" spellcheck={false} />
          <div class="pills" role="radiogroup" aria-label="Filter">
            <For each={["needs", "all", ...(st.forge?.accounts.length && st.forge.accounts.length > 1 ? st.forge.accounts.map((a) => a.id) : [])]}>
              {(f) => (
                <button role="radio" aria-checked={filter() === f} classList={{ pill: true, on: filter() === f }} onClick={() => setFilter(f)}>
                  {f === "needs" ? "Needs me" : f === "all" ? "All" : f}
                </button>
              )}
            </For>
          </div>
          <div class="repo-list">
            <For
              each={repos()}
              fallback={
                <div class="hint pad">
                  {!st.forge?.fetchedAt ? "Loading…" : filter() === "needs" ? "Nothing waits on you." : "No repos match."}
                </div>
              }
            >
              {(r) => (
                <button classList={{ "repo-row": true, on: current() && key(current()!) === key(r) }} onClick={() => setSel(key(r))}>
                  <span class="repo-name">{r.name}</span>
                  <Show when={waiting(r)}>
                    <span class="count">{waiting(r)}</span>
                  </Show>
                  <CiDot ci={r.ci} />
                  <span class="repo-meta muted">
                    {r.forge}
                    {r.projectId ? " · project" : ""}
                  </span>
                </button>
              )}
            </For>
          </div>
          <p class="hint">Sorted by what waits on you. The count is reviews and issues.</p>
        </div>

        <Show when={current()} fallback={<div class="forge-detail hint pad">Pick a repo.</div>}>
          <div class="forge-detail">
            <div class="repo-head">
              <div>
                <h2 class="repo-title">{current()!.name}</h2>
                <div class="session-meta">
                  {current()!.forge} · default branch CI {current()!.ci ?? "unknown"}
                  {current()!.projectId ? ` · project ${st.projects.find((p) => p.id === current()!.projectId)?.name ?? ""}` : " · not a project yet"}
                </div>
              </div>
              <div class="row-actions">
                <Show when={!current()!.projectId}>
                  <button class="btn primary" disabled={cloning()} onClick={() => void clone(current()!)}>
                    {cloning() ? "Cloning…" : "Clone and add as project"}
                  </button>
                </Show>
                <button class="btn" onClick={() => external(current()!.url)}>
                  Open in browser
                </button>
              </div>
            </div>
            <div class="forge-cols">
              <For each={COLUMNS}>
                {(c) => (
                  <section class="forge-col">
                    <div class="section-head">
                      <h2>{c.title}</h2>
                      <span class="muted small">{repoItems(c.kind).length}</span>
                    </div>
                    <For each={repoItems(c.kind)} fallback={<div class="hint">{c.empty}</div>}>
                      {(it) => <Item it={it} repo={current()!} />}
                    </For>
                  </section>
                )}
              </For>
            </div>
          </div>
        </Show>
      </div>
    </div>
  );
}
