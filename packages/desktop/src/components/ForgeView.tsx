import { For, Show, createMemo, createResource, createSignal, onMount } from "solid-js";
import type { ForgeItem, ForgeRepo } from "@saturn/protocol";
import { attempt, call, openSession, setSt, st, toast } from "../state.ts";
import { ago, slugify } from "../format.ts";
import { Icon, PageTitle } from "../ui/Icon.tsx";
import { Segmented } from "../ui/Segmented.tsx";
import { confirmSheet } from "../ui/Confirm.tsx";
import { openLink } from "../browser.ts";

import { Markdown } from "./Markdown.tsx";
import { ReviewDiff } from "./ReviewDiff.tsx";
import { openEditorWindow, setReviewTarget } from "../editors.ts";

const COLUMNS: { kind: ForgeItem["kind"]; title: string; empty: string }[] = [
  { kind: "review", title: "Review requested", empty: "No reviews waiting on you" },
  { kind: "pr", title: "Your pull requests", empty: "No open pull requests" },
  { kind: "issue", title: "Issues assigned", empty: "Nothing assigned to you" },
];

const KIND: Record<ForgeItem["kind"], string> = {
  review: "Review requested",
  pr: "Your pull request",
  issue: "Issue assigned to you",
};

const CI: Record<string, { dot: string; label: string }> = {
  success: { dot: "dot-ok", label: "CI passed" },
  failure: { dot: "dot-bad", label: "CI failed" },
  pending: { dot: "dot-busy", label: "CI running" },
};

const external = openLink;

export function forgeBadge(): number {
  return (st.forge?.items ?? []).filter(
    (i) => i.kind === "review" || (i.kind === "pr" && (i.ci === "failure" || i.review === "changes")),
  ).length;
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

async function open(it: ForgeItem, mode: "review"): Promise<void> {
  const r = await attempt(call("forge.open", { forge: it.forge, repo: it.repo, number: it.number, mode }));
  if (!r) return;
  setSt("sessions", r.session.id, r.session);
  openSession(r.session.id);
  if (r.note) toast(r.note);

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
          {p.it.repo} #{p.it.number}
          {p.it.author && p.it.kind !== "pr" ? ` · ${p.it.author}` : ""}
          {p.it.draft ? " · draft" : ""}
        </span>
        <CiDot ci={p.it.ci} />
      </span>
    </button>
  );
}

const key = (r: ForgeRepo) => r.forge + ":" + r.name;
const itemKey = (i: ForgeItem) => i.forge + ":" + i.repo + "#" + i.number;
const [selected, select] = createSignal("");
type Tab = "summary" | "code" | "timeline" | "commits";
const [tab, setTab] = createSignal<Tab>("summary");
const [filter, setFilter] = createSignal("all");
const [scope, setScope] = createSignal("");
const [query, setQuery] = createSignal("");
const [cloning, setCloning] = createSignal(false);
async function clone(r: ForgeRepo) {
  setCloning(true);
  const project = await attempt(call("forge.clone", { forge: r.forge, repo: r.name }));
  setCloning(false);
  if (project) {
    toast("Cloned to " + project.repos[0]?.path + " and added " + project.name);
    await refresh(true);
  }
}
async function refresh(force = false) {
  const result = await attempt(call("forge.get", { refresh: force }));
  if (result) setSt("forge", result);
}

