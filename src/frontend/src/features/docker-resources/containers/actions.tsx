import { Eye, FolderOpen, FolderInput, PackagePlus, Trash } from 'lucide-react';
import {
  type ContainerView,
  type ContainerRuntimeView,
  ContainerStateStatus,
  PlatformType,
  StackImportKind,
  ResourceControlState,
  StackReleaseStatus,
} from '@/api/generated/api.types';
import { createActionsBuilder } from '@/components/custom/actions-builder';
import { isUnmanagedContainer } from '@/lib/utils';
import { useNavigate } from 'react-router';
import { usePlatformContext } from '@/lib/context/app-context';
import { CommandAction, ToggleAction } from '@/components/custom/actions-builder';
import { Ban, Pause, Play, RotateCcw, StepForward } from 'lucide-react';

interface BaseContainerResource {
  name: string;
  state: ContainerStateStatus;
  controlState: ResourceControlState;
  isSystem: boolean;
  isSwarmTask?: boolean;
  projectionStaleSince?: number | string | null;
}

export type ContainerStackGroupResource = {
  id: string;
  platformId: string;
  name: string;
  containerId: string;
  state: ContainerStateStatus;
  controlState: ResourceControlState;
  stackId: string | null;
  stack: string | null;
  lastStats: Omit<NonNullable<ContainerView['lastStats']>, 'containerId' | 'created'> | null;
  ports: ContainerView['ports'];
  deploymentId: null;
  isSystem: boolean;
  systemRole: null;
  isSwarmTask: boolean;
  imageView?: null;
  displayStatus: StackReleaseStatus;
  capabilities?: ContainerView['capabilities'];
  projectionStaleSince?: number | string | null;
  containers: ContainerView[];
  isStackGroup: true;
};

export type ContainerActionResource = ContainerView | ContainerStackGroupResource;

export const isContainerStackGroup = (
  resource: ContainerActionResource | ContainerRuntimeView,
): resource is ContainerStackGroupResource => 'isStackGroup' in resource && resource.isStackGroup;

type ContainerActionKey = 'start' | 'stop' | 'pause' | 'unpause' | 'restart';
type ContainerVariablesFactory<T extends BaseContainerResource> = (
  resources: T | T[],
  action: ContainerActionKey,
) => any;

const isProcessing = (r: BaseContainerResource) => r.controlState === ResourceControlState.Processing;
const isStale = (r: BaseContainerResource) => r.projectionStaleSince != null;

const canStart = (x: BaseContainerResource) =>
  !x.isSystem &&
  !x.isSwarmTask &&
  !isStale(x) &&
  x.state !== ContainerStateStatus.Running &&
  x.state !== ContainerStateStatus.Offline &&
  x.state !== ContainerStateStatus.Paused &&
  !isProcessing(x);

const canStop = (x: BaseContainerResource) =>
  !x.isSystem &&
  !x.isSwarmTask &&
  !isStale(x) &&
  (x.state === ContainerStateStatus.Running || x.state === ContainerStateStatus.Paused) &&
  !isProcessing(x);

const canPause = (x: BaseContainerResource) =>
  !x.isSystem && !x.isSwarmTask && !isStale(x) && x.state === ContainerStateStatus.Running && !isProcessing(x);

const canUnpause = (x: BaseContainerResource) =>
  !x.isSystem && !x.isSwarmTask && !isStale(x) && x.state === ContainerStateStatus.Paused && !isProcessing(x);

const canRestart = (x: BaseContainerResource) =>
  !x.isSystem &&
  !x.isSwarmTask &&
  !isStale(x) &&
  (x.state === ContainerStateStatus.Running || x.state === ContainerStateStatus.Paused) &&
  !isProcessing(x);

