/** How many of a chat's newest messages are in the page to begin with, and how many more each scroll upwards brings. */
export const PAGE = 80;

/** Where the shown part of `n` messages starts, given where it started before. It stays put while you read further up,
 * so nothing moves under you, and drops old messages again once the chat follows its end. */
export function windowStart(n: number, prev: number, follow: boolean): number {
  if (prev >= n || (follow && n - prev > 2 * PAGE)) return Math.max(0, n - PAGE);
  return prev;
}
