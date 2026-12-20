import { statsChartData } from './stats-chart';
import {
  resolveStatsRange,
  statsRangeQuery,
  statsRangeIsLive,
  filterStatsRange,
  statsBucketSeconds,
} from './stats-range';
import { mergeStatsByCreated } from './live-stats';

describe('live statistics retention', () => {
  it('linearly merges sorted history and live samples while preferring live duplicates', () => {
    const now = new Date(2026, 9, 11, 14, 30).getTime() / 1000;
    const relative = resolveStatsRange({ kind: 'relative', minutes: 15 }, now);
    expect(relative).toEqual({ from: now - 900, to: now });
    expect(statsBucketSeconds(relative, now)).toBe(10);
    expect(statsBucketSeconds({ from: now - 7 * 86400, to: now }, now)).toBe(900);
    const today = resolveStatsRange({ kind: 'today' }, now);
    expect(new Date(today.from * 1000).getHours()).toBe(0);
    expect(statsRangeQuery({ kind: 'today' }, today)).toEqual({ from: today.from });
    const selection = { kind: 'yesterday' } as const;
    const yesterday = resolveStatsRange(selection, now);
    expect(yesterday.to).toBe(today.from - 1);
    expect(new Date(yesterday.from * 1000).getDate()).toBe(10);
    expect(statsRangeQuery(selection, yesterday)).toEqual(yesterday);
    expect(statsRangeIsLive(selection)).toBe(false);
    expect(
      filterStatsRange(
        [
          { created: yesterday.from - 1 },
          { created: yesterday.from },
          { created: yesterday.to },
          { created: today.from },
        ],
        yesterday,
      ),
    ).toEqual([{ created: yesterday.from }, { created: yesterday.to }]);

    const history = [
      { created: 1, source: 'history' },
      { created: 3, source: 'history' },
    ];
    const live = [
      { created: 2, source: 'live' },
      { created: 3, source: 'live' },
    ];

    expect(mergeStatsByCreated(history, live)).toEqual([
      { created: 1, source: 'history' },
      { created: 2, source: 'live' },
      { created: 3, source: 'live' },
    ]);
  });
});

describe('chart history ordering and gaps', () => {
  it('orders delayed samples, removes invalid timestamps and prefers live duplicates', () => {
    const history = [
      { created: 30, value: 3 },
      { created: 10, value: 1 },
      { created: 20, value: 2 },
    ];
    const live = [
      { created: 25, value: 4 },
      { created: 20, value: 5 },
      { created: Number.NaN, value: 9 },
    ];
    expect(mergeStatsByCreated(history, live)).toEqual([
      { created: 10, value: 1 },
      { created: 20, value: 5 },
      { created: 25, value: 4 },
      { created: 30, value: 3 },
    ]);
    expect(history[0].created).toBe(30);
  });

  it('breaks missing telemetry without replacing real samples or bridging long gaps', () => {
    vi.spyOn(Date, 'now').mockReturnValue(3600 * 1000);
    const samples = [
      { created: 100, value: 1 },
      { created: 110, value: 2 },
      { created: 1000, value: 3 },
    ];
    expect(statsChartData(samples, { from: 0, to: 3600 })).toEqual([
      samples[0],
      samples[1],
      { created: 140 },
      samples[2],
    ]);
    // Wider ranges expect coarser samples, so normal aggregation is not treated as a gap.
    expect(statsChartData(samples, { from: 0, to: 7 * 86400 })).toEqual(samples);
    vi.restoreAllMocks();
  });
});

it('uses one minute for old or mixed ranges, with matching chart gaps, and preserves recent detail', () => {
  const now = 2_000_000;
  const old = { from: now - 2 * 86400, to: now - 2 * 86400 + 3600 };
  expect(statsBucketSeconds(old, now)).toBe(60);
  expect(statsBucketSeconds({ ...old, to: old.from + 7200 }, now)).toBe(60);
  expect(statsBucketSeconds({ from: now - 86410, to: now - 86410 + 3600 }, now)).toBe(60);
  expect(statsBucketSeconds({ from: now - 3600, to: now }, now)).toBe(10);
  expect(statsBucketSeconds({ from: now - 7200, to: now }, now)).toBe(30);
  vi.spyOn(Date, 'now').mockReturnValue(now * 1000);
  const points = [
    { created: old.from, value: 10 },
    { created: old.from + 60, value: 20 },
    { created: old.from + 300, value: 30 },
  ];
  expect(statsChartData(points, old)).toEqual([points[0], points[1], { created: old.from + 240 }, points[2]]);
  vi.restoreAllMocks();
});
