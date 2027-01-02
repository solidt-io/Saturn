// Adapted from T3 Code packages/shared/src/assistantCitations.ts.
const ASSISTANT_CITATION_CONTEXT_LENGTH=32;
export const MAX_QUOTE=8000;
export type Citation=AssistantTextSelector & {messageId:string;comment:string};
export type AssistantTextSelector = {
  readonly text: string;
  readonly start: number;
  readonly end: number;
  readonly prefix: string;
  readonly suffix: string;
};

function normalizeWhitespace(text: string): string {
  return text.replace(/\s+/g, " ");
}

export function splitsSurrogatePair(text: string, offset: number): boolean {
  const before = text.charCodeAt(offset - 1);
  const after = text.charCodeAt(offset);
  return before >= 0xd800 && before <= 0xdbff && after >= 0xdc00 && after <= 0xdfff;
}

export function createAssistantTextSelector(
  text: string,
  rawStart: number,
  rawEnd: number,
): AssistantTextSelector | null {
  const quote = text.slice(rawStart, rawEnd);
  if (quote.trim().length === 0) return null;

  const normalized = normalizeWhitespace(text);
  // Folding only shortens whitespace runs, so an unchanged length means every offset is unchanged.
  const preservesOffsets = normalized.length === text.length;
  let start = preservesOffsets ? rawStart : normalizeWhitespace(text.slice(0, rawStart)).length;
  if (rawStart > 0 && /\s/.test(text[rawStart - 1]!) && /\s/.test(text[rawStart]!)) {
    start -= 1;
  }
  const end = preservesOffsets ? rawEnd : normalizeWhitespace(text.slice(0, rawEnd)).length;
  let prefixStart = Math.max(0, start - ASSISTANT_CITATION_CONTEXT_LENGTH);
  let suffixEnd = Math.min(normalized.length, end + ASSISTANT_CITATION_CONTEXT_LENGTH);
  // A split pair becomes a replacement character when the context enters a URL.
  if (splitsSurrogatePair(normalized, prefixStart)) prefixStart += 1;
  if (splitsSurrogatePair(normalized, suffixEnd)) suffixEnd -= 1;
  return {
    text: quote,
    start,
    end,
    prefix: normalized.slice(prefixStart, start),
    suffix: normalized.slice(end, suffixEnd),
  };
}

/** Offsets use normalized UTF-16 units. Saved offsets may drift, so they cannot break context ties. */
export function findAssistantCitationText(
  text: string,
  selector: AssistantTextSelector,
): { start: number; end: number } | null {
  const normalized = normalizeWhitespace(text);
  const quote = normalizeWhitespace(selector.text);
  if (quote.trim().length === 0) return null;

  const prefix = normalizeWhitespace(selector.prefix);
  const suffix = normalizeWhitespace(selector.suffix);
  const matchesContext = (start: number, end: number) =>
    normalized.slice(Math.max(0, start - prefix.length), start) === prefix &&
    normalized.slice(end, end + suffix.length) === suffix;

  let match: { start: number; end: number } | null = null;
  let onlyQuote: { start: number; end: number } | null = null;
  let quoteCount = 0;

  for (
    let start = normalized.indexOf(quote);
    start !== -1;
    start = normalized.indexOf(quote, start + 1)
  ) {
    const end = start + quote.length;
    quoteCount += 1;
    onlyQuote = { start, end };
    if (!matchesContext(start, end)) continue;
    if (match !== null) return null;
    match = { start, end };
  }

  return match ?? (quoteCount === 1 ? onlyQuote : null);
}

export function selectedCitation(range:Range):Citation|null {
  const parent=range.startContainer.nodeType===Node.ELEMENT_NODE?range.startContainer as Element:range.startContainer.parentElement;
  const body=parent?.closest(".chat-assistant .md");
  const messageId=body?.closest<HTMLElement>("[data-message]")?.dataset.message;
  if(!body || !messageId || !body.contains(range.endContainer))return null;
  const before=range.cloneRange();
  before.selectNodeContents(body);
  before.setEnd(range.startContainer,range.startOffset);
  const start=before.toString().length;
  const selector=createAssistantTextSelector(body.textContent??"",start,start+range.toString().length);
  return selector?{...selector,messageId,comment:""}:null;
}

export function citationRange(body:Element,c:Citation){
  const text=body.textContent??"";
  const found=findAssistantCitationText(text,c);
  if(!found)return;
  const offsets=[0];
  for(const token of text.matchAll(/\s+|\S/g))offsets.push(token.index+token[0].length);
  const start=offsets[found.start],end=offsets[found.end];
  const range=document.createRange();
  const walker=document.createTreeWalker(body,NodeFilter.SHOW_TEXT);
  let pos=0;
  for(let n=walker.nextNode();n;n=walker.nextNode()){
    const next=pos+(n.textContent?.length??0);
    if(start>=pos && start<next)range.setStart(n,start-pos);
    if(end<=next){range.setEnd(n,end-pos);return range;}
    pos=next;
  }
}

export function includeCitations(text:string,citations:Citation[]){
  return [text,...citations.map(c=>"Earlier assistant response:\n"+c.text.trim().replace(/^/gm,"> ")+(c.comment.trim()?"\n\n"+c.comment.trim():""))].filter(Boolean).join("\n\n");
}

export interface SentCitationBlock {
  quote: string;
  note: string;
}

/** Parses sent user messages formatted by includeCitations so they render with the same purple quote cards as in the draft. */
export function parseSentCitations(text: string): { lead: string; citations: SentCitationBlock[] } | null {
  const marker = "Earlier assistant response:\n";
  if (!text.includes(marker)) return null;
  const parts = text.split(/(?:^|\n\n)Earlier assistant response:\n/);
  if (parts.length < 2) return null;
  const lead = parts[0].trim();
  const citations: SentCitationBlock[] = [];
  for (let i = 1; i < parts.length; i++) {
    const lines = parts[i].split("\n");
    const quoteLines: string[] = [];
    let idx = 0;
    while (idx < lines.length && lines[idx].startsWith(">")) {
      quoteLines.push(lines[idx].replace(/^>\s?/, ""));
      idx++;
    }
    const quote = quoteLines.join("\n").trim();
    const note = lines.slice(idx).join("\n").trim();
    if (quote) citations.push({ quote, note });
  }
  return citations.length ? { lead, citations } : null;
}

export function readCitations(raw:string):Citation[]{
  try {
    const data=JSON.parse(raw);
    if(Array.isArray(data))return data.filter(c=>c && typeof c.messageId==="string" && typeof c.comment==="string" &&
      typeof c.prefix==="string" && typeof c.suffix==="string" && typeof c.text==="string" && c.text.length<=MAX_QUOTE &&
      c.comment.length<=MAX_QUOTE && Number.isSafeInteger(c.start) && Number.isSafeInteger(c.end));
  }catch{}
  return [];
}
