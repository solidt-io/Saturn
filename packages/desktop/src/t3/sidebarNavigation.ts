// Adapted from T3 Code, MIT. See LICENSE-T3.
type ThreadTraversalDirection = "previous" | "next";
export function resolveSidebarSweepKeys(
  orderedKeys: readonly string[],
  originKey: string,
  targetKey: string,
  canApply: (key: string) => boolean,
): string[] {
  const origin = orderedKeys.indexOf(originKey);
  const target = orderedKeys.indexOf(targetKey);
  if (origin === -1 || target === -1) return [];
  return orderedKeys.slice(Math.min(origin, target), Math.max(origin, target) + 1).filter(canApply);
}
export function resolveAdjacentThreadId<T>(input: {
  threadIds: readonly T[];
  currentThreadId: T | null;
  direction: ThreadTraversalDirection;
}): T | null {
  const { currentThreadId, direction, threadIds } = input;

  const currentIndex = currentThreadId === null ? -1 : threadIds.indexOf(currentThreadId);
  if (currentIndex === -1) {
    return direction === "previous" ? (threadIds.at(-1) ?? null) : (threadIds[0] ?? null);
  }

  if (threadIds.length === 1) return null;
  const step = direction === "previous" ? -1 : 1;
  return threadIds[(currentIndex + step + threadIds.length) % threadIds.length] ?? null;
}
