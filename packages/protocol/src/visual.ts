import type { DesignComponent, DesignComponentKind } from "./index.ts";

export const CANVAS_WIDTH = 1200;
export const CANVAS_HEIGHT = 800;
export const MAX_COMPONENTS = 100;

const kinds = new Set<DesignComponentKind>(["button", "input", "text"]);
const idPattern = /^[A-Za-z0-9_-]+$/;
const encoder = new TextEncoder();

function escapeHtml(value: string): string {
  return value
    .replaceAll("&", "&amp;")
    .replaceAll("<", "&lt;")
    .replaceAll(">", "&gt;")
    .replaceAll('"', "&quot;")
    .replaceAll("'", "&#39;");
}

export function validateComponents(components: readonly DesignComponent[]): string | undefined {
  if (components.length > MAX_COMPONENTS) return "Too many visual components";
  const ids = new Set<string>();
  for (const component of components) {
    if (!component || typeof component !== "object") return "Invalid visual component";
    if (
      typeof component.id !== "string" ||
      component.id.length === 0 ||
      component.id.length > 128 ||
      !idPattern.test(component.id) ||
      ids.has(component.id)
    ) {
      return "Visual component ids must be unique and url-safe";
    }
    ids.add(component.id);
    if (typeof component.kind !== "string" || !kinds.has(component.kind)) return "Invalid visual component kind";
    if (typeof component.text !== "string" || encoder.encode(component.text).length > 4096) {
      return "Visual component text is too long";
    }
    const geometry = [component.x, component.y, component.w, component.h];
    if (geometry.some((value) => typeof value !== "number" || !Number.isInteger(value))) {
      return "Visual component geometry must use integers";
    }
    if (
      component.x < 0 ||
      component.y < 0 ||
      component.w <= 0 ||
      component.h <= 0 ||
      component.x + component.w > CANVAS_WIDTH ||
      component.y + component.h > CANVAS_HEIGHT
    ) {
      return `Visual component is outside the ${CANVAS_WIDTH} by ${CANVAS_HEIGHT} canvas`;
    }
  }
}

export function visualSource(components: readonly DesignComponent[]): { html: string; css: string } {
  const invalid = validateComponents(components);
  if (invalid) throw new Error(invalid);
  const html = ['<div id="visual-canvas">'];
  const css = [
    `#visual-canvas { position: relative; width: ${CANVAS_WIDTH}px; height: ${CANVAS_HEIGHT}px; overflow: hidden; background: #ffffff; }`,
  ];
  for (const component of components) {
    const id = escapeHtml(component.id);
    const text = escapeHtml(component.text);
    const selector = `[id="${id}"]`;
    if (component.kind === "button") {
      html.push(`  <button id="${id}" type="button">${text}</button>`);
      css.push(
        `${selector} { position: absolute; left: ${component.x}px; top: ${component.y}px; width: ${component.w}px; height: ${component.h}px; box-sizing: border-box; font-family: sans-serif; border: 0; border-radius: 12px; background: #6751e8; color: #ffffff; font-size: 24px; font-weight: 600; padding: 12px 20px; }`,
      );
    } else if (component.kind === "input") {
      html.push(`  <input id="${id}" type="text" value="${text}" aria-label="${text}" />`);
      css.push(
        `${selector} { position: absolute; left: ${component.x}px; top: ${component.y}px; width: ${component.w}px; height: ${component.h}px; box-sizing: border-box; font-family: sans-serif; border: 2px solid #b9b9c7; border-radius: 10px; background: #ffffff; color: #242135; font-size: 22px; padding: 10px 14px; }`,
      );
    } else {
      html.push(`  <div id="${id}">${text}</div>`);
      css.push(
        `${selector} { position: absolute; left: ${component.x}px; top: ${component.y}px; width: ${component.w}px; height: ${component.h}px; box-sizing: border-box; font-family: sans-serif; color: #242135; font-size: 28px; line-height: 1.25; }`,
      );
    }
  }
  html.push("</div>");
  return { html: html.join("\n"), css: css.join("\n") };
}
