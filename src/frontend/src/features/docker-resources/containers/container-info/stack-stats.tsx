import { ContainerRuntimeView, ContainerStateStatus, ContainerStatView } from '@/api/generated/api.types';
import { useStatsRange } from '@/hooks/useStatsRange';
import { useRead } from '@/lib/hooks';
import { mergeStatsByCreated, STREAMED_STATS_QUERY_OPTIONS } from '@/lib/live-stats';
import { appendLiveStatBucket, latestLiveStat, sumStatBuckets } from '@/lib/stats-buckets';
import { filterStatsRange, statsBucketSeconds } from '@/lib/stats-range';
import { normalizeDockerId } from '@/lib/utils';
import { Dispatch, SetStateAction, useEffect, useMemo, useRef, useState } from 'react';
import { WorkloadStatsCharts } from './stats/workload-stats';

type StackStatsProps = {
  stackId: string;
  containers: ContainerRuntimeView[];
};

type ContainerSeries = {
  id: string;
  name: string;
  stats: ContainerStatView[];
};

export const StackStats = (props: StackStatsProps) => <StackStatsContent key={props.stackId} {...props} />;

const StackStatsContent = ({ stackId, containers }: StackStatsProps) => {
  const [liveStats, setLiveStats] = useState<Record<string, ContainerStatView[]>>({});
  const lastStatRef = useRef<Record<string, ContainerStatView | undefined>>({});
  const range = useStatsRange();
  const readArgs = useMemo(() => ({ stackId, query: range.query }), [range.query, stackId]);
  const { data, isLoading, isFetching, error, refetch } = useRead(
    'getStackStats',
    readArgs,
    STREAMED_STATS_QUERY_OPTIONS,
  );
  const bucketSeconds = statsBucketSeconds(range.bounds);
  const series = useMemo(
    () => buildServiceSeries(data?.data?.services ?? [], containers, range.live ? liveStats : {}, bucketSeconds),
    [containers, data?.data?.services, liveStats, range.live, bucketSeconds],
  );
  const currentSeries = useMemo(
    () =>
      range.live
        ? buildServiceSeries(
            (data?.data?.services ?? []).map((service) => ({ ...service, stats: [] })),
            containers,
            Object.fromEntries(
              containers.flatMap((container) =>
                container.containerStat ? [[normalizeDockerId(container.id), [container.containerStat]]] : [],
              ),
            ),
            bucketSeconds,
          )
        : undefined,
    [containers, data?.data?.services, range.live, bucketSeconds],
  );

  // Replacement/scale events change membership, not the workload's history.
  const membership = containers
    .map((container) => container.id)
    .sort()
    .join(',');
  const previousMembership = useRef(membership);
  useEffect(() => {
    // An in-flight response may predate the replacement; refresh after it settles.
    if (previousMembership.current === membership || isFetching) return;
    previousMembership.current = membership;
    void refetch({ cancelRefetch: false });
  }, [membership, isFetching, refetch]);

  useEffect(() => {
    const updates: { id: string; stat: ContainerStatView }[] = [];
    const activeIds = new Set<string>();

    containers.forEach((container) => {
      const id = normalizeDockerId(container.id);
      if (id) activeIds.add(id);
      const stat = container.containerStat;
      if (!id || !stat || container.state !== ContainerStateStatus.Running || stat === lastStatRef.current[id]) {
        return;
      }

      lastStatRef.current[id] = stat;
      updates.push({
        id,
        stat: {
          ...stat,
          created: Number(stat.created) > 0 ? stat.created : Math.floor(Date.now() / 1000),
        },
      });
    });

    appendLiveStats(setLiveStats, activeIds, updates, bucketSeconds, range.hours * 3600);
    lastStatRef.current = Object.fromEntries(Object.entries(lastStatRef.current).filter(([id]) => activeIds.has(id)));
  }, [containers, range.hours, bucketSeconds]);

  const currentById = new Map(currentSeries?.map((row) => [row.id, filterStatsRange(row.stats, range.bounds).at(-1)]));
  const services = series.map((row) => ({
    ...row,
    stats: filterStatsRange(row.stats, range.bounds),
    current: currentById.get(row.id),
  }));
  // Across services the Stack displays the largest service limit. Within a service
  // replica limits are summed, just like the saved service history.
  const stats = sumStatBuckets(
    services.map((row) => row.stats),
    bucketSeconds,
    'max',
  );
  const currentBuckets = sumStatBuckets(
    services.map((row) => (row.current ? [row.current] : [])),
    bucketSeconds,
    'max',
  );
  const current = currentBuckets.at(-1);

  return (
    <WorkloadStatsCharts
      range={range}
      stats={stats}
      current={current}
      services={services}
      isLoading={isLoading}
      error={error}
      online={!!current}
      latest={latestLiveStat(currentBuckets)?.created ?? 0}
    />
  );
};

