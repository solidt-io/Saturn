import { For, Show, onCleanup, onMount } from "solid-js";
import { st } from "../state.ts";
import { type Mount, type SlotName, pluginViews, report, slotEntries, viewKey } from "../plugins.ts";

/** A box a plugin fills with its own DOM. What mount returns runs when the box goes away. */
export function Mounted(p: { owner: string; mount: Mount; class?: string }) {
  let el!: HTMLDivElement;
  onMount(() => {
    try {
      const d = p.mount(el);
      if (typeof d === "function")
        onCleanup(() => {
          try {
            d();
          } catch (e) {
            report(p.owner, e);
          }
        });
    } catch (e) {
      report(p.owner, e);
    }
  });
  return <div ref={el} class={p.class ?? "plugin-mount"} data-plugin={p.owner} />;
}

export function Slot(p: { name: SlotName }) {
  return (
    <Show when={slotEntries(p.name).length}>
      <div class="slot" data-slot={p.name}>
        <For each={slotEntries(p.name)}>{(e) => <Mounted owner={e.owner} mount={e.mount} />}</For>
      </div>
    </Show>
  );
}

export function PluginPage() {
  const view = () => pluginViews().find((v) => viewKey(v) === st.view);
  return (
    <Show
      when={view()}
      keyed
      fallback={
        <div class="page">
          <p class="muted">This plugin page is not there. Its plugin may be off or still loading.</p>
        </div>
      }
    >
      {(v) => (
        <div class="page plugin-page">
          <Mounted owner={v.owner} mount={v.mount} class="plugin-view" />
        </div>
      )}
    </Show>
  );
}
