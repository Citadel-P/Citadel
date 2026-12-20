import type { ReactNode } from 'react';
import type { ContainerStatView, ProblemDetails } from '@/api/generated/api.types';
import { AlertMessage } from '@/components/custom/alert-message';
import { StatsChartRange } from '@/components/custom/stats-chart-range';
import {
  ContainerStatsCharts,
  type StatsQueryState,
} from '@/features/docker-resources/containers/container-info/container-stats';
import { latestLiveStat } from '@/lib/stats-buckets';

export function SwarmStats({
  kind,
  state,
  query,
  liveStats,
  children,
}: {
  kind: 'Service' | 'Task';
  state: string;
  query: StatsQueryState;
  liveStats: ContainerStatView[];
  children?: ReactNode;
}) {
  const problem = (query.error as { error?: ProblemDetails } | undefined)?.error;
  if (problem) {
    return (
      <StatsChartRange range={query.range}>
        <AlertMessage title={problem.title ?? `${kind} stats unavailable`} type="info">
          {problem.detail ?? `Citadel could not return stats for this ${kind.toLowerCase()}.`}
        </AlertMessage>
      </StatsChartRange>
    );
  }
  const containerStat = latestLiveStat(liveStats) ?? query.baseStats.at(-1);
  return (
    <div className="flex min-w-0 flex-col gap-3">
      {children}
      <ContainerStatsCharts resource={{ state, containerStat }} query={query} liveStats={liveStats} />
    </div>
  );
}
