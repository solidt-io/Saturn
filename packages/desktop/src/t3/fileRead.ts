// Adapted from T3 Code work-log/itemDetail.ts (MIT, LICENSE-T3).
const MAX_FILE_READ_LINES = 2_000;
function positiveReadLine(value: unknown): number | undefined {
  return typeof value === "number" && Number.isSafeInteger(value) && value > 0 ? value : undefined;
}

function splitFileReadLines(text: string, expectedCount?: number, maxLines = MAX_FILE_READ_LINES) {
  const lines = text.split(/\r?\n/, maxLines + 2);
  if (lines.at(-1) === "" && lines.length !== expectedCount) lines.pop();
  if (lines.length > maxLines || (expectedCount !== undefined && lines.length !== expectedCount)) {
    return null;
  }
  return lines;
}

function numberedFileReadLines(lines: ReadonlyArray<string>, prefix: RegExp, startLine: number) {
  if (
    !Number.isSafeInteger(startLine) ||
    startLine < 1 ||
    !Number.isSafeInteger(startLine + lines.length - 1)
  ) {
    return null;
  }
  const code: string[] = [];
  for (const line of lines) {
    const match = prefix.exec(line);
    if (!match || Number(match[1]) !== startLine + code.length) return null;
    code.push(match[2] ?? "");
  }
  return code;
}

const COLON_READ_LINE = /^ *(\d+): ?(.*)$/s;
const TAB_READ_LINE = /^ *(\d+) *\t(.*)$/s;

export function readExcerpt(detail:string,raw:string){
  if(!raw || raw.length>100_000)return;
  let input;
  try{input=JSON.parse(detail);}catch{}
  const offset=positiveReadLine(input?.offset)??positiveReadLine(input?.startLine)??1;
  const header=/^Read file (.+), lines (\d+)-(\d+)\r?\n/.exec(raw);
  if(header){
    const first=Number(header[2]);
    const text=splitFileReadLines(raw.slice(header[0].length),Number(header[3])-first+1);
    const lines=text && numberedFileReadLines(text,COLON_READ_LINE,first);
    return lines && {lines,first};
  }
  const lines=splitFileReadLines(raw);
  if(!lines?.length || !Number.isSafeInteger(offset+lines.length))return;
  for(const pattern of [TAB_READ_LINE,/^ *(\d+)→(.*)$/s]){
    const first=Number(pattern.exec(lines[0])?.[1]);
    if(!first)continue;
    const clean=numberedFileReadLines(lines,pattern,first);
    return clean && {first,lines:clean};
  }
  return {first:offset,lines};
}