export const buildServiceSeries = (
  historicalServices: { serviceName: string; containerIds: string[]; stats: ContainerStatView[] }[],
  liveContainers: ContainerRuntimeView[],
  liveStats: Record<string, ContainerStatView[]>,
  bucketSeconds: number,
): ContainerSeries[] => {
  const byId = new Map(
    historicalServices.map((service) => [
      service.serviceName,
      {
        id: `service:${service.serviceName}`,
        name: service.serviceName,
        stats: service.stats,
      },
    ]),
  );
  const memberships = new Map(
    historicalServices.flatMap((service) =>
      service.containerIds.map((id) => [normalizeDockerId(id), service.serviceName] as const),
    ),
  );
  const members = new Map<string, ContainerStatView[][]>();
  for (const container of liveContainers) {
    if (container.state !== ContainerStateStatus.Running) continue;
    const id = normalizeDockerId(container.id);
    if (!id) continue;
    const service = memberships.get(id);
    // A membership refresh will supply the authoritative service identity.
    if (!service) continue;
    const group = members.get(service) ?? [];
    group.push(liveStats[id] ?? []);
    members.set(service, group);
  }
  for (const [id, group] of members) {
    const history = byId.get(id)!;
    const latestHistoryBucket = history.stats.reduce(
      (latest, stat) => Math.max(latest, Math.floor(Number(stat.created) / bucketSeconds) * bucketSeconds),
      0,
    );
    const reportingReplicas = new Map<number, number>();
    for (const stats of group) {
      const buckets = new Set(stats.map((stat) => Math.floor(Number(stat.created) / bucketSeconds) * bucketSeconds));
      for (const bucket of buckets) reportingReplicas.set(bucket, (reportingReplicas.get(bucket) ?? 0) + 1);
    }
    const live = sumStatBuckets(group, bucketSeconds)
      .map((stat) => ({ ...stat, created: Math.floor(stat.created / bucketSeconds) * bucketSeconds }))
      .filter(
        (stat) =>
          // Keep saved historical totals authoritative. A partial live observation
          // must not replace the complete total while another replica is reporting.
          stat.created > latestHistoryBucket && reportingReplicas.get(stat.created) === group.length,
      )
      .map((stat) => ({
        ...stat,
        containerId: '',
        cpuUsage: stat.cpuUsage ?? 0,
        memoryActive: stat.memoryActive ?? 0,
        memoryActiveCache: stat.memoryActiveCache,
        memoryCache: stat.memoryCache ?? 0,
        memoryLimit: stat.memoryLimit ?? 0,
        rxBytes: stat.rxBytes ?? 0,
        txBytes: stat.txBytes ?? 0,
      }));
    byId.set(id, {
      ...history,
      stats: mergeStatsByCreated(
        history.stats.map((stat) => ({
          ...stat,
          created: Math.floor(Number(stat.created) / bucketSeconds) * bucketSeconds,
        })),
        live,
      ),
    });
  }
  return Array.from(byId.values()).sort((a, b) => a.name.localeCompare(b.name));
};

const appendLiveStats = (
  setLiveStats: Dispatch<SetStateAction<Record<string, ContainerStatView[]>>>,
  activeIds: Set<string>,
  updates: { id: string; stat: ContainerStatView }[],
  bucketSeconds: number,
  maxAgeSeconds: number,
) => {
  setLiveStats((current) => {
    const next = Object.fromEntries(Object.entries(current).filter(([id]) => activeIds.has(id)));

    updates.forEach(({ id, stat }) => {
      next[id] = appendLiveStatBucket(next[id] ?? [], stat, bucketSeconds, maxAgeSeconds);
    });

    const removedInactiveContainer = Object.keys(next).length !== Object.keys(current).length;
    return updates.length > 0 || removedInactiveContainer ? next : current;
  });
};
