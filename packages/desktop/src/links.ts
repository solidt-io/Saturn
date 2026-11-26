import type { SearchEngine } from "./prefs.ts";

const SEARCH: Record<SearchEngine, string> = {
  duckduckgo: "https://duckduckgo.com/?q=",
  google: "https://www.google.com/search?q=",
  kagi: "https://kagi.com/search?q=",
  startpage: "https://www.startpage.com/do/search?query=",
};

const PRIVATE = [/^localhost$/, /\.localhost$/, /^127\./, /^10\./, /^192\.168\./, /^172\.(1[6-9]|2\d|3[01])\./, /^0\.0\.0\.0$/, /^\[?::1\]?$/, /\.local$/];

function hostOf(url: string): string | null {
  try {
    return new URL(url).hostname.toLowerCase();
  } catch {
    return null;
  }
}

/** localhost and addresses on a private network: the dev servers and previews you most likely want next to a session. */
export function isLocal(url: string): boolean {
  const h = hostOf(url);
  return !!h && PRIVATE.some((r) => r.test(h));
}

/** What you typed in the address field: an address as it is, something that looks like a host with http(s) in front,
 * and anything else as a search. */
export function addressOf(input: string, engine: SearchEngine): string {
  const t = input.trim();
  if (/^(https?|file|about):/i.test(t)) return t;
  if (!/\s/.test(t) && /^([\w-]+\.)+[a-z]{2,}(:\d+)?(\/.*)?$|^(localhost|\d{1,3}(\.\d{1,3}){3}|\[[\d:a-f]+\])(:\d+)?(\/.*)?$/i.test(t)) {
    const url = `https://${t}`;
    return isLocal(url) ? `http://${t}` : url;
  }
  return SEARCH[engine] + encodeURIComponent(t);
}
