// Adapted from T3 Code composerFocusRedirect.ts, MIT. See LICENSE-T3.
export const TYPE_TO_FOCUS_EDITABLE_SELECTOR = [
  "input",
  "textarea",
  "select",
  '[contenteditable="true"]',
  '[contenteditable="plaintext-only"]',
  '[role="textbox"]',
].join(",");
const TYPE_TO_FOCUS_INTERACTIVE_SELECTOR = [
  "button",
  "a[href]",
  "summary",
  "audio[controls]",
  "video[controls]",
  '[role="application"]',
  '[role="button"]',
  '[role="checkbox"]',
  '[role="menuitem"]',
  '[role="option"]',
  '[role="radio"]',
  '[role="switch"]',
  '[role="tab"]',
].join(",");

export function shouldRedirectInputToComposer(event: Event) {
  if (event.defaultPrevented || document.querySelector('[data-popover="open"], .overlay, [aria-modal="true"]')) return false;
  const target = event.target;
  if (!(target instanceof Element)) return false;
  if (target !== document.body && !target.closest(".chat:not(.hidden) .timeline-viewport")) return false;
  return !target.closest([TYPE_TO_FOCUS_EDITABLE_SELECTOR, TYPE_TO_FOCUS_INTERACTIVE_SELECTOR,
    '.chat-approval', '[role="slider"]'].join(","));
}

export function shouldTypeToFocusComposer(event: KeyboardEvent): boolean {
  if (event.isComposing || event.keyCode === 229) return false;
  if (event.metaKey || event.ctrlKey || event.altKey) return false;
  if (!/^.$/u.test(event.key)) return false;
  if (!shouldRedirectInputToComposer(event)) return false;
  return true;
}
