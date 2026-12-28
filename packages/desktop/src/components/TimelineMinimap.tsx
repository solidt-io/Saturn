import { For, Show, createMemo, createSignal, onCleanup, onMount } from "solid-js";
import {
  resolveTimelineMinimapHeightStyle, resolveTimelineMinimapIndexFromPointer, resolveTimelineMinimapMarkCount,
  resolveTimelineMinimapMarkIndex, resolveTimelineMinimapTopPercent,
} from "../t3/minimap.ts";

export function TimelineMinimap(p: {
  prompts: readonly { id: string; prompt: string }[];
  current?: string;
  jump: (key: string) => void;
}) {
  let rail!: HTMLDivElement;
  const [height, setHeight] = createSignal(0);
  const [hover, setHover] = createSignal<number | null>(null);
  const count = () => p.prompts.length;
  const marks = createMemo(() => Array.from({ length: resolveTimelineMinimapMarkCount(count(), height()) }, (_, i) => i));
  const current = () => Math.max(0, p.prompts.findIndex(entry => entry.id === p.current));
  const active = createMemo(() => resolveTimelineMinimapMarkIndex(hover() ?? current(), count(), marks().length));
  const indexAt = (e: MouseEvent) => {
    const rect = rail.getBoundingClientRect();
    return resolveTimelineMinimapIndexFromPointer({ itemCount: count(), railHeight: rect.height, railTop: rect.top, pointerY: e.clientY });
  };
  onMount(() => {
    const observer = new ResizeObserver(() => setHeight(rail.clientHeight));
    observer.observe(rail);
    onCleanup(() => observer.disconnect());
  });
  return (
    <div ref={rail} class="turn-rail" role="slider" aria-label="Conversation turns" aria-orientation="vertical"
      aria-valuemin={1} aria-valuemax={count()} aria-valuenow={current() + 1} tabIndex={0}
      style={{ height: resolveTimelineMinimapHeightStyle(count()) }}
      onMouseMove={e => setHover(indexAt(e))} onMouseLeave={() => setHover(null)}
      onClick={e => { const i = indexAt(e); if (i !== null) p.jump(p.prompts[i].id); }}
      onKeyDown={e => {
        const i = { ArrowUp: current() - 1, ArrowDown: current() + 1, Home: 0, End: count() - 1 }[e.key];
        if (i === undefined) return;
        e.preventDefault();
        if (p.prompts[i]) p.jump(p.prompts[i].id);
      }}>
      <For each={marks()}>{i => <span classList={{ active: i === active() }}
        style={{ top: resolveTimelineMinimapTopPercent(i, marks().length) + "%" }} />}</For>
      <Show when={hover() !== null}>
        <div class="turn-preview" style={{ top: resolveTimelineMinimapTopPercent(hover()!, count()) + "%" }}>
          {p.prompts[hover()!]?.prompt.slice(0, 180)}
        </div>
      </Show>
    </div>
  );
}
