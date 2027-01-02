export const colors = ["#ff3b30", "#ffcc00", "#0a84ff", "#30d158"];

export interface ToolbarState {
  target: string;
  microphone: boolean;
  recording: number | null;
  starting: number;
  tool: string;
  busy: boolean;
  color: string;
  chat: boolean;
}

export function peakDb(samples: Int16Array): number {
  let peak = 0;
  for (const sample of samples) peak = Math.max(peak, Math.abs(sample));
  return Math.max(-96, Math.round(20 * Math.log10(peak / 32768)));
}
