// Adapted from T3 Code threadSearch, path and paletteSearch (MIT, see LICENSE-T3).
const LATIN_FOLDS: Record<string, string> = {
  Ŀ: "L",
  ŀ: "l",
  ŉ: "n",
  Đ: "D",
  đ: "d",
  Ð: "D",
  ð: "d",
  ß: "ss",
  ẞ: "SS",
  Ł: "L",
  ł: "l",
  Ø: "O",
  ø: "o",
  Æ: "AE",
  æ: "ae",
  Œ: "OE",
  œ: "oe",
  Þ: "TH",
  þ: "th",
  Ħ: "H",
  ħ: "h",
  ı: "i",
  ĸ: "q",
  Ŋ: "N",
  ŋ: "n",
  Ŧ: "T",
  ŧ: "t",
};
const LATIN_FOLD_PATTERN = new RegExp(`[${Object.keys(LATIN_FOLDS).join("")}]`, "g");

/** Folds accented Latin letters to ASCII ("tìm" -> "tim"); other scripts pass through. */
export function foldLatinDiacritics(text: string): string {
  if (!/[^\x00-\x7f]/.test(text)) return text;
  return text
    .replace(LATIN_FOLD_PATTERN, (letter) => LATIN_FOLDS[letter] ?? letter)
    .normalize("NFKD")
    .replace(/[\u0300-\u036f]/g, "");
}
const QUOTE_OR_SPACE = /["'`“”‘’\s]/;
const DOUBLE_QUOTE = /["“”]/;
// Without the quotes and spaces around a query, so its words never start or end with a
// quote: 'fix sidebar'. A loop: a pattern for mixed runs backtracks on a long run of quotes.
function unwrapQuery(query: string): string {
  let start = 0;
  let end = query.length;
  while (start < end && QUOTE_OR_SPACE.test(query[start]!)) start++;
  while (end > start && QUOTE_OR_SPACE.test(query[end - 1]!)) end--;
  return query.slice(start, end);
}

/** Double quotes around the whole query ask for its words together, as typed: "fix sidebar". */
function isExactQuery(query: string): boolean {
  const trimmed = query.trim();
  return trimmed.length > 2 && DOUBLE_QUOTE.test(trimmed[0]!) && DOUBLE_QUOTE.test(trimmed.at(-1)!);
}

/** `text` folded like a query's words, with its quotes kept and whitespace collapsed. */
export function foldWords(text: string): string {
  return text.normalize("NFC").toLowerCase()
    .split(/\s+/)
    .filter((token) => token.length > 0)
    .join(" ");
}

function foldQueryWords(query: string): string {
  return foldWords(unwrapQuery(query));
}

/**
 * Folded, whitespace-collapsed query; empty when there is nothing to match.
 * An exact query keeps straight double quotes around its words, so scoring sees it.
 */
export function foldSearchQuery(query: string): string {
  const words = foldQueryWords(query);
  return words.length > 0 && isExactQuery(query) ? `"${words}"` : words;
}
// Pickers test one query against every title, so the last query's words are kept (long pastes are not).
let lastTitleSearch: { readonly query: string; readonly words: ReadonlyArray<string> } | undefined;

function titleQueryWords(query: string): ReadonlyArray<string> {
  if (lastTitleSearch?.query === query) return lastTitleSearch.words;
  // Locale-free like the server: Turkish casing would turn the folded "I" of "İ" into "ı".
  const needle = foldSearchQuery(foldLatinDiacritics(query));
  // An exact query ("fix sidebar") matches its words together; otherwise each word matches anywhere.
  const words =
    needle.length === 0 ? [] : needle.startsWith('"') ? [needle.slice(1, -1)] : needle.split(" ");
  if (query.length <= 1024) lastTitleSearch = { query, words };
  return words;
}

/**
 * Local title filter for pickers that also show server title search results.
 * Folds like the server search, so it keeps the older threads that search returned.
 */
export function threadTitleMatchesQuery(title: string, query: string): boolean {
  const words = titleQueryWords(query);
  if (words.length === 0) return true;
  const folded = foldWords(foldLatinDiacritics(title));
  return words.every((word) => folded.includes(word));
}
export interface ShownOrder {
  readonly query: string;
  readonly keys: ReadonlyArray<string>;
  /** How many of `keys` are on screen; only those hold their places. */
  readonly shown: number;
  /** The match that leads; see `leadFor`. */
  readonly lead: string | null;
}

// Rows past the limit a slower environment's best matches may take.
const LATE_ROOM = 3;

/**
 * Re-ranks freely until `locked` (the settle window or user interaction), so faster environments
 * never lock out slower ones. Then shown rows and the lead hold their places, since a late result
 * above them would move the pointer or keyboard target. Reuses `previous` when unchanged.
 */
export function nextShownOrder(
  previous: ShownOrder | null,
  query: string,
  ranked: ReadonlyArray<string>,
  limit: number,
  options?: {
    readonly locked?: boolean;
    /** Whether a match may lead: a word match in another thread than the open and listed ones. */
    readonly canLead?: (key: string) => boolean;
  },
): ShownOrder {
  const locked = options?.locked ?? previous?.query === query;
  const heldLead = previous?.query === query ? previous.lead : null;
  const lead =
    ranked.find((key) => (locked ? key === heldLead : options?.canLead?.(key) === true)) ?? null;
  if (previous?.query !== query || options?.locked === false) {
    const shown = Math.min(limit, ranked.length);
    if (
      previous?.query === query &&
      shown === previous.shown &&
      lead === previous.lead &&
      ranked.length === previous.keys.length &&
      ranked.every((key, index) => key === previous.keys[index])
    ) {
      return previous;
    }
    return { query, keys: ranked, shown, lead };
  }
  const listed = new Set(ranked);
  const kept = previous.keys.slice(0, previous.shown).filter((key) => listed.has(key));
  const held = new Set(kept);
  const seen = new Set(previous.keys);
  const rest = ranked.filter((key) => !held.has(key));
  const arrived = rest.filter((key) => !seen.has(key)).length;
  const keys = [...kept, ...rest];
  const shown = Math.min(
    keys.length,
    limit + LATE_ROOM,
    Math.max(limit, kept.length + Math.min(arrived, LATE_ROOM)),
  );
  const unchanged =
    shown === previous.shown &&
    lead === previous.lead &&
    keys.length === previous.keys.length &&
    keys.every((key, index) => key === previous.keys[index]);
  return unchanged ? previous : { query, keys, shown, lead };
}