export const createContainerActions = <T extends BaseContainerResource>(
  useVariables: ContainerVariablesFactory<T>,
  getActionTargets: (resource: T, action: ContainerActionKey) => BaseContainerResource[] = (resource) => [resource],
) => {
  const canExecute = (
    resources: T | T[],
    action: ContainerActionKey,
    predicate: (resource: BaseContainerResource) => boolean,
  ) => {
    const selected = Array.isArray(resources) ? resources : [resources];
    if (selected.some((resource) => getActionTargets(resource, action).some((target) => target.isSystem))) {
      return false;
    }
    return selected.every((resource) => getActionTargets(resource, action).some(predicate));
  };

  const disabledReason = (resources: T | T[], action: ContainerActionKey) => {
    const selected = Array.isArray(resources) ? resources : [resources];
    const targets = selected.flatMap((resource) => getActionTargets(resource, action));
    if (!targets.length) return 'Select a container first.';
    if (targets.some((target) => target.isSystem)) return 'Citadel system containers are protected from this action.';
    if (targets.some((target) => target.isSwarmTask)) return 'Manage Swarm task containers through their service.';
    if (targets.some(isStale)) return 'Container state is out of date. Refresh before trying again.';
    if (targets.some(isProcessing)) return 'A container operation is already in progress.';
    if (targets.some((target) => target.state === ContainerStateStatus.Offline))
      return 'The container platform is offline.';
    return 'This action is unavailable for one or more selected container states.';
  };

  const startAction: CommandAction<T, 'startContainers'> = {
    key: 'start',
    type: 'command',
    emphasized: true,
    icon: Play,
    mutateKey: 'startContainers',
    useVariables: (r) => ({ data: useVariables(r, 'start') }),
    canExecute: (r) => canExecute(r, 'start', canStart),
    disabledReason: (r) => disabledReason(r, 'start'),
  };

  const stopAction: CommandAction<T, 'stopContainers'> = {
    key: 'stop',
    type: 'command',
    icon: Ban,
    mutateKey: 'stopContainers',
    useVariables: (r) => ({ data: useVariables(r, 'stop') }),
    canExecute: (r) => canExecute(r, 'stop', canStop),
    disabledReason: (r) => disabledReason(r, 'stop'),
  };

  const pauseAction: ToggleAction<T, 'pauseContainers' | 'unpauseContainers'> = {
    key: 'pauseToggle',
    type: 'toggle',
    primary: {
      title: 'Pause',
      icon: Pause,
      mutateKey: 'pauseContainers',
      useVariables: (r) => ({ data: useVariables(r, 'pause') }),
      canExecute: (r) => canExecute(r, 'pause', canPause),
      disabledReason: (r) => disabledReason(r, 'pause'),
    },
    secondary: {
      title: 'Resume',
      icon: StepForward,
      mutateKey: 'unpauseContainers',
      useVariables: (r) => ({ data: useVariables(r, 'unpause') }),
      canExecute: (r) => canExecute(r, 'unpause', canUnpause),
      disabledReason: (r) => disabledReason(r, 'unpause'),
    },
  };

  const restartAction: CommandAction<T, 'restartContainers'> = {
    key: 'restart',
    type: 'command',
    icon: RotateCcw,
    mutateKey: 'restartContainers',
    useVariables: (r) => ({ data: useVariables(r, 'restart') }),
    canExecute: (r) => canExecute(r, 'restart', canRestart),
    disabledReason: (r) => disabledReason(r, 'restart'),
  };

  return { startAction, stopAction, pauseAction, restartAction };
};

const getContainers = (resources: ContainerActionResource | ContainerActionResource[]) => {
  const selected = Array.isArray(resources) ? resources : [resources];
  return selected.flatMap((resource) => (isContainerStackGroup(resource) ? resource.containers : [resource]));
};

export const isAdoptableContainer = (resource: ContainerActionResource | ContainerRuntimeView) =>
  !isContainerStackGroup(resource) && !resource.stack && isUnmanagedContainer(resource);

export const isContainerAdoptionAvailable = (
  resource: ContainerActionResource | ContainerRuntimeView,
  platformType?: PlatformType,
) => platformType === PlatformType.Docker && isAdoptableContainer(resource);

export const isImportableStack = (resource: ContainerActionResource | ContainerRuntimeView) => {
  const containers = isContainerStackGroup(resource) ? resource.containers : [resource];
  return (
    !!resource.stack &&
    !resource.stackId &&
    containers.length > 0 &&
    containers.every(
      (container) =>
        container.canImportStack === true &&
        !container.projectStackId &&
        !container.isSystem &&
        !container.deploymentId &&
        !container.stackId,
    )
  );
};

export const isImportableStackSelection = (resources: ContainerActionResource[]) => {
  const first = resources[0];
  if (!first?.stack) return false;

  return resources.every(
    (resource) =>
      resource.platformId === first.platformId && resource.stack === first.stack && isImportableStack(resource),
  );
};

// Only the per-actor project action may navigate from a pending member.
// Never infer an association from its Compose labels or a selected peer.
export function projectStack(resources: (ContainerActionResource | ContainerRuntimeView)[]) {
  const members = resources.flatMap((row) => (isContainerStackGroup(row) ? row.containers : [row]));
  const first = members[0];
  return first?.projectStackId &&
    first.stack &&
    members.every(
      (row) =>
        row.platformId === first.platformId && row.stack === first.stack && row.projectStackId === first.projectStackId,
    )
    ? first.projectStackId
    : undefined;
}

