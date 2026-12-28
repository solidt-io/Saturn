import { For, Show } from "solid-js";
import type { Access, ChatDriver } from "@saturn/protocol";
import { Popover } from "../ui/Popover.tsx";
import { Icon } from "../ui/Icon.tsx";

export function effectiveAccess(driver: ChatDriver | null | undefined, access: Access) {
  return driver === "acp" && access === "auto" ? "ask" : access;
}

export function AccessPicker(p: {
  driver?: ChatDriver | null;
  value: Access;
  disabled?: boolean;
  change: (value: Access) => void;
}) {
  const value = () => effectiveAccess(p.driver, p.value);
  const choices = (): { value: Access; label: string; title: string }[] => [
    { value: "ask", label: "Ask first", title: p.driver === "pi"
      ? "Allow built-in reads. Confirm edits, commands and other tools."
      : "Ask when the agent needs approval." },
    { value: "auto", label: p.driver === "pi" ? "Auto edits" : "Auto", title: p.driver === "pi"
      ? "Allow built-in reads and workspace edits. Confirm commands and other tools. Pi extensions still apply."
      : "The agent’s reviewer evaluates requests and asks when unsure." },
    { value: "full", label: "Full access", title: p.driver === "pi"
      ? "Skip Saturn’s tool confirmations. Pi extensions still apply."
      : "Run commands and edit files without asking." },
  ];
  const selected = () => choices().find(a => a.value === value())!;
  return (
    <Popover label="Access" class={value() === "full" ? "warn" : ""} title={selected().title}
      disabled={p.disabled} face={<span>{selected().label}</span>}>
      {(close) => <For each={choices().filter(a => p.driver !== "acp" || a.value !== "auto")}>
        {a => <button role="menuitemradio" aria-checked={value() === a.value}
          classList={{ "ns-item": true, "ns-desc": true, on: value() === a.value }}
          onClick={() => { close(); if (value() !== a.value) p.change(a.value); }}>
          <span><b>{a.label}</b><span class="muted small">{a.title}</span></span>
          <Show when={value() === a.value}><Icon name="check" /></Show>
        </button>}
      </For>}
    </Popover>
  );
}
