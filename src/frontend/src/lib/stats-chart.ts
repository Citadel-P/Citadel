import { byteTransform } from './bytes.helper';
import { mergeStatsByCreated } from './live-stats';
import { statsBucketSeconds, type StatsBounds } from './stats-range';

/** Empty points break the line when telemetry is missing instead of inventing a trend. */
export function statsChartData<T extends { created?: number | string | null }>(
  stats: readonly T[],
  bounds?: StatsBounds,
) {
  const ordered = mergeStatsByCreated([], stats);
  const gapSeconds = 3 * (bounds ? statsBucketSeconds(bounds) : 10);
  const result: Array<T | { created: number }> = [];
  ordered.forEach((stat, index) => {
    const previous = ordered[index - 1];
    const created = Number(stat.created);
    if (previous && created - Number(previous.created) > gapSeconds) {
      result.push({ created: Number(previous.created) + gapSeconds });
    }
    result.push(stat);
  });
  return result;
}

export const statsValueAxis = (unit: 'percent' | 'bytes' | 'bytesPerSecond') => ({
  domain: [0, 'auto'] as [number, string],
  width: 68,
  tickCount: 5,
  tick: { fontSize: 11, fill: 'var(--muted-foreground)' },
  tickLine: false,
  axisLine: false,
  tickMargin: 8,
  tickFormatter: (value: number) =>
    unit === 'percent'
      ? `${Number(value.toFixed(2))}%`
      : `${byteTransform(value, 1)}${unit === 'bytesPerSecond' ? '/s' : ''}`,
});

export function statsTickFormat(bounds?: StatsBounds) {
  if (!bounds) return 'HH:mm';
  const span = bounds.to - bounds.from;
  return span > 86400 ? 'MMM D HH:mm' : span < 300 ? 'HH:mm:ss' : 'HH:mm';
}
