// Adapted from T3 Code timelineScrollAnchoring.ts, MIT. See LICENSE-T3.
type RunId = string;
type MessageId = string;
export interface TimelineRunObservation {
  readonly threadKey: string | null;
  readonly hydrated: boolean;
  readonly runId: RunId | null;
}

export function observeTimelineRun(
  previous: TimelineRunObservation | null,
  input: TimelineRunObservation & {
    readonly queued: boolean;
    readonly messageId: MessageId | null;
  },
): { observation: TimelineRunObservation; anchorMessageId: MessageId | null } {
  const observation = {
    threadKey: input.threadKey,
    hydrated: input.hydrated,
    runId: input.queued ? null : input.runId,
  };
  if (previous?.threadKey !== input.threadKey || !previous.hydrated) {
    return { observation, anchorMessageId: null };
  }
  if (
    !input.hydrated ||
    input.runId === null ||
    input.queued ||
    previous.runId === input.runId ||
    input.messageId === null
  ) {
    return { observation: previous, anchorMessageId: null };
  }
  return { observation, anchorMessageId: input.messageId };
}

// Match the titlebar fade inset so draft promotion preserves the first row's position.
export const CHAT_TIMELINE_ANCHOR_OFFSET = 24;

export type TimelineScrollMode = "following-end" | "anchoring-new-turn" | "free-scrolling";

export interface RememberedTimelinePosition {
  readonly rowId: string;
  readonly offsetWithinRow: number;
  readonly scrollOffset: number;
  readonly atEnd: boolean;
}

const rememberedTimelinePositions = new Map<string, RememberedTimelinePosition>();

export function readTimelinePosition(threadKey: string) {
  return rememberedTimelinePositions.get(threadKey);
}

export function rememberTimelinePosition(
  threadKey: string,
  position: RememberedTimelinePosition,
  liveFollowEnabled: boolean,
) {
  rememberedTimelinePositions.delete(threadKey);
  rememberedTimelinePositions.set(threadKey, {
    ...position,
    atEnd: liveFollowEnabled || position.atEnd,
  });
  if (rememberedTimelinePositions.size > 100) {
    const oldest = rememberedTimelinePositions.keys().next().value;
    if (oldest !== undefined) rememberedTimelinePositions.delete(oldest);
  }
}

// Save only row identifiers and offsets, once when the renderer goes away.
if (typeof window !== "undefined") {
  const key="saturn.timeline.positions.v1";
  try {
    const saved=JSON.parse(sessionStorage.getItem(key)??"[]");
    if(Array.isArray(saved))for(const entry of saved.slice(-100)){
      if(!Array.isArray(entry))continue;
      const [id,v]=entry;
      if(typeof id==="string" && typeof v?.rowId==="string" && typeof v.atEnd==="boolean" &&
          Number.isFinite(v.offsetWithinRow) && Number.isFinite(v.scrollOffset))rememberedTimelinePositions.set(id,v);
    }
  } catch { /* Storage can be disabled. */ }
  window.addEventListener("pagehide",()=>{
    try { sessionStorage.setItem(key,JSON.stringify([...rememberedTimelinePositions])); } catch {}
  });
}
