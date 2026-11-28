import * as SecureStore from "expo-secure-store";

/** A saturnd the phone talks to, as `saturn pair` hands it over. */
export interface Pairing {
  name: string;
  url: string;
  token: string;
}

const KEY = "saturn.machines";

export async function loadPairings(): Promise<Pairing[]> {
  try {
    const raw = await SecureStore.getItemAsync(KEY);
    const list: unknown = raw ? JSON.parse(raw) : [];
    return Array.isArray(list) ? list.filter(isPairing) : [];
  } catch {
    return [];
  }
}

export async function savePairings(list: Pairing[]): Promise<void> {
  await SecureStore.setItemAsync(KEY, JSON.stringify(list));
}

function isPairing(x: unknown): x is Pairing {
  const p = x as Pairing;
  return !!p && typeof p.name === "string" && typeof p.url === "string" && typeof p.token === "string";
}

/** `saturn://pair?url=…&token=…&name=…`, from the QR code or pasted. Null when it is not one. */
export function parsePairLink(text: string): { url: string; token: string; name: string | null } | null {
  const m = /^saturn:\/\/pair\?(.*)$/.exec(text.trim());
  if (!m) return null;
  const q = query(m[1]);
  return q.url && q.token && /^wss?:\/\//.test(q.url) ? { url: q.url, token: q.token, name: q.name || null } : null;
}

function query(s: string): Record<string, string> {
  const out: Record<string, string> = {};
  for (const part of s.split("&")) {
    const i = part.indexOf("=");
    if (i < 0) continue;
    try {
      out[decodeURIComponent(part.slice(0, i))] = decodeURIComponent(part.slice(i + 1).replace(/\+/g, " "));
    } catch {}
  }
  return out;
}
