// Adapted from T3 Code threadSettled.ts, MIT. See LICENSE-T3.
const HOUR_MS = 3600000;
function snoozeDateAt(base: Date, daysAhead: number, hour: number, minute: number): Date {
  return new Date(base.getFullYear(), base.getMonth(), base.getDate() + daysAhead, hour, minute);
}
function nextSnoozeOccurrence(wake: Date, now: Date): Date {
  if (wake > now) return wake;
  const laterOffset = new Date(wake.getTime() + 24 * HOUR_MS).getTimezoneOffset();
  const shift = laterOffset - wake.getTimezoneOffset();
  if (shift <= 0) return wake;
  const later = new Date(wake.getTime() + shift * 60_000);
  return later.getTimezoneOffset() === laterOffset ? later : wake;
}
export function wakeChoices(now: Date) {
  const at = (days:number, hour:number) => nextSnoozeOccurrence(snoozeDateAt(now,days,hour,0),now);
  return [
    {label:"In an hour", at:new Date(now.getTime()+HOUR_MS)},
    {label:"This evening", at:at(0,18)},
    {label:"Tomorrow morning", at:at(1,9)},
    {label:"Next Monday", at:at((8-now.getDay())%7||7,9)},
  ].filter((item,i,all) => item.at>now && all.findIndex(x=>+x.at===+item.at)===i);
}
