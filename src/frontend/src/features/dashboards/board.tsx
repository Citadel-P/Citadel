import {
  ResourceDeletionBoundary,
  ResourceRemovalActions,
  ResourceDetailContent,
} from '@/components/custom/resource-deletion';
import { useDashboardRead } from './use-dashboard-read';
import { lazy, Suspense, useEffect, useState } from 'react';
import { useParams } from 'react-router';
import { AppContent } from '@/components/custom/app-content';
import { DashboardHeader, DashboardVisibilityHint } from './header';
import { ResourceReadError } from '@/components/custom/resource-read-error';
import Loader from '@/components/ui/loader';
import { useSegmentTitle } from '@/lib/atoms';

import { DashboardRangeControl, DashboardScopeControl, DashboardView, useDashboardView } from './view-controls';
import { supportedConfiguration } from './catalogue';
import { useCanManageDashboards } from './access';
import { DashboardActions, DuplicateDashboard } from './management';
import { UnsupportedConfiguration } from './unsupported-configuration';
import { DashboardSkeleton } from './skeleton';
const Editor = lazy(() => import('./editor'));

export default function DashboardBoard() {
  const { id } = useParams();
  return <SavedDashboard key={id} id={id} />;
}

export function SavedDashboard({ id }: { id: string | undefined }) {
  return (
    <ResourceDeletionBoundary key={id}>
      <DashboardDetail id={id} />
    </ResourceDeletionBoundary>
  );
}

function DashboardDetail({ id }: { id: string | undefined }) {
  const [editing, setEditing] = useState(false);
  const board = useDashboardRead('getDashboard', { id }, { enabled: !!id, staleTime: 0 });
  const saved = board.isFetchedAfterMount ? board.data?.data : undefined;
  const name = board.isError ? undefined : saved?.summary.name;
  const config = saved && supportedConfiguration(saved.configuration) ? saved.configuration : undefined;
  const view = useDashboardView(config);
  const canManage = useCanManageDashboards();
  const [, setSegmentTitle] = useSegmentTitle();
  useEffect(() => {
    setSegmentTitle(name ? { name, action: 'Dashboard' } : null);
    return () => setSegmentTitle(null);
  }, [name, setSegmentTitle]);
  if (board.isError)
    return <ResourceReadError page error={board.error} refetch={board.refetch} isFetching={board.isFetching} />;
  if (!saved) return <DashboardSkeleton />;
  const edit = editing && config && saved.summary.canEdit;
  const openEditor = config && saved.summary.canEdit ? () => setEditing(true) : undefined;
  return (
    <AppContent className="flex flex-col gap-(--section-gap)">
      {!edit && (
        <DashboardHeader
          id={saved.summary.id}
          name={saved.summary.name}
          description={config?.description ?? undefined}
          filters={
            config &&
            config.widgets.length > 0 && (
              <>
                <DashboardScopeControl config={config} view={view} />
                <DashboardRangeControl config={config} view={view} />
              </>
            )
          }
          secondary={config && canManage && <DuplicateDashboard name={saved.summary.name} configuration={config} />}
          badge={<DashboardVisibilityHint visibility={saved.summary.visibility} />}
          edit={openEditor}>
          <ResourceRemovalActions>
            <DashboardActions board={saved.summary} />
          </ResourceRemovalActions>
        </DashboardHeader>
      )}
      <ResourceDetailContent>
        {config ? (
          <div hidden={!!edit}>
            <DashboardView config={config} view={view} editing={!!edit} onAddWidget={openEditor} />
          </div>
        ) : (
          <UnsupportedConfiguration />
        )}
      </ResourceDetailContent>
      {edit && (
        <Suspense fallback={<Loader />}>
          <Editor board={saved.summary} initial={config} close={() => setEditing(false)} />
        </Suspense>
      )}
    </AppContent>
  );
}
