import { platformAvailabilityFields } from './platform-availability-fields';
import { isPlatformPaused } from '@/lib/resource-capabilities';
import { QuietHoursField } from '@/components/custom/quiet-hours-field';
import { ResourceReadError } from '@/components/custom/resource-read-error';
import { DirectAgentPolicy } from '@/components/custom/direct-agent-policy';
import {
  Moon,
  Power,
  CheckCheck,
  Clipboard,
  KeyRound,
  PlugZap,
  RefreshCw,
  Server,
  ShieldCheck,
  Terminal,
  Wrench,
} from 'lucide-react';
import { resourceDetails } from '@/components/custom/resource-details';
import { AgentSetupView, PlatformConnectorType, PlatformType, PlatformView } from '@/api/generated/api.types';
import { ActionWithDialog } from '@/components/custom/action-with-dialog';
import { AlertMessage } from '@/components/custom/alert-message';
import { EdgeEnrollment } from '@/components/custom/edge-enrollment';
import { EdgeCoreAddress } from '@/components/custom/edge-core-address';
import {
  formEditorClass,
  FieldSegmentedControl,
  defineField,
  defineGroupField,
  defineSection,
  FieldInput,
  FieldSwitch,
  FormShell,
} from '@/components/custom/form-builder';
import { Button } from '@/components/ui/button';
import { useCopyToClipboard } from '@/hooks/useCopyToClipboard';
import { PlatformInventoryContext } from '@/lib/context/app-context';
import { useMutate, useRead } from '@/lib/hooks';
import { MonacoEditor } from '@/lib/monaco';
import { useQueryClient } from '@tanstack/react-query';
import { use, useCallback, useMemo, useState } from 'react';
import { toast } from 'sonner';
import {
  createAgentId,
  createDefaultPlatformInput,
  platformToFormInput,
  PlatformFormInput,
  useCanManageAvailability,
  usePlatformForm,
} from './hooks/usePlatformForm';

const platformTypeInfo = {
  [PlatformType.Docker]: {
    label: 'Docker Standalone',
    description: 'Manage one Docker Engine and its local resources.',
  },
  [PlatformType.DockerSwarm]: {
    label: 'Docker Swarm',
    description: 'Manage an existing Docker Swarm through a manager node.',
  },
} as const;

const connectorInfo = {
  [PlatformConnectorType.Local]: {
    label: 'Local',
    description: 'Connect through the Docker socket mounted on Citadel Core.',
    icon: Server,
  },
  [PlatformConnectorType.Agent]: {
    label: 'Agent',
    description: 'Connect to a Citadel Agent exposed on the target host.',
    icon: PlugZap,
  },
  [PlatformConnectorType.EdgeAgent]: {
    label: 'Edge Agent',
    description: 'Connect through a Citadel Agent that initiates a secure outbound connection.',
    icon: ShieldCheck,
  },
} as const;

