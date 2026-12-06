import { Link } from 'react-router';
import { Cpu, Database, MemoryStick, PlugZap, PackageSearch, Server } from 'lucide-react';
import { PlatformConnectorType, type PlatformView } from '@/api/generated/api.types';
import { byteTransform } from '@/lib/bytes.helper';
import { toFixedNumber } from '@/lib/utils';
import { getCurrentDiskUsage } from '../platform-series';

import { hostUpdateStatus } from './host-updates';

export const formatPlatformConnector = (platform: Pick<PlatformView, 'connectorType' | 'agentVersion'>): string => {
  if (platform.connectorType === PlatformConnectorType.Local) return 'Local';
  if (platform.connectorType === PlatformConnectorType.Unknown) return 'Unknown';

  const name = platform.connectorType === PlatformConnectorType.EdgeAgent ? 'Edge agent' : 'Agent';
  return platform.agentVersion ? `${name} v${platform.agentVersion}` : name;
};

export function PlatformHostSummary({ platform }: { platform: PlatformView }) {
  const disk = getCurrentDiskUsage(platform);
  const metrics = [
    {
      icon: Cpu,
      label: 'CPU',
      value:
        platform.cpuCount > 0 ? `${platform.cpuCount} ${platform.cpuCount === 1 ? 'core' : 'cores'}` : 'Not available',
    },
    {
      icon: MemoryStick,
      label: 'Memory',
      value: platform.memTotal > 0 ? byteTransform(platform.memTotal, 2) : 'Not available',
    },
    {
      icon: Database,
      label: 'Disk',
      value: disk ? `${byteTransform(disk.usedBytes, 2)} / ${byteTransform(disk.totalBytes, 2)}` : 'Not available',
      title: disk
        ? `Docker storage filesystem, ${toFixedNumber(disk.usagePercent, undefined, 2)}% used`
        : 'Disk metrics unavailable. Expose the Docker host filesystem through CITADEL_HOST_ROOT (default /host). In Core or Agent containers, mount /:/host:ro. Native Core connected to Docker Desktop needs an Agent on that host.',
    },
    { icon: PlugZap, label: 'Connector', value: formatPlatformConnector(platform) },
    { icon: Server, label: 'Docker', value: platform.serverVersion || 'Not available' },
  ];

  return (
    <dl aria-label="Host details" className="flex min-w-0 flex-wrap gap-x-4 gap-y-2 text-sm">
      {metrics.map(({ icon: Icon, label, value, title }) => (
        <div key={label} title={title} className="flex min-w-0 items-center gap-1.5">
          <dt className="flex shrink-0 items-center gap-1.5 text-muted-foreground">
            <Icon className="size-3.5" aria-hidden="true" />
            {label}
          </dt>
          <dd className="min-w-0 wrap-anywhere tabular-nums">{value}</dd>
        </div>
      ))}
      {platform.platformDescriptor && platform.platformDescriptor.$type !== 'Kubernetes' && (
        <div className="flex items-center gap-1.5">
          <dt className="flex items-center gap-1.5 text-muted-foreground">
            <PackageSearch aria-hidden="true" className="size-3.5" />
            Host updates
          </dt>
          <dd>
            <Link className="hover:underline" to={`/platforms/edit/${platform.id}#security`}>
              {platform.platformDescriptor.$type === 'DockerSwarm'
                ? 'View node updates'
                : hostUpdateStatus(platform.platformDescriptor.hostUpdates, platform.status === 'Online')}
            </Link>
          </dd>
        </div>
      )}
    </dl>
  );
}
