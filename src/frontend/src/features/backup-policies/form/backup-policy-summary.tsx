import { FolderOpen, History, Timer } from 'lucide-react';
import { Link } from 'react-router';
import { ActivityResourceType, type BackupSourcePreview, type BackupSourceSpec } from '@/api/generated/api.types';
import { targetPath } from '@/components/custom/common';
import { LastRunCell } from '@/components/custom/last-run-cell';
import { StateIndicator } from '@/components/custom/state-indicator';
import { ProfileTimestamp } from '@/components/custom/timestamp';
import { useWorkloadPlatform } from '@/components/custom/workload-summary';
import { EmptyValue } from '@/features/tags/components';
import { formatRunDuration, parseCitadelDate } from '@/lib/date-time';
import { cn } from '@/lib/utils';
import { CitadelIcons } from '@/lib/icons';
import type { BackupPolicyDetails } from './form';
import { previewWorkload, useBackupSourcePreview } from '../hooks/useBackupSourcePreview';

function reference(name?: string, path?: string) {
  if (!name) return <span className="text-muted-foreground">Unavailable</span>;
  return path ? (
    <Link to={path} title={name} className="table-link block w-fit max-w-full truncate">
      {name}
    </Link>
  ) : (
    <span title={name} className="block truncate">
      {name}
    </span>
  );
}

function sourceDetail(source: BackupSourceSpec, preview: BackupSourcePreview | undefined, canReadPlatform: boolean) {
  switch (source.$type) {
    case 'CitadelSystem':
      return { label: 'Source', icon: CitadelIcons.Instance, value: 'Citadel system' };
    case 'BindMount':
      return { label: 'Host path', icon: FolderOpen, value: reference(source.hostPath) };
    case 'DockerVolume': {
      const path = canReadPlatform
        ? targetPath({
            resourceType: ActivityResourceType.Volume,
            resourceId: source.platformId,
            resourceName: source.volumeName,
            dockerNodeId: source.dockerNodeId,
          })
        : undefined;
      return { label: 'Volume', icon: CitadelIcons.Volume, value: reference(source.volumeName, path) };
    }
    default: {
      const workload = preview && previewWorkload(preview);
      return {
        label: source.$type === 'SwarmService' ? 'Swarm service' : source.$type,
        icon: CitadelIcons[source.$type],
        value: reference(
          workload?.name,
          targetPath({
            resourceType: ActivityResourceType[source.$type],
            resourceId: workload?.id,
            resourceName: workload?.name,
          }),
        ),
      };
    }
  }
}

export function BackupPolicySummary({ resource }: { resource: BackupPolicyDetails }) {
  const source = resource.firstSuccessfulRunAt ? resource.source : undefined;
  const { preview } = useBackupSourcePreview(source);
  const platformId = source && 'platformId' in source ? source.platformId : preview?.platformId;
  const platform = useWorkloadPlatform(platformId ?? '');
  const repository = resource.repositories?.find((repo) => repo.id === resource.backupRepositoryId);
  const run = resource.latestRun;
  const start = parseCitadelDate(run?.startedAt);
  const end = parseCitadelDate(run?.completedAt);
  const details = [
    source &&
      source.$type !== 'CitadelSystem' && {
        label: 'Platform',
        icon: CitadelIcons.Platform,
        value: (
          <div className="flex min-w-0 items-center gap-1.5">
            {platform && <StateIndicator kind="platform" value={platform.status} className="mr-0" />}
            {reference(platform?.name ?? preview?.platformName, platform && `/platforms/edit/${platform.id}`)}
          </div>
        ),
      },
    source && { ...sourceDetail(source, preview, Boolean(platform)), wide: true },
    source &&
      'dockerNodeId' in source &&
      source.dockerNodeId && {
        label: 'Swarm node',
        icon: CitadelIcons.Platform,
        value: reference(source.dockerNodeId),
      },
    source && {
      label: 'Repository',
      icon: CitadelIcons.BackupRepository,
      value: reference(repository?.name, repository && `/backup-repositories/edit/${repository.id}`),
    },
    {
      label: 'Last run',
      icon: History,
      value: (
        <LastRunCell status={run?.status}>
          <ProfileTimestamp value={run?.completedAt ?? run?.queuedAt} />
        </LastRunCell>
      ),
    },
    {
      label: 'Duration',
      icon: Timer,
      value: start && end && end >= start ? formatRunDuration(end.getTime() - start.getTime()) : <EmptyValue />,
    },
  ];
  return (
    <div className="@container">
      <dl
        aria-label="Backup details"
        className="grid grid-cols-2 gap-3 @min-[48rem]:-mx-3 @min-[48rem]:flex @min-[48rem]:gap-0 @min-[48rem]:divide-x">
        {details.map((detail) => {
          if (!detail) return null;
          const { label, icon: Icon, value } = detail;
          return (
            <div
              key={label}
              className={cn(
                'min-w-0 flex-1 space-y-1 @min-[48rem]:px-3',
                'wide' in detail && 'flex-[1.4] @max-[48rem]:order-first @max-[48rem]:col-span-2',
              )}>
              <dt className="flex items-center gap-1.5 text-xs text-muted-foreground">
                <Icon className="size-3.5 shrink-0" aria-hidden="true" />
                {label}
              </dt>
              <dd className="text-sm font-medium tabular-nums [&>div]:max-w-full">{value}</dd>
            </div>
          );
        })}
      </dl>
    </div>
  );
}
