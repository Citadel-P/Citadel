import { Suspense } from 'react';
import { canShowCachedResource } from '@/lib/request-error';
import { ResourceReadError } from '@/components/custom/resource-read-error';
import { PlatformType } from '@/api/generated/api.types';
import { ResourceSkeleton } from './resource-skeleton';
import { usePlatformContext } from '@/lib/context/app-context';
import { useParams } from 'react-router';
import ResourceDockerInfoPage from './resource-docker-info';
import ResourceSwarmPage from './resource-swarm';
import TaskSheet from '@/components/custom/task-sheet';
import { ResourceFormPages } from '@/features';
import { platformInventoryGroup } from '@/features/platforms/platform-inventory';
import NotFound from './not-found';

const PlatformPage = ResourceFormPages.Platform!;

const PlatformResourcePage = () => {
  return (
    <>
      <PlatformResourceContent />
      <TaskSheet type="Image" />
    </>
  );
};

const PlatformResourceContent = () => {
  const { type = '', resourceId } = useParams<{ type: string; resourceId?: string }>();
  const { currentPlatform, isLoading, platformRead } = usePlatformContext();
  const group = platformInventoryGroup(type);

  if (isLoading && !currentPlatform) {
    const detailVariant = type === 'containers' || group === 'swarm' ? 'runtime' : 'detail';
    return <ResourceSkeleton variant={resourceId ? detailVariant : 'edit'} />;
  }

  if (!currentPlatform || (platformRead?.error && !canShowCachedResource(platformRead.error)))
    return <ResourceReadError page {...platformRead} error={platformRead?.error ?? { status: 404 }} />;

  if (!group || (group === 'swarm' && currentPlatform.type !== PlatformType.DockerSwarm)) return <NotFound />;

  if (resourceId) {
    return group === 'swarm' ? <ResourceSwarmPage /> : <ResourceDockerInfoPage />;
  }

  return (
    <Suspense fallback={<ResourceSkeleton variant="edit" />}>
      <PlatformPage mode="edit" type="Platform" />
    </Suspense>
  );
};

export default PlatformResourcePage;
