import { createEffect, createSignal, onCleanup, onMount } from "solid-js";
import { resolveTimelineIsAtEnd, TIMELINE_MINIMAP_TARGET_OFFSET } from "../t3/minimap.ts";
import { createPageScrollController, getTimelinePageScrollKey } from "../t3/pageScrollController.ts";
import {
  observeTimelineRun, readTimelinePosition, rememberTimelinePosition,
  type TimelineRunObservation, type TimelineScrollMode,
} from "../t3/timelineScrollAnchoring.ts";

// Keeps T3's per-thread position for the DOM rows rendered by Solid. The list follows its end until the reader
// scrolls up, and again once they are back down or send a message.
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
  let last = 0;
  let height = 0;
  let held = false;
  let frame = 0;
  let restored = false;
  const bottom = () => {
    mode = "following-end";
    list().scrollTop = list().scrollHeight;
    last = list().scrollTop;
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
    if (mode === "following-end" && !held) bottom();
    height = el.scrollHeight;
    setOverflow(height > el.clientHeight + 1);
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
    if (next.anchorMessageId) mode = "following-end";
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
      // Output can arrive between a scroll and its event: only moving up means the reader left the end, and moving
      // down to where the end last was counts as reaching it.
      const gap = el.scrollHeight - el.scrollTop - el.clientHeight;
      if (el.scrollTop < last - 1 && gap > 1) mode = "free-scrolling";
      else if (atEnd || (el.scrollTop > last && el.scrollTop + el.clientHeight >= height - 1)) {
        mode = "following-end";
        schedule();
      }
      last = el.scrollTop;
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
    const manual = () => pages.dispose();
    // Text being selected stays still. A press on the scrollbar targets the list itself and may never report its release.
    const press = (e: PointerEvent) => { manual(); held = e.target !== el; };
    const release = () => {
      if (!held) return;
      held = false;
      schedule();
    };
    const keyup = (e: KeyboardEvent) => pages.handleKeyUp(e.key);
    const resize = new ResizeObserver(schedule);
    resize.observe(el);
    resize.observe(el.firstElementChild!);
    el.addEventListener("scroll", scroll);
    el.addEventListener("wheel", manual, { passive: true });
    el.addEventListener("touchstart", manual, { passive: true });
    el.addEventListener("pointerdown", press);
    window.addEventListener("pointerup", release);
    window.addEventListener("pointercancel", release);
    window.addEventListener("blur", release);
    window.addEventListener("keyup", keyup);
    window.addEventListener("blur", pages.releaseActiveKey);
    onCleanup(() => {
      resize.disconnect();
      pages.dispose();
      cancelAnimationFrame(frame);
      el.removeEventListener("scroll", scroll);
      el.removeEventListener("wheel", manual);
      el.removeEventListener("touchstart", manual);
      el.removeEventListener("pointerdown", press);
      window.removeEventListener("pointerup", release);
      window.removeEventListener("pointercancel", release);
      window.removeEventListener("blur", release);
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
