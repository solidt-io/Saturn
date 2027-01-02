import { For, Show, createEffect, createMemo, createSignal, onCleanup, onMount } from "solid-js";
import type { GitHubContributionDay, GitHubContributions } from "@saturn/protocol";
import { call, st } from "../state.ts";
import { prefs } from "../prefs.ts";

const CELL_PX = 9;
const GAP_PX = 3;
const MIN_WEEKS = 10;

export function SidebarGitHubActivity() {
  const enabled = () => prefs().sidebar_github;
  const [data, setData] = createSignal<GitHubContributions | null>(null);
  const [err, setErr] = createSignal("");
  const [hovered, setHovered] = createSignal<GitHubContributionDay | null>(null);
  const [weeksCap, setWeeksCap] = createSignal(18);
  let container: HTMLDivElement | undefined;

  let inFlight = false;
  const load = (refresh = false) => {
    if (!enabled() || st.conn !== "open" || inFlight) return;
    inFlight = true;
    void call("github.contributions", { refresh })
      .then((res) => {
        setData(res);
        setErr("");
      })
      .catch((e: Error) => {
        if (!data()) setErr(e.message || "GitHub unavailable");
      })
      .finally(() => {
        inFlight = false;
      });
  };

  createEffect(() => {
    if (enabled() && st.conn === "open") load(false);
  });

  onMount(() => {
    const timer = setInterval(() => load(false), 30 * 60_000);
    const onFocus = () => load(false);
    window.addEventListener("focus", onFocus);
    let ro: ResizeObserver | undefined;
    if (container) {
      ro = new ResizeObserver((entries) => {
        const w = entries[0]?.contentRect.width ?? 220;
        setWeeksCap(Math.max(MIN_WEEKS, Math.floor((w + GAP_PX) / (CELL_PX + GAP_PX))));
      });
      ro.observe(container);
    }
    onCleanup(() => {
      clearInterval(timer);
      window.removeEventListener("focus", onFocus);
      ro?.disconnect();
    });
  });

  const weeks = createMemo(() => {
    const days = data()?.days;
    if (!days?.length) return [] as GitHubContributionDay[][];
    const cols: GitHubContributionDay[][] = [];
    for (let i = 0; i < days.length; i += 7) cols.push(days.slice(i, i + 7));
    return cols.slice(-weeksCap());
  });

  return (
    <Show when={enabled()}>
      <div class="gh-year" ref={container} aria-label="GitHub contributions">
        <Show
          when={data()}
          fallback={
            <div class="gh-year-head">
              <span>{err() ? err() : "Loading GitHub year…"}</span>
            </div>
          }
        >
          {(gh) => (
            <>
              <div class="gh-year-head">
                <span>
                  <strong>{gh().total.toLocaleString()}</strong> in the last year
                </span>
                <button
                  class="linkish small"
                  title="Refresh GitHub contributions"
                  onClick={() => load(true)}
                >
                  @{gh().login}
                </button>
              </div>
              <div
                class="gh-year-grid"
                onMouseLeave={() => setHovered(null)}
              >
                <For each={weeks()}>
                  {(col) => (
                    <div class="gh-year-col">
                      <For each={col}>
                        {(day) => (
                          <span
                            class="gh-cell"
                            data-level={day.level}
                            title={`${day.count} contribution${day.count === 1 ? "" : "s"} on ${day.date}`}
                            onMouseEnter={() => setHovered(day)}
                          />
                        )}
                      </For>
                    </div>
                  )}
                </For>
              </div>
              <Show when={hovered()}>
                {(d) => (
                  <div class="gh-year-tip">
                    {d().count} contribution{d().count === 1 ? "" : "s"} · {d().date}
                  </div>
                )}
              </Show>
            </>
          )}
        </Show>
      </div>
    </Show>
  );
}
