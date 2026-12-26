import { For, Show, createMemo, createSignal, onMount } from "solid-js";
import type { ForgeItem, ForgeRepo } from "@saturn/protocol";
import { attempt, call, openSession, setSt, st, toast } from "../state.ts";
import { ago, slugify } from "../format.ts";
import { Icon, PageTitle } from "../ui/Icon.tsx";
import { Segmented } from "../ui/Segmented.tsx";
import { confirmSheet } from "../ui/Confirm.tsx";
import { openLink } from "../browser.ts";

type Filter = "needs" | "all" | string;

const COLUMNS: { kind: ForgeItem["kind"]; title: string; empty: string }[] = [
  { kind: "review", title: "Review requested", empty: "No reviews waiting on you" },
  { kind: "pr", title: "Your pull requests", empty: "No open pull requests" },
  { kind: "issue", title: "Issues assigned", empty: "Nothing assigned to you" },
];

const KIND: Record<ForgeItem["kind"], string> = { review: "Review requested", pr: "Your pull request", issue: "Issue assigned to you" };

const CI: Record<string, { dot: string; label: string }> = {
  success: { dot: "dot-ok", label: "CI passed" },
  failure: { dot: "dot-bad", label: "CI failed" },
  pending: { dot: "dot-busy", label: "CI running" },
};

const external = openLink;

export function forgeBadge(): number {
  return (st.forge?.items ?? []).filter((i) => i.kind === "review" || (i.kind === "pr" && (i.ci === "failure" || i.review === "changes"))).length;
}