export const openProjectAction = {
  key: 'openStack',
  title: 'Open Stack',
  type: 'command' as const,
  icon: FolderOpen,
  useHandler: ({
    resources,
  }: {
    resources: ContainerActionResource | ContainerRuntimeView | (ContainerActionResource | ContainerRuntimeView)[];
  }) => {
    const navigate = useNavigate();
    const id = projectStack(Array.isArray(resources) ? resources : [resources]);
    return {
      canExecute: !!id,
      isPending: false,
      run: () => {
        if (id) navigate(`/stacks/edit/${id}`);
      },
    };
  },
};

export const isSwarmStackGroup = (resource: ContainerActionResource | ContainerRuntimeView) =>
  isContainerStackGroup(resource) &&
  resource.containers.length > 0 &&
  resource.containers.every((container) => container.isSwarmTask);

const getStackImportKind = (resources: ContainerActionResource | ContainerActionResource[]) => {
  const selection = Array.isArray(resources) ? resources : [resources];
  const containers = selection.flatMap((resource) =>
    isContainerStackGroup(resource) ? resource.containers : [resource],
  );
  return containers.length > 0 && containers.every((container) => container.isSwarmTask)
    ? StackImportKind.SwarmStack
    : StackImportKind.ComposeProject;
};

export const canDeleteContainers = (resources: BaseContainerResource | BaseContainerResource[]) => {
  const selected = Array.isArray(resources) ? resources : [resources];
  return (
    selected.length > 0 &&
    selected.every(
      (container) =>
        !container.isSystem &&
        !isStale(container) &&
        container.controlState === ResourceControlState.Idle &&
        container.state !== ContainerStateStatus.Offline &&
        (!container.isSwarmTask ||
          container.state === ContainerStateStatus.Exited ||
          container.state === ContainerStateStatus.Dead),
    )
  );
};

const eligibleFor = (action: ContainerActionKey) =>
  ({
    start: canStart,
    stop: canStop,
    pause: canPause,
    unpause: canUnpause,
    restart: canRestart,
  })[action];

const useVariables = (resources: ContainerActionResource | ContainerActionResource[], action: ContainerActionKey) =>
  Array.from(
    new Set(
      getContainers(resources)
        .filter(eligibleFor(action))
        .map((r) => r.id),
    ),
  );

const getActionTargets = (resource: ContainerActionResource) =>
  isContainerStackGroup(resource) ? resource.containers : [resource];

const { startAction, stopAction, pauseAction, restartAction } = createContainerActions<ContainerActionResource>(
  useVariables,
  getActionTargets,
);

