export const STATS_PRESETS = [
  { minutes: 15, label: '15 minutes', shortLabel: '15m' },
  { minutes: 60, label: '1 hour', shortLabel: '1h' },
  { minutes: 360, label: '6 hours', shortLabel: '6h' },
  { minutes: 1440, label: '24 hours', shortLabel: '24h' },
  { minutes: 2880, label: '48 hours', shortLabel: '48h' },
  { minutes: 10080, label: '7 days', shortLabel: '7d' },
] as const;
export type StatsRange = { kind: 'relative'; minutes: number } | { kind: 'today' | 'yesterday' };
export type StatsBounds = { from: number; to: number };
export type StatsRangeQuery = { hours?: 48; minutes?: number; from?: number; to?: number };

export function resolveStatsRange(range: StatsRange, now = Math.floor(Date.now() / 1000)): StatsBounds {
  if (range.kind === 'relative') return { from: now - range.minutes * 60, to: now };
  const midnight = new Date(now * 1000);
  midnight.setHours(0, 0, 0, 0);
  const today = midnight.getTime() / 1000;
  if (range.kind === 'today') return { from: today, to: now };
  midnight.setDate(midnight.getDate() - 1);
  return { from: midnight.getTime() / 1000, to: today - 1 };
}
export function statsRangeQuery(range: StatsRange, bounds: StatsBounds): StatsRangeQuery {
  if (range.kind === 'relative') {
    // Reuse the supported 48-hour API window.
    return range.minutes === 2880 ? { hours: 48 } : { minutes: range.minutes };
  }
  if (range.kind === 'today') return { from: bounds.from };
  return { from: bounds.from, to: bounds.to };
}
export const statsRangeIsLive = (range: StatsRange) => range.kind === 'relative' || range.kind === 'today';
export function statsBucketSeconds(bounds: StatsBounds, now = Math.floor(Date.now() / 1000)) {
  const seconds = bounds.to - bounds.from;
  const requested =
    seconds <= 3600 ? 10 : seconds <= 21600 ? 30 : seconds <= 86400 ? 60 : seconds <= 259200 ? 300 : 900;
  return Math.max(requested, bounds.from < now - 86400 ? 60 : 10);
}
export function filterStatsRange<T extends { created?: string | number | null }>(
  stats: readonly T[],
  bounds: StatsBounds,
): T[] {
  return stats.filter((stat) => Number(stat.created) >= bounds.from && Number(stat.created) <= bounds.to);
}
export const statsAxis = (bounds: StatsBounds | undefined) => ({
  tick: { fontSize: 11, fill: 'var(--muted-foreground)' },
  ...(bounds
    ? {
        type: 'number' as const,
        domain: [bounds.from, bounds.to] as [number, number],
        allowDataOverflow: true,
      }
    : {}),
});
