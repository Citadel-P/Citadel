import { FolderInput, PackagePlus, Trash } from 'lucide-react';
import { useNavigate } from 'react-router';
import { usePlatformContext } from '@/lib/context/app-context';
import { createActionsBuilder } from '@/components/custom/actions-builder';
import {
  canDeleteContainers,
  createContainerActions,
  isContainerAdoptionAvailable,
  isImportableStack,
  openProjectAction,
  projectStack,
} from '../actions';
import { PlatformType, ResourceControlState, StackImportKind } from '@/api/generated/api.types';
import type { ContainerDetailsView } from '../hooks/useContainerInfoGroup';

const useVariables = (resources: ContainerDetailsView | ContainerDetailsView[]) =>
  Array.isArray(resources) ? resources.map((r) => r.id) : [resources.id];

const { startAction, stopAction, pauseAction, restartAction } = createContainerActions(useVariables);

export const { info: ContainerInfoActions } = createActionsBuilder<ContainerDetailsView>()
  .addAction(startAction)
  .addAction(stopAction)
  .addAction(pauseAction)
  .addAction(restartAction)
  .addAction({
    key: 'adopt',
    title: 'Adopt Container',
    type: 'command',
    icon: PackagePlus,
    requiredCapabilities: ['canInspect'],
    useHandler: ({ resources }) => {
      const navigate = useNavigate();
      const { currentPlatform } = usePlatformContext();
      const selected = Array.isArray(resources) ? resources[0] : resources;
      const canExecute =
        !!selected &&
        isContainerAdoptionAvailable(selected, currentPlatform?.type) &&
        selected.controlState !== ResourceControlState.Processing;

      return {
        canExecute,
        isPending: false,
        run: () => {
          if (!canExecute || !selected) return;
          navigate(`/deployments/add?adoptFrom=${selected.resourceId}`);
        },
      };
    },
  })
  .addAction({ ...openProjectAction, key: 'openStack' })
  .addAction({
    key: 'importStack',
    title: 'Import Stack',
    type: 'command',
    icon: FolderInput,
    requiredCapabilities: ['canInspect'],
    useHandler: ({ resources }) => {
      const navigate = useNavigate();
      const { currentPlatform } = usePlatformContext();
      const selected = Array.isArray(resources) ? resources[0] : resources;
      const canExecute =
        (currentPlatform?.type === PlatformType.Docker || currentPlatform?.type === PlatformType.DockerSwarm) &&
        !!selected &&
        !selected.isSwarmTask &&
        isImportableStack(selected) &&
        selected.controlState !== ResourceControlState.Processing;

      return {
        canExecute,
        isPending: false,
        run: () => {
          if (!canExecute || !selected?.stack) return;
          const query = new URLSearchParams({
            importPlatform: selected.platformId,
            importProject: selected.stack,
            importKind: selected.isSwarmTask ? StackImportKind.SwarmStack : StackImportKind.ComposeProject,
          });
          navigate(`/stacks/add?${query.toString()}`);
        },
      };
    },
  })
  .addAction({
    key: 'delete',
    type: 'command',
    icon: Trash,
    mutateKey: 'deleteContainers',
    confirm: true,
    destructive: true,
    resourceType: 'Container',
    canExecute: canDeleteContainers,
    useVariables: (resource) => {
      const selected = Array.isArray(resource) ? resource : [resource];
      return { data: { force: true, containerIds: selected.map((r) => r.resourceId) } };
    },
    useSuccessHandler: () => {
      const navigate = useNavigate();
      const { currentPlatform } = usePlatformContext();
      return () => {
        navigate(`/platforms/${currentPlatform?.id}/containers`);
      };
    },
  })
  .build();

export const getContainerManagementAction = (resource: ContainerDetailsView, platformType?: PlatformType) => {
  if (platformType !== PlatformType.Docker && platformType !== PlatformType.DockerSwarm) return undefined;
  if (isContainerAdoptionAvailable(resource, platformType)) return ContainerInfoActions.adopt;
  if (resource.isSwarmTask) return undefined;
  if (projectStack([resource])) return ContainerInfoActions.openStack;
  if (isImportableStack(resource)) return ContainerInfoActions.importStack;
  return undefined;
};