const { dropdown: baseContainerDropdownActions, group: baseContainerGroupActions } =
  createActionsBuilder<ContainerActionResource>()
    .addAction(startAction)
    .addAction(stopAction)
    .addAction(pauseAction)
    .addAction(restartAction)
    .addAction({
      key: 'adopt',
      title: 'Adopt Container',
      type: 'command',
      separatorBefore: true,
      icon: PackagePlus,
      requiredCapabilities: ['canInspect'],
      useHandler: ({ resources }) => {
        const navigate = useNavigate();
        const { currentPlatform } = usePlatformContext();
        const selected = Array.isArray(resources) ? resources[0] : resources;
        const canExecute =
          !!selected && isContainerAdoptionAvailable(selected, currentPlatform?.type) && !isProcessing(selected);

        return {
          canExecute,
          isPending: false,
          run: () => {
            if (!canExecute || !selected || isContainerStackGroup(selected)) return;
            navigate(`/deployments/add?adoptFrom=${selected.id}`);
          },
        };
      },
    })
    .addAction({ ...openProjectAction, key: 'openStack' })
    .addAction({
      key: 'importStack',
      title: 'Import Stack',
      type: 'command',
      separatorBefore: true,
      icon: FolderInput,
      requiredCapabilities: ['canInspect'],
      useHandler: ({ resources }) => {
        const navigate = useNavigate();
        const { currentPlatform } = usePlatformContext();
        const selection = Array.isArray(resources) ? resources : [resources];
        const selected = selection[0];
        const projectName = selected?.stack;
        const projectContainers = selection.flatMap((resource) =>
          isContainerStackGroup(resource) ? resource.containers : [resource],
        );
        const canExecute =
          (currentPlatform?.type === PlatformType.Docker || currentPlatform?.type === PlatformType.DockerSwarm) &&
          !!selected &&
          isImportableStackSelection(selection) &&
          !isProcessing(selected) &&
          projectContainers.every((container) => !isProcessing(container));

        return {
          canExecute,
          isPending: false,
          run: () => {
            if (!canExecute || !selected || !projectName) return;
            const query = new URLSearchParams({
              importPlatform: selected.platformId,
              importProject: projectName,
              importKind: getStackImportKind(selection),
            });
            navigate(`/stacks/add?${query.toString()}`);
          },
        };
      },
    })
    .addAction({
      key: 'details',
      type: 'command',
      icon: Eye,
      requiredCapabilities: ['canInspect'],
      useHandler: ({ resources }) => {
        const navigate = useNavigate();
        const { currentPlatform } = usePlatformContext();
        const selected = Array.isArray(resources) ? resources[0] : resources;
        let canExecute = !!selected;
        if (Array.isArray(resources)) {
          canExecute &&= resources.length === 1;
        }
        const canOpenDetails = canExecute && (!isContainerStackGroup(selected) || !!selected.stackId);
        return {
          canExecute: canOpenDetails,
          isPending: false,
          run: () => {
            if (!canOpenDetails || !selected) return;
            if (isContainerStackGroup(selected) && selected.stackId) {
              navigate(`/stacks/edit/${selected.stackId}`);
              return;
            }
            navigate(`/platforms/${currentPlatform?.id}/containers/${selected.id}`);
          },
        };
      },
    })
    .addAction({
      key: 'delete',
      type: 'command',
      icon: Trash,
      mutateKey: 'deleteContainers',
      canExecute: (resources) => canDeleteContainers(getContainers(resources)),
      separatorBefore: true,
      confirm: true,
      destructive: true,
      resourceType: 'Container',
      useVariables: (resources) => {
        const containerIds = Array.from(new Set(getContainers(resources).map((r) => r.id)));
        return { data: { force: true, containerIds } };
      },
    })
    .build();

const OpenProject = baseContainerDropdownActions.openStack;
const OpenProjectGroup = baseContainerGroupActions.openStack;
const ContainerOpenProjectAction: typeof OpenProject = (props) =>
  projectStack([props.resource]) ? <OpenProject {...props} /> : null;
const ContainerOpenProjectGroupAction: typeof OpenProjectGroup = (props) =>
  projectStack(props.resources) ? <OpenProjectGroup {...props} /> : null;

const AdoptAction = baseContainerDropdownActions.adopt;
const ImportStackAction = baseContainerDropdownActions.importStack;
const AdoptGroupAction = baseContainerGroupActions.adopt;
const ImportStackGroupAction = baseContainerGroupActions.importStack;

const useContainerImportPlatform = () => usePlatformContext().currentPlatform?.type;

const ContainerAdoptDropdownAction: typeof AdoptAction = (props) =>
  useContainerImportPlatform() === PlatformType.Docker && isAdoptableContainer(props.resource) ? (
    <AdoptAction {...props} />
  ) : null;

const ContainerImportStackDropdownAction: typeof ImportStackAction = (props) => {
  const platformType = useContainerImportPlatform();
  const supported =
    platformType === PlatformType.Docker ||
    (platformType === PlatformType.DockerSwarm && (!props.resource.isSwarmTask || isSwarmStackGroup(props.resource)));
  return supported && isImportableStack(props.resource) ? <ImportStackAction {...props} /> : null;
};

const ContainerAdoptGroupAction: typeof AdoptGroupAction = (props) =>
  useContainerImportPlatform() === PlatformType.Docker &&
  props.resources.length === 1 &&
  isAdoptableContainer(props.resources[0]) ? (
    <AdoptGroupAction {...props} />
  ) : null;

const ContainerImportStackGroupAction: typeof ImportStackGroupAction = (props) => {
  const platformType = useContainerImportPlatform();
  const supported = platformType === PlatformType.Docker || platformType === PlatformType.DockerSwarm;
  return supported && isImportableStackSelection(props.resources) ? <ImportStackGroupAction {...props} /> : null;
};

export const ContainerDropdownActions = {
  ...baseContainerDropdownActions,
  openStack: ContainerOpenProjectAction,
  adopt: ContainerAdoptDropdownAction,
  importStack: ContainerImportStackDropdownAction,
} satisfies typeof baseContainerDropdownActions;

export const ContainerGroupActions: typeof baseContainerGroupActions = {
  ...baseContainerGroupActions,
  openStack: ContainerOpenProjectGroupAction,
  adopt: ContainerAdoptGroupAction,
  importStack: ContainerImportStackGroupAction,
};
