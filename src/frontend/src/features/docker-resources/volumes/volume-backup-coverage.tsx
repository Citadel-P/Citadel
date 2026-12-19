import type { VolumeView } from '@/api/generated/api.types';
import { ResourceBackupIndicator } from '@/features/backup-policies/resource-backup-indicator';
import { usePlatformContext } from '@/lib/context/app-context';
import { useLocation, useParams } from 'react-router';

export const VolumeBackupCoverage = ({ volume, compact = false }: { volume: VolumeView; compact?: boolean }) => {
  const { platformId } = useParams<{ platformId: string }>();
  const { currentPlatform } = usePlatformContext();
  const location = useLocation();
  const platform = platformId ?? currentPlatform?.id;
  const coverage = volume.backupCoverage;
  if (!platform) return null;
  return (
    <ResourceBackupIndicator
      compact={compact}
      source={{
        $type: 'DockerVolume',
        platformId: platform,
        volumeName: volume.name,
        dockerNodeId: volume.dockerNodeId,
      }}
      returnTo={`${location.pathname}${location.search}${location.hash}`}
      coverage={
        coverage
          ? {
              status: coverage.status,
              platformId: platform,
              volumes: [
                {
                  name: volume.name,
                  dockerNodeId: volume.dockerNodeId,
                  nodeHostname: volume.nodeHostname,
                  includedInResourcePolicy: false,
                  status: coverage.status,
                  policies: coverage.policies ?? [],
                  lastSuccessfulRunAt: coverage.lastSuccessfulRunAt,
                },
              ],
              policies: coverage.policies ?? [],
              canConfigure: coverage.canConfigure ?? false,
              hasResourcePolicy: false,
              unavailable: false,
              warnings: [],
              reasons: coverage.reasons ?? [],
            }
          : undefined
      }
    />
  );
};