export const PlatformForm = ({
  mode,
  resource,
  disabled,
}: {
  mode: 'add' | 'edit';
  resource?: PlatformView;
  disabled?: boolean;
}) => {
  const canManageAvailability = useCanManageAvailability(mode, resource);
  const [newAgentId] = useState(createAgentId);
  const [update, setUpdate] = useState<Partial<PlatformFormInput>>(() =>
    mode === 'add' ? { agentId: newAgentId } : {},
  );
  const queryClient = useQueryClient();
  const { data: platformsData, isLoading: isPlatformsLoading } = useRead('listPlatforms');
  const rotateAgentHubKeyMutation = useMutate('rotateAgentHubKey');
  const { mutateAsync: rotateAgentHubKeyAsync, isPending: isRotatingAgentHubKey } = rotateAgentHubKeyMutation;
  const localPlatformExists = useMemo(
    () =>
      (platformsData?.data.platforms ?? []).some(
        (platform) => platform.connectorType === PlatformConnectorType.Local && platform.id !== resource?.id,
      ),
    [platformsData?.data.platforms, resource?.id],
  );
  const isLocalConnectorDisabled = mode === 'add' && localPlatformExists;
  const defaultConnectorType = isLocalConnectorDisabled ? PlatformConnectorType.Agent : PlatformConnectorType.Local;
  const { createdPlatform, enrollment, isPending, validationErrors, save, regenerateEnrollment } = usePlatformForm(
    mode,
    resource,
  );

  const savedPlatform = mode === 'edit' ? resource : createdPlatform;
  const original = useMemo(
    () => (savedPlatform ? platformToFormInput(savedPlatform) : createDefaultPlatformInput(defaultConnectorType)),
    [savedPlatform, defaultConnectorType],
  );

  // The add form stays open for enrollment. Its creation response never receives status updates.
  const inventory =
    createdPlatform?.connectorType === PlatformConnectorType.EdgeAgent ? use(PlatformInventoryContext) : undefined;
  const enrollmentPlatform =
    inventory?.platforms?.find((platform) => platform.id === createdPlatform?.id) ?? createdPlatform ?? resource;
  const edgeStatusQuery = useRead(
    'getEdgeAgentStatus',
    { id: enrollmentPlatform?.id ?? '' },
    {
      enabled: Boolean(enrollmentPlatform?.id) && enrollmentPlatform?.connectorType === PlatformConnectorType.EdgeAgent,
      cacheRevision: enrollmentPlatform?.status,
    },
  );
  const isEdgeStatusLoading = edgeStatusQuery.isFetching;
  const edgeStatus =
    edgeStatusQuery.isSuccess && edgeStatusQuery.fetchStatus === 'idle' ? edgeStatusQuery.data.data : undefined;
  const connectorType =
    createdPlatform?.connectorType ?? update.connectorType ?? original.connectorType ?? PlatformConnectorType.Local;
  const isAgent = connectorType === PlatformConnectorType.Agent;
  const isEdge = connectorType === PlatformConnectorType.EdgeAgent;
  const platformType = createdPlatform?.type ?? update.type ?? original.type ?? PlatformType.Docker;
  const isSwarm = platformType === PlatformType.DockerSwarm;
  const agentId = createdPlatform?.id ?? resource?.id ?? update.agentId ?? newAgentId;
  const {
    data: agentSetupData,
    isFetching: isAgentSetupLoading,
    error: setupError,
    refetch: retrySetup,
    isFetchedAfterMount,
  } = useRead(
    'getAgentSetup',
    { query: { agentId } },
    {
      enabled: isAgent,
      refetchOnMount: 'always',
    },
  );
  // A cached install command can refer to an identity that has since been revoked.
  const agentSetup: AgentSetupView | undefined = isFetchedAfterMount && !setupError ? agentSetupData?.data : undefined;
  const isEdit = mode === 'edit';
  const formDisabled = disabled || Boolean(createdPlatform);
  const canGenerateEnrollment = Boolean(enrollmentPlatform?.id);
  const dockerCommand = enrollment?.instructions.dockerRunCommand ?? '';
  const rotateAgentHubKey = useCallback(async () => {
    await rotateAgentHubKeyAsync({});
    await Promise.all([
      queryClient.invalidateQueries({ queryKey: ['getAgentSetup'] }),
      queryClient.invalidateQueries({ queryKey: ['getBuildAgentPoolAgentSetup'] }),
    ]);
    toast.success('Agent public key rotated', {
      description: 'Restart every regular Agent with the new public key before using those platforms.',
    });
  }, [queryClient, rotateAgentHubKeyAsync]);

  const connectionPaused = isPlatformPaused(resource?.status);
  const manualPause = (update.enabled ?? original.enabled) === false;
  const schema = useMemo(
    () => ({
      '': defineSection<PlatformFormInput>({
        title: '',
        items: [
          ...(mode === 'add'
            ? [
                resourceDetails({
                  nameHint: 'Provide a unique name for this platform.',
                  namePlaceholder: 'e.g. platform-01',
                  disabled,
                }),
              ]
            : []),
          defineGroupField<PlatformFormInput>({
            id: 'runtime',
            navigation: { icon: Server },
            label: 'Runtime',
            items: [
              defineField({
                key: 'type',
                label: 'Platform Type',
                disabled: isEdit,
                required: true,
                description:
                  mode === 'edit'
                    ? 'Platform type is fixed after creation.'
                    : 'Choose Docker Standalone for one daemon or Docker Swarm for an existing manager node.',
                render: (value, set) => (
                  <PlatformTypeSelector
                    value={value ?? PlatformType.Docker}
                    onChange={(type) => set({ type })}
                    disabled={formDisabled || isEdit}
                  />
                ),
              }),
            ],
          }),
          ...(isSwarm
            ? [
                defineGroupField<PlatformFormInput>({
                  id: 'maintenance',
                  navigation: { icon: Wrench },
                  label: 'Maintenance',
                  items: [
                    defineField({
                      key: 'pruneHistoricalSwarmTaskContainers',
                      label: 'Prune historical task containers',
                      description:
                        'Delete terminal Swarm task containers retained on the connected manager. Running tasks and standalone or Compose containers are never removed.',
                      render: (value, set) => (
                        <FieldSwitch
                          id="prune-historical-swarm-task-containers"
                          checked={value !== false}
                          onChange={(pruneHistoricalSwarmTaskContainers) => set({ pruneHistoricalSwarmTaskContainers })}
                          disabled={formDisabled}
                        />
                      ),
                    }),
                  ],
                }),
              ]
            : []),
          defineGroupField<PlatformFormInput>({
            id: 'connector',
            navigation: { icon: PlugZap },
            label: 'Connector',
            items: [
              defineField({
                key: 'connectorType',
                label: 'Connector',
                disabled: isEdit,
                required: true,
                description: isEdit
                  ? 'The connector is fixed after creation.'
                  : 'Choose how Citadel Core reaches this platform.',
                validate: (value) =>
                  isLocalConnectorDisabled && value === PlatformConnectorType.Local
                    ? 'A Local platform is already configured.'
                    : null,
                render: (value, set) => (
                  <ConnectorTypeSelector
                    value={value ?? defaultConnectorType}
                    disabled={formDisabled || isEdit}
                    localDisabled={isLocalConnectorDisabled}
                    onChange={(next) =>
                      set((prev) => ({
                        ...prev,
                        connectorType: next,
                        address: next === PlatformConnectorType.Agent ? (prev.address ?? '') : null,
                      }))
                    }
                  />
                ),
              }),
              ...(isAgent
                ? [
                    defineField<PlatformFormInput, 'address'>({
                      key: 'address',
                      label: 'Agent Address',
                      required: true,
                      description: connectionPaused
                        ? 'Resume the Platform before changing its Agent address.'
                        : agentSetup?.requiresTls
                          ? 'HTTPS address where Citadel Core can reach the inbound agent.'
                          : 'HTTP or HTTPS address where Citadel Core can reach the inbound agent.',
                      validate: (value) => {
                        if (!value) return 'Required';
                        if (
                          !connectionPaused &&
                          agentSetup?.requiresTls &&
                          !value.toLowerCase().startsWith('https://')
                        ) {
                          return 'HTTPS is required by the Core Agent transport policy.';
                        }
                        return null;
                      },
                      render: (value, set) => (
                        <FieldInput
                          value={value ?? ''}
                          onChange={(address) => set({ address })}
                          placeholder={
                            agentSetup?.requiresTls ? 'https://192.168.1.25:9000' : 'http://192.168.1.25:9000'
                          }
                          disabled={formDisabled || connectionPaused}
                        />
                      ),
                    }),
                  ]
                : []),
            ],
          }),
          ...(isAgent
            ? [
                defineGroupField<PlatformFormInput>({
                  id: 'agent-setup',
                  navigation: { icon: Terminal },
                  label: 'Agent Setup',
                  title: 'Agent Setup',
                  description:
                    'Install the Agent on the Docker host before saving. Direct identity changes take effect immediately.',
                  items: [
                    defineField<PlatformFormInput, 'agentHubPublicKey'>({
                      key: 'agentHubPublicKey',
                      label: 'Hub Public Key',
                      inlineDescription: true,
                      description: 'Public key used by the Agent to verify Citadel Core signatures.',
                      disabled: false,
                      ignoreFormDisabled: true,
                      hideValidationMessage: true,
                      render: () => (
                        <AgentPublicKeyField
                          value={agentSetup?.hubPublicKey ?? ''}
                          placeholder={isAgentSetupLoading ? 'Loading setup details...' : ''}
                          disabled={disabled || isRotatingAgentHubKey}
                          onRotate={rotateAgentHubKey}
                        />
                      ),
                    }),
                    defineField<PlatformFormInput, 'agentId'>({
                      key: 'agentId',
                      label: 'Docker Command',
                      description:
                        agentSetup?.direct?.policy === 'Bound'
                          ? 'Replace the TLS and identity directory paths before running this command on the Docker host.'
                          : agentSetup?.requiresTls
                            ? 'Replace the TLS directory path before running this command on the Docker host.'
                            : undefined,
                      disabled: false,
                      ignoreFormDisabled: true,
                      hideValidationMessage: true,
                      render: (_value, set) =>
                        setupError ? (
                          <ResourceReadError error={setupError} refetch={retrySetup} isFetching={isAgentSetupLoading} />
                        ) : agentSetup ? (
                          <>
                            {agentSetup.direct && (
                              <DirectAgentPolicy
                                key={`${agentSetup.agentId}-${agentSetup.direct.revision}`}
                                agentId={agentSetup.agentId}
                                status={agentSetup.direct}
                                refreshing={isAgentSetupLoading}
                                disabled={disabled}
                              />
                            )}
                            {agentSetup?.direct?.policy !== 'Revoked' && (
                              <SetupCommandEditor
                                value={agentSetup.dockerRunCommand}
                                filename="citadel-agent.sh"
                                onCopy={() => set({ agentId })}
                              />
                            )}
                          </>
                        ) : (
                          <p role="status">Loading Agent setup…</p>
                        ),
                    }),
                  ],
                }),
              ]
            : []),
          ...(isEdge
            ? [
                defineGroupField<PlatformFormInput>({
                  id: 'enrollment',
                  navigation: { icon: KeyRound },
                  label: 'Enrollment',
                  title: 'Enrollment',
                  items: [
                    defineField<PlatformFormInput, 'edgeEnrollmentAction'>({
                      key: 'edgeEnrollmentAction',
                      label: 'Token',
                      disabled,
                      ignoreFormDisabled: true,
                      hideValidationMessage: true,
                      render: () =>
                        canGenerateEnrollment ? (
                          <EdgeEnrollment
                            target="platform"
                            enrollment={enrollment}
                            edgeStatus={edgeStatus}
                            isEdgeStatusLoading={isEdgeStatusLoading}
                            isPending={isPending}
                            onRegenerate={regenerateEnrollment}
                          />
                        ) : (
                          <EdgeEnrollmentPending />
                        ),
                    }),
                    ...(enrollment && edgeStatus?.connectionStatus === 'PendingEnrollment'
                      ? [
                          defineField<PlatformFormInput, 'edgeDockerCommand'>({
                            key: 'edgeDockerCommand',
                            persistDraft: false,
                            label: 'Docker Command',
                            inlineDescription: true,
                            description: 'Run this command on the host that should connect back to Citadel.',
                            disabled: false,
                            ignoreFormDisabled: true,
                            hideValidationMessage: true,
                            render: () => (
                              <EdgeCoreAddress coreUrl={enrollment.instructions.coreUrl} dockerCommand={dockerCommand}>
                                {(command) => <SetupCommandEditor value={command} filename="citadel-edge-agent.sh" />}
                              </EdgeCoreAddress>
                            ),
                          }),
                        ]
                      : []),
                  ],
                }),
              ]
            : []),
        ],
      }),
      ...(canManageAvailability
        ? {
            Advanced: defineSection<PlatformFormInput>({
              title: 'Advanced',
              items: [
                defineGroupField<PlatformFormInput>({
                  id: 'availability',
                  navigation: { icon: Power },
                  label: 'Platform availability',
                  items: platformAvailabilityFields({
                    disabled: formDisabled,
                    manualPause,
                    resumePreset: update.resumePreset,
                    verifyConnection: mode === 'add' && !isEdge,
                  }),
                }),
                defineField<PlatformFormInput, 'windows'>({
                  key: 'windows',
                  navigation: { icon: Moon },
                  label: 'Maintenance windows',
                  description:
                    'Pause this Platform on a recurring schedule. Windows resume automatically unless the Platform is disabled.',
                  render: (value, set) => (
                    <QuietHoursField
                      windowLabel="Maintenance Window"
                      maxWindows={32}
                      quietHours={value ?? []}
                      disabled={formDisabled}
                      onChange={(windows) => set({ windows })}
                    />
                  ),
                }),
              ],
            }),
          }
        : {}),
    }),
    [
      manualPause,
      update.resumePreset,
      connectionPaused,
      canManageAvailability,
      agentId,
      agentSetup,
      canGenerateEnrollment,
      defaultConnectorType,
      disabled,
      dockerCommand,
      edgeStatus,
      enrollment,
      formDisabled,
      isAgent,
      isAgentSetupLoading,
      setupError,
      retrySetup,
      isEdge,
      isEdgeStatusLoading,
      isEdit,
      isLocalConnectorDisabled,
      isPending,
      mode,
      regenerateEnrollment,
      rotateAgentHubKey,
      isRotatingAgentHubKey,
      isSwarm,
    ],
  );

  // Only registration needs the default connector before restoring a draft.
  if (mode === 'add' && isPlatformsLoading) return <p role="status">Loading platforms...</p>;

  return (
    <div className="flex flex-col gap-6 xl:grow">
      {validationErrors && <AlertMessage type="warning">{validationErrors}</AlertMessage>}

      <FormShell
        showValidationLink
        mode={mode}
        schema={schema}
        original={original}
        update={update}
        setUpdate={setUpdate}
        preparePreview={({ resumePreset: _preset, ...settings }) => settings}
        onSave={(input) => {
          // Creating Local changes the list's default to Agent before navigation.
          // Preserve the submitted connector across realtime/cache updates.
          setUpdate((prev) => ({ ...prev, connectorType: input.connectorType ?? PlatformConnectorType.Local }));
          return save({ ...input, agentId });
        }}
        pending={isPending}
        disabled={formDisabled}
        draftKey={isEdit ? `platform:${resource?.id}:config` : 'platform:new'}
        draftVersion={1}
      />
    </div>
  );
};

