import { Activity, History, SlidersHorizontal } from 'lucide-react';
import { useQueryClient } from '@tanstack/react-query';
import { AuthorizedProject, BuildRunStatus } from '@/api/generated/api.types';
import { GenericActionBarButtons } from '@/components/custom/action-bar';
import { StateIndicator } from '@/components/custom/state-indicator';
import { ActivitiesTab } from '@/features/activities';
import { ResourceHeaderTagsEditor } from '@/features/tags/components';
import { useRealtimeGroup } from '@/hooks/useRealtimeGroup';
import { hasCapability } from '@/lib/resource-capabilities';
import { useRead } from '@/lib/hooks';
import { RequiredFormComponents, RequiredFormFields } from '@/pages/types';
import { RealtimeConnection } from '@/lib/realtime-connection';
import { useCallback, useEffect, useRef, useState } from 'react';
import { BuildInfoActions } from '../actions';
import { isActiveBuildRun, isBuildProjectActive, selectBuildProjectLatestRun } from '../build-run-state';
import { BuildForm } from './form';
import { BuildRunsTab } from './runs';
import { AlertMessage } from '@/components/custom/alert-message';

type BuildFormResource = AuthorizedProject & RequiredFormFields;

export const BuildFormComponents: RequiredFormComponents<BuildFormResource> = {
  AddForm: {
    Header: {
      title: 'Build',
    },
    Content: () => <BuildForm mode="add" />,
  },
  EditForm: {
    Header: {
      Indicator: ({ resource }) => {
        const build = resource as AuthorizedProject;
        return <BuildHeaderIndicator build={build} />;
      },
      ActionButtons: ({ resource }) => {
        const { edit: _edit, duplicate: _duplicate, ...actions } = BuildInfoActions;
        return <GenericActionBarButtons resource={resource} actions={Object.values(actions)} />;
      },
      Tags: ({ resource }) => (
        <div className="flex min-w-0 flex-wrap items-center gap-2">
          <ResourceHeaderTagsEditor
            resourceType="Build"
            resourceId={(resource as AuthorizedProject).id}
            tags={(resource as AuthorizedProject).tags}
            disabled={!hasCapability(resource, 'canWrite')}
          />
          <BuildInfoActions.duplicate resource={resource} />
        </div>
      ),
    },
    SubHeader: ({ resource }) => {
      const run = resource.latestRun;
      if (!run || ![BuildRunStatus.Failed, BuildRunStatus.TimedOut, BuildRunStatus.Interrupted].includes(run.status)) {
        return null;
      }
      return (
        <AlertMessage type="error" title="Build Error">
          {run.errorMessage ||
            `Build ${run.status === BuildRunStatus.TimedOut ? 'timed out' : run.status === BuildRunStatus.Interrupted ? 'was interrupted' : 'failed'}. See the run logs for details.`}
        </AlertMessage>
      );
    },
    Tabs: [
      {
        label: 'Config',
        Icon: SlidersHorizontal,
        Content: ({ resource, metadataChanged }) => (
          <BuildForm
            mode="edit"
            resource={resource as AuthorizedProject}
            disabled={!hasCapability(resource, 'canWrite')}
            metadataChanged={metadataChanged}
          />
        ),
      },
      {
        label: 'Runs',
        Icon: History,
        Content: ({ resource }) => <BuildRunsTab resource={resource as AuthorizedProject} />,
      },
      {
        label: 'Activities',
        Icon: Activity,
        Content: ({ resource }) => (
          <ActivitiesTab resourceId={(resource as AuthorizedProject).id} resourceType="Build" />
        ),
      },
    ],
    useData(id: string) {
      const client = useQueryClient();
      const { data, isLoading, error, refetch, isFetching } = useRead('getBuildProject', { id });
      const [build, setBuild] = useState<BuildFormResource | undefined>(data?.data as BuildFormResource | undefined);
      const lastDataRef = useRef<AuthorizedProject | undefined>(data?.data);

      useEffect(() => {
        if (data?.data && data.data !== lastDataRef.current) {
          lastDataRef.current = data.data;
          setBuild((prev) => mergeBuildProjectUpdate(prev, data.data));
        }
      }, [data?.data]);

      const handleBuildProjectInfoUpdated = useCallback(
        (project: AuthorizedProject, action: string) => {
          if (project.id !== id) return;
          if (action === 'delete') {
            const queryKey = ['getBuildProject', { id }];
            void client.cancelQueries({ queryKey, exact: true });
            client.setQueryData(queryKey, null);
            lastDataRef.current = undefined;
            setBuild(undefined);
            return;
          }

          setBuild((prev) => mergeBuildProjectUpdate(prev, project));
        },
        [id, client],
      );

      const setupEventListeners = useCallback(
        (hubConnection: RealtimeConnection) => {
          hubConnection.on('BuildProjectInfoUpdated', handleBuildProjectInfoUpdated);
        },
        [handleBuildProjectInfoUpdated],
      );

      const removeEventListeners = useCallback(
        (hubConnection: RealtimeConnection) => {
          hubConnection.off('BuildProjectInfoUpdated', handleBuildProjectInfoUpdated);
        },
        [handleBuildProjectInfoUpdated],
      );

      useRealtimeGroup({
        groupName: `build-project:${id}`,
        setupEventListeners,
        removeEventListeners,
      });

      return { error, refetch, isFetching, item: build, isLoading };
    },
  },
};

function BuildHeaderIndicator({ build }: { build: AuthorizedProject }) {
  const latestRun = build.latestRun;
  const isProjectProcessing = isBuildProjectActive(build);

  if (!latestRun) {
    return (
      <StateIndicator
        variant="badge"
        value={isProjectProcessing ? BuildRunStatus.Queued : build.enabled}
        isProcessing={isProjectProcessing}
        enableLabel={!isProjectProcessing}
        kind={isProjectProcessing ? 'buildRun' : undefined}
      />
    );
  }

  return (
    <StateIndicator
      variant="badge"
      value={latestRun.status}
      isProcessing={isProjectProcessing && isActiveBuildRun(latestRun)}
      kind="buildRun"
    />
  );
}

function mergeBuildProjectUpdate(prev: BuildFormResource | undefined, project: AuthorizedProject): BuildFormResource {
  if (!prev) return project as BuildFormResource;

  const latestRun = selectBuildProjectLatestRun(project, prev.latestRun);
  return { ...prev, ...project, latestRun } as BuildFormResource;
}
