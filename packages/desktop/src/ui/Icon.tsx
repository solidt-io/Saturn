import { ICONS } from "./icons.ts";

export type IconName = keyof typeof ICONS;

const FILLED = new Set<IconName>(["play", "stop", "more", "record"]);

export function Icon(p: { name: IconName; size?: number; class?: string; title?: string }) {
  const s = (): number => p.size ?? 16;
  return (
    <svg
      class={`icon${FILLED.has(p.name) ? " filled" : ""}${p.class ? ` ${p.class}` : ""}`}
      width={s()}
      height={s()}
      viewBox="0 0 24 24"
      aria-hidden={p.title ? undefined : "true"}
      role={p.title ? "img" : undefined}
      innerHTML={(p.title ? `<title>${p.title}</title>` : "") + ICONS[p.name]}
    />
  );
}

export function PageTitle(p: { icon: IconName; children: string }) {
  return (
    <h1 class="page-title">
      <span class="space-icon"><Icon name={p.icon} /></span>
      {p.children}
    </h1>
  );
}
