import { WorkflowMembership } from '@/features/workflows/definitions';
import { activitiesTab, configTab, resourceActions, resourceTags } from '@/components/custom/resource-form-parts';
import { History } from 'lucide-react';
import { useQueryClient } from '@tanstack/react-query';
import { AuthorizedProject, BuildRunStatus } from '@/api/generated/api.types';
import { StateIndicator } from '@/components/custom/state-indicator';
import { useRealtimeGroup } from '@/hooks/useRealtimeGroup';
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
      PrimaryAction: BuildInfoActions.build,
      ActionButtons: resourceActions(BuildInfoActions, ['edit', 'duplicate']),
      Tags: resourceTags('Build'),
      SecondaryActions: ({ resource }) => <BuildInfoActions.duplicate resource={resource} />,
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
    TabActions: ({ resource }) => <WorkflowMembership buildProjectId={resource.id} />,
    Tabs: [
      configTab(BuildForm),
      {
        label: 'Runs',
        Icon: History,
        Content: ({ resource }) => <BuildRunsTab resource={resource as AuthorizedProject} />,
      },
      activitiesTab('Build'),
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
