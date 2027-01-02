const NON_SLUG = /[^a-z0-9]+/g;

export function slugMax(text: string, max = 48): string {
  const plain = text.normalize("NFKD").replace(/[\u0300-\u036f]/g, "");
  const s = plain.toLowerCase().replace(NON_SLUG, "-").replace(/^-+|-+$/g, "");
  const cut = s.slice(0, max).replace(/-+$/g, "");
  return cut || "session";
}

export function slug(text: string): string {
  return slugMax(text, 48);
}

export function branchSlug(text: string): string {
  let out = "";
  let dash = false;
  for (const c of text) {
    if (/[\p{L}\p{N}_.-]/u.test(c)) {
      out += c;
      dash = false;
    } else if (!dash) {
      out += "-";
      dash = true;
    }
  }
  const trimmed = out.replace(/^-+|-+$/g, "");
  return trimmed || "branch";
}

export function branchName(prompt: string): string {
  const words = prompt
    .split(/\s+/)
    .map((word) => word.replace(/[^A-Za-z0-9]/g, "").toLowerCase())
    .filter(Boolean)
    .slice(0, 5);
  const name = words.join("-").slice(0, 40).replace(/-+$/g, "");
  return `saturn/${name || "session"}`;
}
