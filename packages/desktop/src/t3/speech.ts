// From T3 Code readAloud.ts (MIT, LICENSE-T3).
const CLOSING_GUILLEMET = /(?:[ \u00a0\u202f]*»["'”’)\]]*)?/u.source;
const CLOSING_MARKS = /["'”’“)\]）」』]*/u.source + CLOSING_GUILLEMET;
const SPACED_END = `[.!?۔।॥]${CLOSING_MARKS}`;
const CJK_END = /[。！？]["'”’）」』]?[”’）」』]*/u.source;
const ARABIC_QUESTION = /؟["'”’)\]]?[”’)\]]*/u.source + CLOSING_GUILLEMET;
// Playback can restart after an Arabic question mark without a space. Audio chunks
// need a word boundary there so alignment can still find the whole word.
const CHUNK_END = new RegExp(
  String.raw`(?:${SPACED_END}|${ARABIC_QUESTION})(?=\s)|${CJK_END}`,
  "gu",
);
export function splitReadAloudSpans(text: string, limit = 3500) {
  const spans: Array<{ readonly start: number; readonly text: string }> = [];
  let rest = text.trim();
  let offset = text.length - text.trimStart().length;
  while (rest.length > limit) {
    const part = rest.slice(0, limit);
    let at = 0;
    for (const match of rest.slice(0, limit + 1).matchAll(CHUNK_END)) {
      const end = match.index + match[0].length;
      if (end <= limit) at = end;
    }
    if (!at) at = part.lastIndexOf(" ");
    if (at <= 0) at = limit;
    if (/[\uD800-\uDBFF]/.test(rest[at - 1] ?? "")) at--;
    spans.push({ start: offset, text: rest.slice(0, at).trim() });
    const next = rest.slice(at);
    rest = next.trim();
    offset += at + next.length - next.trimStart().length;
  }
  if (rest) spans.push({ start: offset, text: rest });
  return spans;
}
