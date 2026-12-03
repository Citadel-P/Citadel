import { Suspense } from 'react';
import { ResourceSkeleton } from './resource-skeleton';
import { SwarmResourcePathMap } from '@/api/types';
import { SwarmResourceInfoPages } from '@/features';
import NotFound from './not-found';
import { useParams } from 'react-router';

const ResourceSwarmPage = () => {
  const { type = '', resourceId } = useParams<{ type: string; resourceId?: string }>();
  const swarmType = SwarmResourcePathMap[type as keyof typeof SwarmResourcePathMap];
  if (!swarmType || !resourceId) return <NotFound />;

  const Page = SwarmResourceInfoPages[swarmType];
  return (
    <Suspense fallback={<ResourceSkeleton variant="runtime" />}>
      <Page key={`${swarmType}-${resourceId}`} type={swarmType} />
    </Suspense>
  );
};
export default ResourceSwarmPage;
