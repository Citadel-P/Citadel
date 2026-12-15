import { Link } from 'react-router';
import { Cpu, Database, MemoryStick, PlugZap, PackageSearch, Server } from 'lucide-react';
import { PlatformConnectorType, type PlatformView } from '@/api/generated/api.types';
import { categoryColors } from '@/components/custom/category-colors';
import { StateBadge } from '@/components/custom/state-badge';
import { Tooltip, TooltipContent, TooltipTrigger } from '@/components/ui/tooltip';
import { byteTransform } from '@/lib/bytes.helper';
import { cn, toFixedNumber } from '@/lib/utils';
import { getCurrentDiskUsage } from '../platform-series';
import { hostUpdateStatus } from './host-updates';

export const formatPlatformConnector = (platform: Pick<PlatformView, 'connectorType' | 'agentVersion'>): string => {
  if (platform.connectorType === PlatformConnectorType.Local) return 'Local';
  if (platform.connectorType === PlatformConnectorType.Unknown) return 'Unknown';

  const name = platform.connectorType === PlatformConnectorType.EdgeAgent ? 'Edge agent' : 'Agent';
  return platform.agentVersion ? `${name} v${platform.agentVersion}` : name;
};

export function PlatformHostSummary({ platform }: { platform: PlatformView }) {
  const latest = platform.status === 'Online' ? platform.stats?.[0] : undefined;
  const host = platform.type === 'DockerSwarm' ? 'connected manager' : 'host';
  const disk = getCurrentDiskUsage(platform);
  const descriptor = platform.platformDescriptor;
  const metrics = [
    {
      icon: Cpu,
      label: 'CPU',
      title: `Container CPU usage as a share of the ${host}’s CPU capacity`,
      usage: platform.cpuCount > 0 ? latest?.cpuUsage : null,
      meterLabel: 'Container CPU usage',
      fill: categoryColors.sky.fill,
      value:
        platform.cpuCount > 0 ? `${platform.cpuCount} ${platform.cpuCount === 1 ? 'core' : 'cores'}` : 'Not available',
    },
    {
      icon: MemoryStick,
      label: 'Memory',
      title: `Container working-set memory as a share of the ${host}’s memory`,
      usage: platform.memTotal > 0 ? latest?.memoryUsage : null,
      meterLabel: 'Container memory usage',
      fill: categoryColors.emerald.fill,
      value: platform.memTotal > 0 ? byteTransform(platform.memTotal, 2) : 'Not available',
    },
    {
      icon: Database,
      label: 'Disk',
      usage: disk?.usagePercent,
      meterLabel: 'Docker storage filesystem usage',
      fill: categoryColors.amber.fill,
      value: disk ? `${byteTransform(disk.usedBytes, 2)} / ${byteTransform(disk.totalBytes, 2)}` : 'Not available',
      title: disk
        ? `Docker storage filesystem, ${toFixedNumber(disk.usagePercent, undefined, 2)}% used`
        : platform.status === 'Offline'
          ? 'Reconnect the host to see current disk usage.'
          : 'Disk metrics unavailable. Expose the Docker host filesystem through CITADEL_HOST_ROOT (default /host). In Core or Agent containers, mount /:/host:ro. Native Core connected to Docker Desktop needs an Agent on that host.',
    },
    { icon: PlugZap, label: 'Connector', value: formatPlatformConnector(platform) },
    { icon: Server, label: 'Docker', value: platform.serverVersion || 'Not available' },
    descriptor &&
      descriptor.$type !== 'Kubernetes' && {
        icon: PackageSearch,
        label: 'Host updates',
        value: <HostUpdateLink platform={platform} />,
      },
  ];

  return (
    <div className="@container">
      <dl
        aria-label="Host details"
        className="grid grid-cols-2 gap-3 @min-[38rem]:grid-cols-3 @min-[68rem]:-mx-3 @min-[68rem]:auto-cols-fr @min-[68rem]:grid-flow-col @min-[68rem]:grid-cols-none @min-[68rem]:gap-0 @min-[68rem]:divide-x">
        {metrics.map((metric) => {
          if (!metric) return null;
          const { icon: Icon, label, value, title, usage } = metric;
          return (
            <div key={label} title={title} className="min-w-0 space-y-1 @min-[68rem]:px-3">
              <dt className="flex flex-wrap items-center gap-1.5 text-xs text-muted-foreground @min-[38rem]:flex-nowrap">
                <Icon className="size-3.5 shrink-0 @max-[18rem]:hidden" aria-hidden="true" />
                {label}
                {usage != null && <UsageMeter label={metric.meterLabel} percent={usage} fill={metric.fill} />}
              </dt>
              <dd className="text-sm font-medium text-balance wrap-anywhere tabular-nums">{value}</dd>
            </div>
          );
        })}
      </dl>
    </div>
  );
}

function UsageMeter({ label, percent, fill }: { label: string; percent: number; fill: string }) {
  if (!Number.isFinite(percent) || percent < 0 || percent > 100) return null;
  const formatted = `${toFixedNumber(percent, undefined, 2)}%`;
  return (
    <>
      <span
        role="meter"
        aria-label={label}
        aria-valuenow={percent}
        aria-valuetext={`${formatted} used`}
        aria-valuemin={0}
        aria-valuemax={100}
        className="order-last h-1 w-full overflow-hidden rounded-full bg-muted @min-[38rem]:order-none @min-[38rem]:w-12 @min-[76rem]:w-16">
        <span
          className={cn(
            'block h-full rounded-full motion-safe:transition-[width] motion-safe:duration-300',
            percent > 0 && 'min-w-px',
            fill,
          )}
          style={{ width: `${percent}%` }}
        />
      </span>
      <span
        aria-hidden="true"
        className="ml-auto shrink-0 tabular-nums @max-[20rem]:text-2xs @min-[38rem]:ml-0 @min-[38rem]:w-[7ch]">
        {formatted}
      </span>
    </>
  );
}

function HostUpdateLink({ platform }: { platform: PlatformView }) {
  const descriptor = platform.platformDescriptor;
  const online = platform.status === 'Online';
  const observation = descriptor?.$type === 'Docker' ? descriptor.hostUpdates : null;
  const status = descriptor?.$type === 'DockerSwarm' ? 'View node updates' : hostUpdateStatus(observation, online);
  const to = `/platforms/edit/${platform.id}#security`;
  if (status !== 'Unavailable') {
    return (
      <Link className="hover:underline" to={to}>
        {status}
      </Link>
    );
  }

  const reason = !online
    ? 'The host is offline. Reconnect it to check for package updates.'
    : observation
      ? 'The PackageKit check failed. Open Security for troubleshooting steps.'
      : 'No package check has been recorded. Open Security for PackageKit setup.';

  return (
    <Tooltip>
      <TooltipTrigger asChild>
        <Link className="inline-flex rounded-md" to={to}>
          <StateBadge value={status} tone="neutral" className="min-h-5 py-0 hover:border-primary/50" />
        </Link>
      </TooltipTrigger>
      <TooltipContent sideOffset={26}>{reason}</TooltipContent>
    </Tooltip>
  );
}