const EdgeEnrollmentPending = () => (
  <div className="rounded-md border border-dashed border-border bg-muted/20 p-4 text-sm text-muted-foreground">
    Save this Edge Agent platform to generate enrollment instructions.
  </div>
);

const AgentPublicKeyField = ({
  value,
  placeholder,
  disabled,
  onRotate,
}: {
  value: string;
  placeholder?: string;
  disabled?: boolean;
  onRotate: () => Promise<void>;
}) => (
  <div className="flex max-w-full flex-col gap-3">
    <CopyableInput value={value} placeholder={placeholder} />
    <div className="flex flex-col gap-2 rounded-md border border-status-warning-border bg-status-warning-subtle p-3 text-xs text-muted-foreground">
      <div>
        Rotating this key changes how Citadel Core signs requests to regular Agents. Existing regular Agents must be
        restarted with the new public key before they can accept Core requests again.
      </div>
      <ActionWithDialog
        name="rotate"
        title="Rotate Key"
        icon={<RefreshCw className="size-4" />}
        iconPosition="left"
        variant="outline"
        disabled={disabled || !value}
        onClick={onRotate}
        targetClassName="w-fit max-w-none flex-none"
        additional={
          <p className="text-sm text-muted-foreground">
            After rotation, copy the new Docker command or public key and restart every regular Agent container. Edge
            Agents are not affected by this key.
          </p>
        }
      />
    </div>
  </div>
);

