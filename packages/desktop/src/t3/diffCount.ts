// Adapted from T3 Code DiffStatLabel (MIT, LICENSE-T3).
const decimal = new Intl.NumberFormat(undefined, { maximumFractionDigits: 1 });
export function diffCount(value: number): string {
  if (value < 1000) return decimal.format(value);
  const [scale, suffix] = value < 999_500 ? [1000, "k"] as const
    : value < 999_500_000 ? [1_000_000, "m"] as const : [1_000_000_000, "b"] as const;
  const n = value / scale;
  return decimal.format(n < 10 ? Math.round(n * 10) / 10 : Math.round(n)) + suffix;
}
