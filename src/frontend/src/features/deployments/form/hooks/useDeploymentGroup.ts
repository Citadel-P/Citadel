import { mergeConfigFiles, refreshWorkloadBindings, refreshWorkloadConfig } from '@/hooks/useWorkloadReconciliation';
import { useCallback } from 'react';
import { RealtimeConnection } from '@/lib/realtime-connection';
import { useQueryClient } from '@tanstack/react-query';
import { DeploymentView } from '@/api/generated/api.types';
import { ResourceResponse } from '@/api/types';
import { useRealtimeGroup } from '@/hooks/useRealtimeGroup';
import { useRead } from '@/lib/hooks';

export const useDeploymentGroup = (deploymentId: string) => {
  const { data, isLoading, error, refetch, isFetching } = useRead('getDeployment', { deploymentId });
  const queryClient = useQueryClient();

  const handleDeploymentInfoUpdated = useCallback(
    (deployment: DeploymentView, action: string, hint?: string) => {
      if (deployment.id !== deploymentId || action === 'delete') return;
      const key = ['getDeployment', { deploymentId }];
      const previous = queryClient.getQueryData<ResourceResponse<'getDeployment'>>(key)?.data;
      if (previous && deployment.rowVersion < previous.rowVersion) return;
      refreshWorkloadConfig(
        queryClient,
        ['getDeploymentConfig', { deploymentId }],
        deployment.rowVersion,
        previous?.rowVersion,
      );
      refreshWorkloadBindings(
        queryClient,
        'Deployment',
        deploymentId,
        hint === 'bindings' || (!!previous && previous.bindingStatus !== deployment.bindingStatus),
        previous && deployment.rowVersion > previous.rowVersion ? deployment.spec?.environmentVariables : undefined,
      );
      if (
        previous &&
        (previous.dockerContainerId !== deployment.dockerContainerId ||
          previous.platformId !== deployment.platformId ||
          previous.status !== deployment.status ||
          previous.controlState !== deployment.controlState ||
          previous.platformStatus !== deployment.platformStatus)
      ) {
        void queryClient.invalidateQueries({ queryKey: ['getDeploymentContainerInfo', { id: deploymentId }] });
      }
      if (!previous && !deployment.spec) return;
      const files = mergeConfigFiles(previous?.spec?.configFiles, deployment.spec?.configFiles);
      void queryClient.cancelQueries({ queryKey: key, exact: true });
      if (files?.some((file) => file.revision && file.content == null)) {
        void queryClient.invalidateQueries({ queryKey: key, exact: true });
        return;
      }
      queryClient.setQueryData<{ data: DeploymentView }>(key, (current) => ({
        ...current,
        data: mergeDeploymentInfo(
          current?.data ?? deployment,
          deployment.spec ? { ...deployment, spec: { ...deployment.spec, configFiles: files } } : deployment,
        ),
      }));
    },
    [deploymentId, queryClient],
  );

  const setupEventListeners = useCallback(
    (hubConnection: RealtimeConnection) => {
      hubConnection.on('DeploymentInfoUpdated', handleDeploymentInfoUpdated);
    },
    [handleDeploymentInfoUpdated],
  );

  const removeEventListeners = useCallback(
    (hubConnection: RealtimeConnection) => {
      hubConnection.off('DeploymentInfoUpdated', handleDeploymentInfoUpdated);
    },
    [handleDeploymentInfoUpdated],
  );

  useRealtimeGroup({
    groupName: 'deployment:' + deploymentId,
    skip: !deploymentId,
    setupEventListeners,
    removeEventListeners,
  });

  return { error, refetch, isFetching, deployment: data?.data, isLoading };
};

export const mergeDeploymentInfo = (current: DeploymentView, update: DeploymentView): DeploymentView => {
  const spec = update.spec
    ? {
        ...update.spec,
        image: normalizeMessagePackUnion(update.spec.image) as DeploymentView['spec']['image'],
      }
    : current.spec;
  const info = normalizeMessagePackUnion(update.latestActivityView?.info) as NonNullable<
    DeploymentView['latestActivityView']
  >['info'];

  return {
    ...update,
    backupCoverage: update.backupCoverage ?? current.backupCoverage,
    copyEligibility: update.copyEligibility ?? current.copyEligibility,
    capabilities: update.capabilities ?? current.capabilities,
    spec,
    latestActivityView: update.latestActivityView ? { ...update.latestActivityView, info } : null,
  };
};

const normalizeMessagePackUnion = (value: unknown): unknown => {
  if (
    !Array.isArray(value) ||
    typeof value[0] !== 'string' ||
    value[1] === null ||
    typeof value[1] !== 'object' ||
    Array.isArray(value[1])
  ) {
    return value;
  }

  return { ...value[1], $type: value[0] };
};