function Detail(p: { it: ForgeItem; repo: ForgeRepo }) {
  const it = () => p.it;
  const issue = () => it().kind === "issue";
  const local = () => !!p.repo.projectId;
  const session = () => sessionFor(p.repo, it().branch);
  const ref = { forge: it().forge, repo: it().repo, number: it().number };
  const [busy, setBusy] = createSignal(false);
  const [detail, { refetch }] = createResource(
    () => it().updatedAt + ":" + st.forge?.fetchedAt,
    () => call("forge.detail", ref),
  );
  const [code, setCode] = createSignal(tab() === "code");
  const [diff, { refetch: retry }] = createResource(
    () => (code() && !issue() ? it().updatedAt + ":" + st.forge?.fetchedAt : false),
    () => call("forge.patch", ref),
  );
  const data = () => (detail.error ? undefined : detail());
  async function workspace(file?: string, line?: number) {
    if (busy()) return;
    setBusy(true);
    const revision = data();
    const rev = revision?.head;
    const source = it();
    const result = await attempt(call("forge.workspace", ref));
    setBusy(false);
    if (!result) return;
    const { session, head, diff, dirty } = result;
    if (file && rev && rev !== head) {
      toast("This PR changed. Showing the latest revision.");
      file = undefined;
    }
    setSt("sessions", session.id, session);
    openSession(session.id);
    setReviewTarget({
      id: session.id,
      item: source,
      head,
      diff,
      dirty,
      file,
      line,
      comments: rev === head ? revision?.comments : undefined,
    });
    openEditorWindow();
  }
  const comments = () => data()?.comments.filter((c) => c.body || c.state?.toUpperCase() !== "COMMENTED");
  const current = () => (issue() && tab() !== "timeline" ? "summary" : tab());
  return (
    <article class="review-detail">
      <header>
        <div class="review-meta">
          {KIND[it().kind]} · {it().repo} #{it().number} {it().draft ? " · Draft" : ""} {it().fork ? " · Fork" : ""}
          <span class="grow" />
          <button class="btn plain" onClick={() => external(it().url)}>
            Open in browser <Icon name="link" size={12} />
          </button>
        </div>
        <h2>{it().title}</h2>
        <div class="review-meta">
          <strong>{it().author}</strong>
          <Show when={it().branch}>
            <code>{it().branch}</code> → <code>{it().base}</code>
          </Show>
          <Show when={it().additions != null}>
            <span class="plus">+{it().additions}</span>
            <span class="minus">−{it().deletions}</span>
          </Show>
          <Show when={it().ci}>
            <CiDot ci={it().ci} />
            {CI[it().ci!]?.label}
          </Show>
          {it().review === "changes" ? "Changes requested" : it().review === "approved" ? "Approved" : ""}
          <For each={it().labels}>{(label) => <span class="badge">{label}</span>}</For>
        </div>
        <div class="review-actions">
          <Show
            when={local()}
            fallback={
              <button class="btn primary" disabled={cloning()} onClick={() => void clone(p.repo)}>
                {cloning() ? "Cloning…" : "Clone repository"}
              </button>
            }
          >
            <Show
              when={!issue()}
              fallback={
                <button class="btn primary" onClick={() => startFromIssue(p.repo, it())}>
                  Start from issue
                </button>
              }
            >
              <button class="btn primary" disabled={busy()} onClick={() => void workspace()}>
                <Icon name="pencil" size={14} />
                {busy() ? "Opening…" : "Open in Saturn"}
              </button>
              <button class="btn" onClick={() => void open(it(), "review")}>
                Review with agent
              </button>
              <Show when={session()}>
                {(id) => (
                  <button class="btn" onClick={() => openSession(id())}>
                    Go to session
                  </button>
                )}
              </Show>
            </Show>
          </Show>
          <Show when={it().kind === "review"}>
            <button class="btn" onClick={() => void approve(it())}>
              Approve…
            </button>
          </Show>
        </div>
      </header>
      <nav class="review-tabs" aria-label="Review sections">
        <For each={["summary", "code", "timeline", "commits"] as const}>
          {(name) => (
            <Show when={!issue() || name === "summary" || name === "timeline"}>
              <button
                aria-pressed={name === current()}
                onClick={() => {
                  if (name === "code") setCode(true);
                  setTab(name);
                }}
              >
                {{ summary: "Summary", code: "Code", timeline: "Timeline", commits: "Commits" }[name]}
                {name === "timeline"
                  ? " " + (comments()?.length ?? "")
                  : name === "commits"
                    ? " " + (data()?.commits.length ?? "")
                    : ""}
              </button>
            </Show>
          )}
        </For>
      </nav>
      <Show when={current() !== "code"}>
        <div class="review-scroll">
          <Show when={detail.loading}>
            <p class="hint">Loading review…</p>
          </Show>
          <Show when={detail.error}>
            <div class="notice bad">
              {String(detail.error)}{" "}
              <button class="btn" onClick={() => void refetch()}>
                Retry
              </button>
            </div>
          </Show>
          <For each={data()?.warnings}>{(msg) => <div class="notice bad">{msg}</div>}</For>
          <Show when={data()}>
            {(d) => (
              <>
                <Show when={current() === "summary"}>
                  <section class="review-note">
                    <div class="review-meta">
                      <strong>{it().author}</strong> updated {ago(it().updatedAt)}
                    </div>
                    <Show when={d().body} fallback={<p class="muted">No description provided.</p>}>
                      {(body) => <Markdown text={body()} />}
                    </Show>
                  </section>
                </Show>
                <Show when={current() === "timeline" || current() === "summary"}>
                  <For
                    each={comments()}
                    fallback={
                      <Show when={current() === "timeline"}>
                        <p class="hint">No comments or reviews yet.</p>
                      </Show>
                    }
                  >
                    {(c) => (
                      <section class="review-note">
                        <div class="review-meta">
                          <strong>{c.author}</strong>
                          {c.state?.toLowerCase().replaceAll("_", " ")} {c.at && new Date(c.at).toLocaleString()}
                          <Show when={c.path}>
                            {(path) => (
                              <button
                                class="btn plain"
                                disabled={!local() || busy()}
                                onClick={() => void workspace(path(), c.line ?? undefined)}
                              >
                                {path()}
                                {c.line ? ":" + c.line : ""}
                              </button>
                            )}
                          </Show>
                        </div>
                        <Show when={c.body}>{(body) => <Markdown text={body()} />}</Show>
                      </section>
                    )}
                  </For>
                </Show>
                <Show when={current() === "commits"}>
                  <For each={d().commits} fallback={<p class="hint">No commits available.</p>}>
                    {(c) => (
                      <section class="review-note">
                        <div class="review-meta">
                          <code title={c.sha}>{c.sha.slice(0, 8)}</code>
                          <strong>{c.author}</strong>
                          {c.at && new Date(c.at).toLocaleString()}
                        </div>
                        <div class="commit-message">{c.message}</div>
                      </section>
                    )}
                  </For>
                </Show>
              </>
            )}
          </Show>
        </div>
      </Show>
      <Show when={code() && !issue()}>
        <div class="review-code" classList={{ hidden: current() !== "code" }}>
          <Show
            when={!diff.error}
            fallback={
              <div class="notice bad">
                {String(diff.error)}{" "}
                <button class="btn" onClick={() => void retry()}>
                  Retry
                </button>
              </div>
            }
          >
            <Show
              when={!diff.loading && diff() !== undefined}
              fallback={<p class="hint pad">Loading changed files…</p>}
            >
              <ReviewDiff
                comments={data()?.comments}
                diff={diff()!}
                revision={itemKey(it()) + ":" + (data()?.head ?? it().updatedAt)}
                open={local() ? workspace : undefined}
              />
            </Show>
          </Show>
        </div>
      </Show>
    </article>
  );
}

