// From T3 Code state/threadGroups.ts (MIT, LICENSE-T3).
export type ThreadGroup={id:string;name:string;icon:string};
type Grouped = { readonly group?: ThreadGroup | null | undefined };
export function threadGroups<T extends Grouped>(threads: readonly T[]) {
  const groups = new Map<string, T[]>();
  for (const thread of threads) {
    if (!thread.group) continue;
    const members = groups.get(thread.group.id);
    if (members) members.push(thread);
    else groups.set(thread.group.id, [thread]);
  }
  return groups;
}

// Each block takes its highest member's position in the shelf order. With `groupsFirst`, the
// blocks keep that order but list before every ungrouped thread. Pinned keeps the order of its
// pins, and Settled the order it pages in, so neither asks for it.
export function adjacentGroupMembers<T extends Grouped>(
  threads: readonly T[],
  groupsFirst = false,
): readonly T[] {
  const groups = threadGroups(threads);
  if (groups.size === 0) return threads;
  if (groupsFirst)
    return [...groups.values()].flat().concat(threads.filter((thread) => !thread.group));
  const result: T[] = [];
  for (const thread of threads) {
    if (!thread.group) result.push(thread);
    else {
      const members = groups.get(thread.group.id);
      if (members) result.push(...members);
      groups.delete(thread.group.id);
    }
  }
  return result;
}

// A pinned member keeps the whole group in Pinned. Snoozed and settled members are not passed in:
// those decisions stay per thread.
export function placePinnedGroups<T extends Grouped>(pinned: T[], active: T[]) {
  const pinnedGroups = new Set<string>();
  for (const thread of pinned) if (thread.group) pinnedGroups.add(thread.group.id);
  if (pinnedGroups.size === 0) return;
  const stay: T[] = [];
  for (const thread of active.splice(0)) {
    (thread.group && pinnedGroups.has(thread.group.id) ? pinned : stay).push(thread);
  }
  active.push(...stay);
}
