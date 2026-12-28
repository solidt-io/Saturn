import { createEffect, createSignal, onCleanup, onMount } from "solid-js";
import { resolveTimelineIsAtEnd, TIMELINE_MINIMAP_TARGET_OFFSET } from "../t3/minimap.ts";
import { createPageScrollController, getTimelinePageScrollKey } from "../t3/pageScrollController.ts";
import {
  CHAT_TIMELINE_ANCHOR_OFFSET, observeTimelineRun, readTimelinePosition, rememberTimelinePosition,
  type TimelineRunObservation, type TimelineScrollMode,
} from "../t3/timelineScrollAnchoring.ts";

// Adapt T3's per-thread anchoring to the DOM rows rendered by Solid.
export function useTimeline(id: string, list: () => HTMLElement, visible: () => boolean,
  ready: () => boolean, lastUser: () => string | null) {
  const [away, setAway] = createSignal(false);
  const [overflow, setOverflow] = createSignal(false);
  const [current, setCurrent] = createSignal<string>();
  const nearEnd = (el: HTMLElement) => !!resolveTimelineIsAtEnd({
    contentLength: el.scrollHeight, scroll: el.scrollTop, scrollLength: el.clientHeight,
  });
  const jump = (key: string) => {
    const row = list().querySelector<HTMLElement>('[data-message="' + CSS.escape(key) + '"]');
    if (!row) return;
    pages.dispose();
    mode = "free-scrolling";
    list().scrollTop += top(row) - TIMELINE_MINIMAP_TARGET_OFFSET;
    setCurrent(key);
  };
  let mode: TimelineScrollMode = "following-end";
  let observation: TimelineRunObservation | null = null;
  let anchor: string | null = null;
  let frame = 0;
  let restored = false;
  const bottom = () => {
    mode = "following-end";
    list().scrollTop = list().scrollHeight;
    setAway(false);
  };
  const top = (row: HTMLElement) => row.getBoundingClientRect().top - list().getBoundingClientRect().top;
  const layout = () => {
    if (!visible() || !ready() || !list().clientHeight) return;
    const el = list();
    const row = (key: string) => el.querySelector<HTMLElement>('[data-message="' + CSS.escape(key) + '"]');
    if (!restored) {
      restored = true;
      const saved = readTimelinePosition(id);
      if (saved && !saved.atEnd) {
        mode = "free-scrolling";
        const target = row(saved.rowId);
        el.scrollTop = target ? el.scrollTop + top(target) - saved.offsetWithinRow : saved.scrollOffset;
      }
    }
    if (mode === "following-end") bottom();
    if (mode === "anchoring-new-turn" && anchor) {
      const target = row(anchor);
      if (target) el.scrollTop += top(target) - CHAT_TIMELINE_ANCHOR_OFFSET;
    }
    setOverflow(el.scrollHeight > el.clientHeight + 1);
    setAway(!nearEnd(el));
  };
  const schedule = () => {
    cancelAnimationFrame(frame);
    frame = requestAnimationFrame(layout);
  };
  createEffect(() => {
    if (!visible()) return;
    const messageId = lastUser();
    const next = observeTimelineRun(observation, {
      threadKey: id, hydrated: ready(), runId: messageId, messageId, queued: false,
    });
    observation = next.observation;
    if (next.anchorMessageId) {
      anchor = next.anchorMessageId;
      mode = "anchoring-new-turn";
    }
    schedule();
  });
  const pages = createPageScrollController({
    getContainer: list, getScrollPaddingBottomPx: () => 0,
    onScrollStart: () => { mode = "free-scrolling"; },
  });
  onMount(() => {
    const el = list();
    const scroll = () => {
      if (!visible() || !restored || !el.clientHeight) return;
      const atEnd = nearEnd(el);
      if (mode !== "anchoring-new-turn") mode = atEnd ? "following-end" : "free-scrolling";
      setAway(!atEnd);
      const rows = el.querySelectorAll<HTMLElement>("[data-message]");
      let lo = 0, hi = rows.length;
      while (lo < hi) {
        const mid = (lo + hi) >>> 1;
        if (top(rows[mid]) <= 0) lo = mid + 1;
        else hi = mid;
      }
      const row = rows[Math.max(0, lo - 1)];
      const users = el.querySelectorAll<HTMLElement>(".chat-user[data-message]");
      let first = 0, end = users.length;
      while (first < end) {
        const mid = (first + end) >>> 1;
        if (top(users[mid]) <= TIMELINE_MINIMAP_TARGET_OFFSET + 1) first = mid + 1;
        else end = mid;
      }
      setCurrent(users[atEnd ? users.length - 1 : Math.max(0, first - 1)]?.dataset.message);
      rememberTimelinePosition(id, { rowId: row?.dataset.message ?? "", offsetWithinRow: row ? top(row) : 0,
        scrollOffset: el.scrollTop, atEnd }, mode === "following-end");
    };
    const manual = () => { mode = "free-scrolling"; pages.dispose(); };
    const keyup = (e: KeyboardEvent) => pages.handleKeyUp(e.key);
    const resize = new ResizeObserver(schedule);
    resize.observe(el);
    resize.observe(el.firstElementChild!);
    el.addEventListener("scroll", scroll);
    el.addEventListener("wheel", manual, { passive: true });
    el.addEventListener("touchstart", manual, { passive: true });
    el.addEventListener("pointerdown", manual);
    window.addEventListener("keyup", keyup);
    window.addEventListener("blur", pages.releaseActiveKey);
    onCleanup(() => {
      resize.disconnect();
      pages.dispose();
      cancelAnimationFrame(frame);
      el.removeEventListener("scroll", scroll);
      el.removeEventListener("wheel", manual);
      el.removeEventListener("touchstart", manual);
      el.removeEventListener("pointerdown", manual);
      window.removeEventListener("keyup", keyup);
      window.removeEventListener("blur", pages.releaseActiveKey);
    });
  });
  const keydown = (e: KeyboardEvent, ta: HTMLTextAreaElement) => {
    const { altKey, ctrlKey, metaKey, shiftKey, isComposing, key, keyCode, defaultPrevented } = e;
    const { scrollHeight, scrollTop, clientHeight } = ta;
    const action = getTimelinePageScrollKey({ altKey, ctrlKey, metaKey, shiftKey, isComposing, key, keyCode,
      defaultPrevented, scrollHeight, scrollTop, clientHeight, composerEmpty: !ta.value });
    if (!action) return;
    e.preventDefault();
    if (action === "End") bottom();
    else if (action === "Home") { mode = "free-scrolling"; list().scrollTop = 0; }
    else pages.handleKeyDown(action);
  };
  return { away, bottom, keydown, jump, current, overflow };
}
