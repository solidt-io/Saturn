// Position parsing from T3 Code fileLinks.ts (MIT, LICENSE-T3).

const POSITION_SUFFIX_CAPTURE_PATTERN = /:(\d+)(?::(\d+)|-(\d+))?$/;

// GitHub's selection anchors may carry columns on both ends: `#L12C5-L14C2`.
const POSITION_HASH_PATTERN = /^#L(\d+)(?:C(\d+))?(?:-L?(\d+)(?:C\d+)?)?$/i;
export interface FilePathPosition {
  readonly path: string;
  readonly line?: number;
  readonly column?: number;
  /** The last line of a range such as `:42-64`. Editors open at `line`. */
  readonly endLine?: number;
}

export function splitFilePathPosition(path: string, hash = ""): FilePathPosition {
  const suffixMatch = path.match(POSITION_SUFFIX_CAPTURE_PATTERN);
  const match = suffixMatch ?? hash.match(POSITION_HASH_PATTERN);
  if (!match?.[1]) return { path };

  const line = Number.parseInt(match[1], 10);
  const column = match[2] === undefined ? undefined : Number.parseInt(match[2], 10);
  const endLine = match[3] === undefined ? undefined : Number.parseInt(match[3], 10);
  return {
    path: suffixMatch ? path.slice(0, -suffixMatch[0].length) : path,
    ...(line > 0 ? { line } : {}),
    ...(column !== undefined && column > 0 ? { column } : {}),
    ...(line > 0 && endLine !== undefined && endLine > line ? { endLine } : {}),
  };
}

export function projectLink(href:string,cwd:string) {
  try {
    if (/^file:\/\//i.test(href)) {
      const url=new URL(href);
      if (url.host || url.search) return;
      href=url.pathname+url.hash;
    }
    const [raw,...hash]=href.split("#");
    const pos=splitFilePathPosition(decodeURIComponent(raw),"#"+hash.join("#"));
    const root=cwd.replace(/\/+$/,"")+"/";
    const path=pos.path.startsWith(root)?pos.path.slice(root.length):pos.path.replace(/^(\.\/)+/,"");
    if (!path || path.startsWith("/") || /[\\:?#\p{Cc}\p{Cf}]/u.test(path) ||
        path.split("/").some(part=>!part || part===".." || part===".")) return;
    return {...pos,path,absolute:root+path};
  } catch { return; }
}