function CiDot(p: { ci: ForgeItem["ci"] }) {
  return (
    <Show when={p.ci && CI[p.ci]}>
      <span class={`dot ${CI[p.ci!].dot}`} title={CI[p.ci!].label} role="img" aria-label={CI[p.ci!].label} />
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
  const yes = await confirmSheet({
    title: `Approve #${it.number}?`,
    body: `"${it.title}" in ${it.repo} gets an approving review from ${user}. Everyone on the pull request sees it.`,
    ok: "Approve",
  });
  if (!yes) return;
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

function Row(p: { it: ForgeItem; on: boolean; pick(): void }) {
  return (
    <button classList={{ frow: true, on: p.on, draft: p.it.draft }} onClick={p.pick} aria-current={p.on}>
      <span class="frow-line">
        <span class="frow-title">{p.it.title}</span>
        <span class="frow-age">{ago(p.it.updatedAt)}</span>
      </span>
      <span class="frow-line">
        <span class="session-meta">
          #{p.it.number}
          {p.it.author && p.it.kind !== "pr" ? ` · ${p.it.author}` : ""}
          {p.it.draft ? " · draft" : ""}
        </span>
        <CiDot ci={p.it.ci} />
      </span>
    </button>
  );
}

function Detail(p: { it: ForgeItem; repo: ForgeRepo }) {
  const it = () => p.it;
  const local = () => !!p.repo.projectId;
  const session = () => sessionFor(p.repo, it().branch);
  const needsClone = "Clone the repo first";
  const facts = () =>
    [
      [it().kind === "issue" ? "Opened by" : "Author", it().author],
      ["Branch", it().branch ? `${it().branch}${it().base ? ` → ${it().base}` : ""}` : null],
      ["Changes", it().additions !== null ? `+${it().additions} −${it().deletions ?? 0}` : null],
      ["CI", it().ci ? CI[it().ci!]?.label : null],
      ["Review", it().review === "changes" ? "Changes requested" : it().review === "approved" ? "Approved" : null],
      ["Updated", ago(it().updatedAt)],
    ].filter((f): f is [string, string] => !!f[1]);
  return (
    <div class="fdetail">
      <div class="session-meta">
        {KIND[it().kind]} · {p.repo.name} #{it().number}
        <Show when={it().fork}> · from a fork</Show>
      </div>
      <h2 class="fdetail-title">{it().title}</h2>
      <Show when={it().labels.length}>
        <div class="fitem-tags">
          <For each={it().labels}>{(l) => <span class="badge">{l}</span>}</For>
        </div>
      </Show>
      <dl class="kv">
        <For each={facts()}>
          {([k, v]) => (
            <>
              <dt>{k}</dt>
              <dd classList={{ mono: k === "Branch" }}>{v}</dd>
            </>
          )}
        </For>
      </dl>
      <div class="fitem-actions">
        <Show when={it().kind === "review"}>
          <button
            class="btn primary"
            disabled={!local()}
            title={local() ? "Worktree + session, then the composer with the diff" : needsClone}
            onClick={() => void open(it(), "review")}
          >
            Review with agent
          </button>
        </Show>
        <Show when={it().kind === "issue"}>
          <button
            class="btn primary"
            disabled={!local()}
            title={local() ? "New thread on a branch for this issue" : needsClone}
            onClick={() => startFromIssue(p.repo, it())}
          >
            Start thread
          </button>
        </Show>
        <Show when={it().kind !== "issue"}>
          <Show
            when={session()}
            fallback={
              <button
                class="btn"
                disabled={!local()}
                title={local() ? "Check out in a hidden worktree and open a shell" : needsClone}
                onClick={() => void open(it(), "shell")}
              >
                Open in Saturn
              </button>
            }
          >
            <button class="btn" onClick={() => openSession(session()!)}>
              Go to session
            </button>
          </Show>
          <button class="btn" disabled={!local()} title={local() ? "Open the diff in your editor" : needsClone} onClick={() => void open(it(), "diff")}>
            Diff
          </button>
        </Show>
        <Show when={it().kind === "review"}>
          <button class="btn" onClick={() => void approve(it())}>
            Approve…
          </button>
        </Show>
        <button class="btn plain" onClick={() => external(it().url)}>
          Open in browser
          <Icon name="link" size={12} />
        </button>
      </div>
    </div>
  );
}

export function ForgeView() {
  const [filter, setFilter] = createSignal<Filter>("needs");
  const [q, setQ] = createSignal("");
  const [sel, setSel] = createSignal<string | null>(null);
  const [pick, setPick] = createSignal<string | null>(null);
  const [cloning, setCloning] = createSignal(false);
  onMount(
    () =>
      void call("forge.get", {}).then(
        (f) => setSt("forge", f),
        () => {},
      ),
  );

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
  const itemKey = (i: ForgeItem) => `${i.forge}:${i.repo}#${i.number}`;
  const item = createMemo(() => {
    const all = COLUMNS.flatMap((c) => repoItems(c.kind));
    return all.find((i) => itemKey(i) === pick()) ?? all[0] ?? null;
  });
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
        <PageTitle icon="forge">Code review</PageTitle>
        <div class="accounts">
          <For each={st.forge?.accounts ?? []}>
            {(a) => (
              <span class="account" title={a.error ?? `${a.kind} · ${a.host}`}>
                <span class={`dot ${a.error ? "dot-bad" : "dot-ok"}`} />
                {a.user ?? a.id}
              </span>
            )}
          </For>
        </div>
        <span class="muted small">{st.forge?.loading ? "Refreshing…" : st.forge?.fetchedAt ? `updated ${ago(st.forge.fetchedAt)}` : ""}</span>
        <button
          class="icon-btn"
          disabled={st.forge?.loading}
          onClick={() => void call("forge.get", { refresh: true }).then((f) => setSt("forge", f))}
          title="Refresh"
          aria-label="Refresh"
        >
          <Icon name="refresh" size={15} />
        </button>
      </div>
      <For each={(st.forge?.accounts ?? []).filter((a) => a.error)}>{(a) => <div class="notice bad">{`${a.id}: ${a.error}`}</div>}</For>

      <div class="forge-body">
        <div class="forge-repos">
          <input
            value={q()}
            onInput={(e) => setQ(e.currentTarget.value)}
            placeholder="Search repos, PRs and issues"
            aria-label="Search forge"
            spellcheck={false}
          />
          <Segmented
            label="Filter"
            value={filter()}
            onChange={setFilter}
            options={[
              { id: "needs", label: "Needs me" },
              { id: "all", label: "All" },
              ...((st.forge?.accounts.length ?? 0) > 1 ? st.forge!.accounts.map((a) => ({ id: a.id, label: a.id })) : []),
            ]}
          />
          <div class="repo-list">
            <For
              each={repos()}
              fallback={<div class="hint pad">{!st.forge?.fetchedAt ? "Loading…" : filter() === "needs" ? "Nothing waits on you." : "No repos match."}</div>}
            >
              {(r) => (
                <button classList={{ "repo-row": true, on: current() && key(current()!) === key(r) }} onClick={() => setSel(key(r))}>
                  <span class="repo-name">{r.name}</span>
                  <CiDot ci={r.ci} />
                  <Show when={waiting(r)}>
                    <span class="count">{waiting(r)}</span>
                  </Show>
                  <span class="repo-meta">
                    {r.forge}
                    {r.projectId ? " · project" : ""}
                  </span>
                </button>
              )}
            </For>
          </div>
        </div>

        <Show when={current()} fallback={<div class="forge-none">{repos().length ? "Pick a repo." : "No repo to show."}</div>}>
          <div class="forge-list">
            <div class="repo-head">
              <div class="grow">
                <h2 class="repo-title">{current()!.name}</h2>
                <div class="session-meta">
                  {current()!.projectId ? `Project ${st.projects.find((p) => p.id === current()!.projectId)?.name ?? ""}` : "Not a project yet"}
                </div>
              </div>
              <Show when={!current()!.projectId}>
                <button class="btn small primary" disabled={cloning()} onClick={() => void clone(current()!)} title="Clone and add as project">
                  {cloning() ? "Cloning…" : "Clone"}
                </button>
              </Show>
              <button class="icon-btn" onClick={() => external(current()!.url)} title="Open repo in browser" aria-label="Open repo in browser">
                <Icon name="link" size={14} />
              </button>
            </div>
            <div class="forge-items">
              <For each={COLUMNS}>
                {(c) => (
                  <section class="forge-group" aria-label={c.title}>
                    <h3 class="forge-group-head">
                      {c.title}
                      <span>{repoItems(c.kind).length || ""}</span>
                    </h3>
                    <For each={repoItems(c.kind)} fallback={<div class="forge-empty">{c.empty}</div>}>
                      {(it) => <Row it={it} on={!!item() && itemKey(item()!) === itemKey(it)} pick={() => setPick(itemKey(it))} />}
                    </For>
                  </section>
                )}
              </For>
            </div>
          </div>
          <Show when={item()} fallback={<div class="fdetail-empty">Nothing open in {current()!.name}.</div>}>
            <Detail it={item()!} repo={current()!} />
          </Show>
        </Show>
      </div>
    </div>
  );
}
