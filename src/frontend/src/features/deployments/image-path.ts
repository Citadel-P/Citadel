import type { DeploymentView } from '@/api/generated/api.types';
import { formatId } from '@/lib/utils';

export function deploymentImagePath({ platformId, dockerImageId }: DeploymentView) {
  const id = formatId(dockerImageId ?? undefined);
  return platformId && id ? `/platforms/${platformId}/images/${id}/` : undefined;
}
