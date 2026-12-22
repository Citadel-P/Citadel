import { useContext, type ReactNode, type ComponentType } from 'react';
import { Link } from 'react-router';
import { EthernetPort } from 'lucide-react';
import { HealthAttention, PlatformStatus } from '@/api/generated/api.types';
import { useHealthClock } from './health-status';
import { StateIndicator } from './state-indicator';
import { PortsDisplay } from './ports-display';
import type { Workload } from './workload-form-parts';
import { EmptyValue } from '@/features/tags/components';
import { workloadHealthCoverageFresh } from '@/features/workload-health/health';
import { PlatformInventoryContext } from '@/lib/context/app-context';
import { RealtimeContext } from '@/lib/context/realtime-context';
import { CitadelIcons } from '@/lib/icons';

export function useWorkloadPlatform(platformId: Workload['platformId']) {
  const inventory = useContext(PlatformInventoryContext);
  return inventory?.platformsLive && !inventory.isLoading
    ? inventory.platforms?.find((item) => item.id === platformId && item.capabilities?.canRead !== false)
    : undefined;
}

export function WorkloadPlatform({ resource }: { resource: Workload }) {
  const platform = useWorkloadPlatform(resource.platformId);
  const name = platform?.name || resource.platformName || resource.platformId;
  if (!name) return <EmptyValue />;
  return (
    <div className="flex min-w-0 items-center gap-1.5">
      <StateIndicator kind="platform" value={resource.platformStatus} className="mr-0" />
      {platform ? (
        <Link className="table-link truncate" title={name} to={`/platforms/edit/${platform.id}`}>
          {name}
        </Link>
      ) : (
        <span className="truncate" title={name}>
          {name}
        </span>
      )}
    </div>
  );
}

// Only advance live values while the existing detail snapshot is still current.
export function useWorkloadSnapshotTime({ platformStatus, probeHealth }: Workload) {
  const live = useContext(RealtimeContext);
  const now = useHealthClock();
  if (
    (live && live.liveConnectionState !== 'connected') ||
    platformStatus !== PlatformStatus.Online ||
    !probeHealth ||
    !workloadHealthCoverageFresh(probeHealth, now) ||
    probeHealth.attention.includes(HealthAttention.RuntimeUnavailable) ||
    probeHealth.attention.includes(HealthAttention.OwnershipConflict)
  )
    return null;
  return now;
}

type Metric = { icon: ComponentType<{ className?: string }>; label: string; value: ReactNode };

export function imageMetric(image?: string | null, label = 'Container image', path?: string): Metric {
  const reference = image ? (
    <span dir="rtl" className="block truncate text-left" title={image}>
      <bdi dir="ltr">{image}</bdi>
    </span>
  ) : null;
  return {
    icon: CitadelIcons.Image,
    label,
    value:
      path && reference ? (
        <Link to={path} className="table-link block w-fit max-w-full">
          {reference}
        </Link>
      ) : (
        reference
      ),
  };
}

export function WorkloadSummary({
  resource,
  label,
  deployed,
  live,
  metrics: details,
}: {
  resource: Workload;
  label: string;
  deployed: boolean;
  live: boolean;
  metrics: [Metric, Metric, Metric];
}) {
  const metrics = [
    {
      icon: CitadelIcons.Platform,
      label: deployed ? 'Deployed on' : 'Target platform',
      value: <WorkloadPlatform resource={resource} />,
    },
    ...details,
    {
      icon: EthernetPort,
      label: 'Published ports',
      value:
        live && deployed && resource.publishedPorts ? (
          <PortsDisplay published={resource.publishedPorts} compact maxVisible={1} empty={<EmptyValue />} />
        ) : null,
    },
  ];
  return (
    <div className="@container">
      <dl
        aria-label={label}
        className="grid grid-cols-2 gap-3 @min-[48rem]:-mx-3 @min-[48rem]:grid-cols-[1fr_1.5fr_1.1fr_1fr_1.2fr] @min-[48rem]:gap-0 @min-[48rem]:divide-x">
        {metrics.map(({ icon: Icon, label, value }) => (
          <div key={label} className="min-w-0 space-y-1 @min-[48rem]:px-3 last:@max-[48rem]:col-span-2">
            <dt className="flex items-center gap-1.5 text-xs text-muted-foreground">
              <Icon className="size-3.5 shrink-0" aria-hidden="true" />
              {label}
            </dt>
            <dd className="text-sm font-medium tabular-nums">{value ?? <EmptyValue />}</dd>
          </div>
        ))}
      </dl>
    </div>
  );
}
