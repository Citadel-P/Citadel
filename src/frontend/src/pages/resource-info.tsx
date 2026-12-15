import {
  ResourceDeletionBoundary,
  ResourceRemovalActions,
  ResourceDetailContent,
} from '@/components/custom/resource-deletion';
import { canShowCachedResource } from '@/lib/request-error';
import { AppContent } from '@/components/custom/app-content';
import { PageTitle } from '@/features/tags/components';
import { ResourceDetailHeader } from '@/components/custom/resource-detail-header';
import { ResourceReadError } from '@/components/custom/resource-read-error';
import { CopyToClipboard } from '@/components/custom/copy-to-clipboard';
import { ResourceTabs } from '@/components/custom/resource-tabs';
import { ResourceSkeleton } from './resource-skeleton';
import { useParams } from 'react-router';
import { RequiredDockerInfoComponents } from './types';
import { Box } from 'lucide-react';

export const ResourceInfoView = <T extends { id: string; name: string }>({
  Components,
  type,
  showHeaderId = true,
}: ResourceInfoViewProps<T>) => {
  const { platformId = '', resourceId = '', type: collection } = useParams();
  // Swarm inventory previously relied on a live removal event to leave the page.
  const returnTo =
    type === 'Secret' || type === 'Config' || type === 'Service' ? `/platforms/${platformId}/${collection}` : undefined;
  return (
    <ResourceDeletionBoundary key={`${platformId}:${type}:${resourceId}`} returnTo={returnTo}>
      <ResourceInfoData
        Components={Components}
        type={type}
        showHeaderId={showHeaderId}
        platformId={platformId}
        resourceId={resourceId}
      />
    </ResourceDeletionBoundary>
  );
};

const ResourceInfoData = <T extends { id: string; name: string }>({
  Components,
  type,
  showHeaderId,
  platformId,
  resourceId,
}: ResourceInfoViewProps<T> & { platformId: string; resourceId: string }) => {
  const { resource, isLoading, error, refetch, isFetching } = Components.useData(platformId, resourceId);
  if (error && !canShowCachedResource(error))
    return (
      <AppContent>
        <ResourceReadError page error={error} refetch={refetch} isFetching={isFetching} />
      </AppContent>
    );
  const Header = Components.Header;
  const Icon = Header.Icon ?? Box;

  return (
    <div className="flex-col justify-between relative">
      <AppContent>
        <div className="flex flex-col gap-(--section-gap)">
          {!!error && resource && (
            <ResourceReadError page error={error} refetch={refetch} isFetching={isFetching} stale />
          )}
          {isLoading && !resource ? (
            <ResourceSkeleton variant={Components.Tabs?.length ? 'runtime' : 'detail'} embedded />
          ) : !resource ? (
            <ResourceReadError page error={error ?? { status: 404 }} refetch={refetch} isFetching={isFetching} />
          ) : (
            resource && (
              <>
                <ResourceDetailHeader
                  icon={<Icon className="size-5" />}
                  actionsLabel={`${type} actions`}
                  actions={
                    <ResourceRemovalActions>
                      <Header.ActionButtons resource={resource} />
                    </ResourceRemovalActions>
                  }>
                  <div className="flex min-w-0 flex-wrap items-center gap-2">
                    <PageTitle>{resource.name}</PageTitle>
                    {Header.Status ? (
                      <Header.Status resource={resource} />
                    ) : Header.Indicator ? (
                      <Header.Indicator resource={resource} />
                    ) : null}
                    {Header.NameSuffix && <Header.NameSuffix resource={resource} />}
                  </div>
                  {showHeaderId && resource.id !== resource.name && (
                    <div className="mt-1 flex min-w-0 items-center gap-2 text-xs text-muted-foreground">
                      <span className="shrink-0">ID</span>
                      <CopyToClipboard
                        textToCopy={resource.id ?? '-'}
                        textClassName="font-mono"
                        groupClassName="[&_button]:visible [&_svg]:text-muted-foreground"
                      />
                    </div>
                  )}
                </ResourceDetailHeader>
                <ResourceDetailContent>
                  {Components.SubHeader && <Components.SubHeader resource={resource} />}
                  {!!Components.Tabs?.length && (
                    <ResourceTabs
                      localKey={`${type}-info-${resourceId}`}
                      resource={resource as any}
                      tabs={Components.Tabs}
                    />
                  )}
                  {Components.Footer && <Components.Footer resource={resource} />}
                </ResourceDetailContent>
              </>
            )
          )}
        </div>
      </AppContent>
    </div>
  );
};

export type ResourceInfoViewProps<T = any> = {
  type: string;
  showHeaderId?: boolean;
  Components: RequiredDockerInfoComponents<T>;
};
