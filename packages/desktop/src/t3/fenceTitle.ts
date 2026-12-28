// From T3 Code MarkdownCodeBlock.logic.ts (MIT, LICENSE-T3).
const FENCE_TITLE_ATTR_REGEX =
  /(?:^|\s)(?:title|file(?:name)?)=(?:"(?!\s*")([^"]+)"|'(?!\s*')([^']+)'|([^\s"']\S*))/i;
const FENCE_FILENAME_CHAR = String.raw`[\p{L}\p{M}\p{N}_@./+$\-]`;
// Brackets must pair up, and a signed or priced number is not a name, so prose like
// `(Next.js 15)` or `$1.5M` cannot hide the file name after it. A leading dot only
// opens a folder, as in `.github/workflows/ci.yml`.
const FENCE_FILENAME_TOKEN_REGEX = new RegExp(
  String.raw`^(?:~?\/|(?:\.{1,2}\/)*)(?!\.(?!\p{L}[\p{L}\p{M}\p{N}_.-]*\/)|[\/\-]|[+$]\$?\d+\.\d)` +
    String.raw`(?:${FENCE_FILENAME_CHAR}|\[${FENCE_FILENAME_CHAR}+\]|\[\[${FENCE_FILENAME_CHAR}+\]\]|\(${FENCE_FILENAME_CHAR}+\))+` +
    String.raw`\.[A-Za-z0-9]+$`,
  "u",
);
// Only when no ordinary file name is present, so a word like `.NET` cannot hide `app.cs`.
const FENCE_DOTFILE_TOKEN_REGEX = /^(?:~?\/|(?:\.{1,2}\/)*)\.[\p{L}][\p{L}\p{M}\p{N}_.-]*$/u;

// `C:\Program`, `src\My` or `\\server\share`, but not an option such as `regex=\d`.
const WINDOWS_PATH_START_REGEX = /^(?:[A-Za-z]:[\\/]|\\\\|[\p{L}\p{M}\p{N}_@.~+$()[\]/-]+\\)/u;

function fencePathToken(token: string): string {
  if (token.startsWith("\\")) return token;
  return token.replaceAll("\\", "/").replace(/^[A-Za-z]:(?=\/)/, "");
}

/** Drops the rest of a Windows path with spaces, such as `Files\app.ts` in `C:\Program Files\app.ts`. */
function withoutWindowsPathTails(tokens: ReadonlyArray<string>): ReadonlyArray<string> {
  const start = tokens.findIndex((token) => WINDOWS_PATH_START_REGEX.test(token));
  if (start === -1) return tokens;
  return tokens.filter((token, index) => index <= start || !token.includes("\\"));
}

export function extractFenceTitle(meta: string | undefined): string | null {
  if (!meta) return null;
  const attrMatch = FENCE_TITLE_ATTR_REGEX.exec(meta);
  const attrTitle = attrMatch?.[1] ?? attrMatch?.[2] ?? attrMatch?.[3];
  if (attrTitle) return attrTitle;
  const tokens = withoutWindowsPathTails(meta.split(/\s+/));
  return (
    tokens.find((candidate) => FENCE_FILENAME_TOKEN_REGEX.test(fencePathToken(candidate))) ??
    tokens.find((candidate) => FENCE_DOTFILE_TOKEN_REGEX.test(fencePathToken(candidate))) ??
    null
  );
}