const CopyableInput = ({ value, placeholder }: { value: string; placeholder?: string }) => {
  const [copied, copy] = useCopyToClipboard(3000);
  const isCopied = copied === value;

  return (
    <div className="relative max-w-lg">
      <FieldInput
        value={value}
        onChange={() => undefined}
        readOnly
        placeholder={placeholder}
        className="pr-10 font-mono text-xs"
      />
      <Button
        type="button"
        size="icon-xs"
        variant="outline"
        className="absolute right-1 top-1/2 -translate-y-1/2"
        onClick={() => value && copy(value)}
        disabled={!value}>
        {isCopied ? <CheckCheck className="size-3 text-status-success" /> : <Clipboard className="size-3" />}
        <span className="sr-only">Copy value</span>
      </Button>
    </div>
  );
};

const SetupCommandEditor = ({ value, filename, onCopy }: { value: string; filename: string; onCopy?: () => void }) => {
  const [copied, copy] = useCopyToClipboard(3000);
  const isCopied = copied === value;

  return (
    <div className="relative max-w-full">
      <Button
        type="button"
        size="icon-xs"
        variant="outline"
        className="absolute right-5 top-4 z-10 bg-background/80"
        onClick={() => {
          if (!value) return;
          // Persist the ID through FormShell before copying even an otherwise empty draft.
          onCopy?.();
          void copy(value);
        }}
        disabled={!value}>
        {isCopied ? <CheckCheck className="size-3 text-status-success" /> : <Clipboard className="size-3" />}
        <span className="sr-only">Copy docker command</span>
      </Button>
      <MonacoEditor
        value={value}
        language="shell"
        filename={filename}
        readOnly
        minHeight={180}
        className={formEditorClass}
        fontSize={12}
      />
    </div>
  );
};

