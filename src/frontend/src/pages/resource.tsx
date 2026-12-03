import { Suspense, type ReactNode } from 'react';
import { ResourcePages } from '@/features';
import { useResourceParamType } from '@/lib/hooks';
import { listSkeletonVariant, ResourceSkeleton } from './resource-skeleton';
import NotFound from './not-found';

const ResourcePage = ({ showTaskSheet, toolbarControl }: { showTaskSheet?: boolean; toolbarControl?: ReactNode }) => {
  const { type, tab } = useResourceParamType();
  const Page = ResourcePages[type];
  if (!Page) return <NotFound />;
  return (
    <Suspense fallback={<ResourceSkeleton variant={listSkeletonVariant(type)} toolbarControl={toolbarControl} />}>
      <Page key={type} type={type} tab={tab} showTaskSheet={showTaskSheet} toolbarControl={toolbarControl} />
    </Suspense>
  );
};
export default ResourcePage;
