import { useState } from 'react';
import type { ContainerStatView } from '@/api/generated/api.types';
import { getContainerSeriesColor } from '@/components/custom/container-series-colors';
import { IoUsage } from '@/components/custom/stats-io-usage';
import { StatsGrid, type StatsChartProps } from '@/components/custom/stats-grid';
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from '@/components/ui/select';
import type { StatsRangeState } from '@/hooks/useStatsRange';
import CpuUsage from './cpu-usage';
import MemoryUsage from './memory-usage';

type Sample = Omit<ContainerStatView, 'containerId'>;
type ServiceSeries = { id: string; name: string; stats: Sample[]; current?: Sample };
type WorkloadSnapshot = { current?: Sample; services?: ServiceSeries[] };

export function WorkloadStatsCharts({
  stats,
  current,
  services,
  ...grid
}: WorkloadSnapshot & {
  stats: Sample[];
  online: boolean;
  latest: number;
  range: StatsRangeState;
  isLoading: boolean;
  error?: unknown;
}) {
  const [selected, setSelected] = useState<Record<string, string>>({});

  // Keep the filters independent while pausing all series at the same instant.
  function chartProps(title: string, { stats, resource, panel, isLoading }: StatsChartProps<Sample, WorkloadSnapshot>) {
    const service = resource.services?.find((item) => item.id === selected[title]);
    const samples = service?.stats ?? stats;
    const latest = service ? service.current : resource.current;
    return {
      stats: samples,
      limitLabel: resource.services && !service ? 'Largest service limit' : 'Limit',
      current: grid.range.live ? latest : samples.at(-1),
      isLoading,
      panel: {
        ...panel,
        filter: resource.services && (
          <ServiceFilter
            label={`${title} service filter`}
            selected={service?.id ?? 'all'}
            onSelect={(id) => setSelected((previous) => ({ ...previous, [title]: id }))}
            services={resource.services}
          />
        ),
      },
    };
  }

  return (
    <StatsGrid
      {...grid}
      stats={stats}
      resource={{ current, services }}
      charts={{
        cpu: (props) => <CpuUsage {...chartProps('CPU Usage', props)} />,
        memory: (props) => <MemoryUsage {...chartProps('Memory Usage', props)} />,
        network: (props) => <IoUsage kind="network" {...chartProps('Network Usage', props)} />,
        disk: (props) => <IoUsage kind="disk" {...chartProps('Disk I/O', props)} />,
      }}
    />
  );
}

const ServiceFilter = ({
  label,
  selected,
  onSelect,
  services,
}: {
  label: string;
  selected: string;
  onSelect: (service: string) => void;
  services: ServiceSeries[];
}) => {
  return (
    <Select value={selected} onValueChange={onSelect}>
      <SelectTrigger aria-label={label} className="h-8 w-36 rounded-sm shadow-none">
        <SelectValue />
      </SelectTrigger>
      <SelectContent>
        <SelectItem value="all">All services</SelectItem>
        {services.map((service) => (
          <SelectItem key={service.id} value={service.id}>
            <span className="inline-flex min-w-0 items-center gap-2">
              <span
                className="size-2 shrink-0 rounded-full"
                style={{ backgroundColor: getContainerSeriesColor(service.name).stroke }}
              />
              <span className="truncate">{service.name}</span>
            </span>
          </SelectItem>
        ))}
      </SelectContent>
    </Select>
  );
};