const platformTypeOptions = Object.entries(platformTypeInfo).map(([value, info]) => ({
  value: value as PlatformType,
  ...info,
}));

const PlatformTypeSelector = ({
  value,
  onChange,
  disabled,
}: {
  value: PlatformType;
  onChange: (value: PlatformType) => void;
  disabled?: boolean;
}) => {
  return <FieldSegmentedControl value={value} onChange={onChange} options={platformTypeOptions} disabled={disabled} />;
};

const ConnectorTypeSelector = ({
  value,
  onChange,
  disabled,
  localDisabled,
}: {
  value: PlatformConnectorType;
  onChange: (value: PlatformConnectorType) => void;
  disabled?: boolean;
  localDisabled?: boolean;
}) => {
  const options = Object.entries(connectorInfo).map(([key, info]) => {
    const unavailable = localDisabled && key === PlatformConnectorType.Local;
    return {
      ...info,
      value: key as PlatformConnectorType,
      disabled: unavailable,
      description: unavailable ? 'A Local platform is already configured.' : info.description,
    };
  });

  return (
    <FieldSegmentedControl
      value={value}
      onChange={(next) => {
        if (localDisabled && next === PlatformConnectorType.Local) return;
        onChange(next);
      }}
      options={options}
      disabled={disabled}
    />
  );
};