export function ForgeView() {
  onMount(() => void refresh());
  const repos = () => st.forge?.repos ?? [];
  const scoped = () => repos().find((r) => key(r) === scope());
  const items = createMemo(() => {
    const text = query().trim().toLowerCase();
    return (st.forge?.items ?? [])
      .filter(
        (i) =>
          (!scoped() || scope() === i.forge + ":" + i.repo) &&
          (filter() === "all" ||
            filter() === i.kind ||
            (filter() === "needs" &&
              (i.kind === "review" || (i.kind === "pr" && (i.ci === "failure" || i.review === "changes"))))) &&
          (i.repo + " #" + i.number + " " + i.title + " " + i.author + " " + i.branch).toLowerCase().includes(text),
      )
      .sort((a, b) => b.updatedAt - a.updatedAt);
  });
  const item = () => items().find((i) => itemKey(i) === selected()) ?? items()[0];
  const repo = () => repos().find((r) => r.forge === item()?.forge && r.name === item()?.repo);
  return (
    <div class="page review-page">
      <div class="page-head">
        <PageTitle icon="forge">Code review</PageTitle>
        <For each={st.forge?.accounts}>
          {(a) => (
            <span class="account" title={a.error ?? a.host}>
              <span class={"dot " + (a.error ? "dot-bad" : "dot-ok")} />
              {a.user ?? a.id}
            </span>
          )}
        </For>
        <span class="grow" />
        <span class="muted small">
          {st.forge?.loading ? "Refreshing…" : st.forge?.fetchedAt ? "Updated " + ago(st.forge.fetchedAt) : ""}
        </span>
        <button
          class="icon-btn"
          disabled={st.forge?.loading}
          onClick={() => void refresh(true)}
          title="Refresh"
          aria-label="Refresh"
        >
          <Icon name="refresh" size={15} />
        </button>
      </div>
      <For each={st.forge?.accounts.filter((a) => a.error)}>
        {(a) => (
          <div class="notice bad">
            {a.id} · {a.error}
          </div>
        )}
      </For>
      <div class="review-split">
        <aside class="review-inbox">
          <input
            type="search"
            aria-label="Search forge"
            placeholder="Search pull requests and issues"
            value={query()}
            onInput={(e) => setQuery(e.currentTarget.value)}
          />
          <select aria-label="Repository" value={scope()} onChange={(e) => setScope(e.currentTarget.value)}>
            <option value="">All repositories</option>
            <For each={repos()}>
              {(r) => (
                <option value={key(r)} selected={key(r) === scope()}>
                  {r.name} · {r.forge}
                </option>
              )}
            </For>
          </select>
          <Segmented
            label="Filter"
            value={filter()}
            onChange={setFilter}
            options={[
              { id: "all", label: "All" },
              { id: "needs", label: "Needs me" },
              { id: "pr", label: "Mine" },
              { id: "issue", label: "Issues" },
            ]}
          />
          <div class="review-list">
            <For each={COLUMNS}>
              {(c) => {
                const rows = () => items().filter((i) => i.kind === c.kind);
                return (
                  <Show when={rows().length}>
                    <h3>
                      {c.title}
                      <span>{rows().length}</span>
                    </h3>
                    <For each={rows()}>
                      {(i) => (
                        <Row
                          it={i}
                          on={item() === i}
                          pick={() => {
                            if (item() !== i) setTab("summary");
                            select(itemKey(i));
                          }}
                        />
                      )}
                    </For>
                  </Show>
                );
              }}
            </For>
            <Show when={!items().length}>
              <p class="hint pad">{st.forge?.loading ? "Loading…" : "No matching reviews or issues."}</p>
            </Show>
          </div>
        </aside>
        <Show
          keyed
          when={item() && repo() && itemKey(item())}
          fallback={
            <div class="editor-empty">
              <Icon name="forge" size={30} />
              <strong>{scoped()?.name ?? "No review selected"}</strong>
              <Show when={scoped() && !scoped()?.projectId}>
                <button class="btn" disabled={cloning()} onClick={() => void clone(scoped()!)}>
                  Clone repository
                </button>
              </Show>
            </div>
          }
        >
          {(_key) => <Detail it={item()!} repo={repo()!} />}
        </Show>
      </div>
    </div>
  );
}
