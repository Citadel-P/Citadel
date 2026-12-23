import type { BackupSourceSpec, BackupSourcePreview } from '@/api/generated/api.types';
import { useRead } from '@/lib/hooks';

export function useBackupSourcePreview(source?: BackupSourceSpec) {
  const currentStackId = source?.$type === 'Stack' ? source.stackId : '';
  const currentDeploymentId = source?.$type === 'Deployment' ? source.deploymentId : '';
  const currentSwarmServiceId = source?.$type === 'SwarmService' ? source.swarmServiceId : '';
  const stackPreview = useRead(
    'getStackBackupSourcePreview',
    { stackId: currentStackId },
    {
      enabled: Boolean(currentStackId),
    },
  );
  const deploymentPreview = useRead(
    'getDeploymentBackupSourcePreview',
    { deploymentId: currentDeploymentId },
    {
      enabled: Boolean(currentDeploymentId),
    },
  );
  const swarmServicePreview = useRead(
    'getSwarmServiceBackupSourcePreview',
    { id: currentSwarmServiceId },
    {
      enabled: Boolean(currentSwarmServiceId),
    },
  );
  const query =
    source && (source.$type === 'Stack' || source.$type === 'Deployment' || source.$type === 'SwarmService')
      ? { Stack: stackPreview, Deployment: deploymentPreview, SwarmService: swarmServicePreview }[source.$type]
      : undefined;
  return {
    preview: query?.isError ? undefined : query?.data?.data,
    isLoading: Boolean(query?.isLoading || query?.isFetching),
  };
}

export function previewWorkload(preview: BackupSourcePreview) {
  if ('stackName' in preview) return { id: preview.stackId, name: preview.stackName };
  if ('deploymentName' in preview) return { id: preview.deploymentId, name: preview.deploymentName };
  return { id: preview.swarmServiceId, name: preview.swarmServiceName };
}
