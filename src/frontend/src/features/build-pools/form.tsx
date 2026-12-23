import { ResourceReadError } from '@/components/custom/resource-read-error';
import { DirectAgentPolicy } from '@/components/custom/direct-agent-policy';
import { Activity, CheckCheck, Clipboard, Cloud, Server, ServerCog, Terminal, Timer } from 'lucide-react';
import { activitiesTab, configTab, resourceActions, resourceTags } from '@/components/custom/resource-form-parts';
import { resourceDetails } from '@/components/custom/resource-details';
import {
  BuildAgentPoolInput,
  BuildAgentPoolConnectionMode,
  BuildAgentPoolProvider,
  BuildAgentPoolProviderSpec,
  BuildAgentPoolValidationStatus,
  AuthorizedPool,
  CpuArchitecture,
  EdgeEnrollmentView,
  EdgeStatusView,
  ResourceControlState,
  UpdateBuildAgentPoolInput,
} from '@/api/generated/api.types';
import { EdgeEnrollment } from '@/components/custom/edge-enrollment';
import { EdgeCoreAddress } from '@/components/custom/edge-core-address';
import { ResourceResponse } from '@/api/types';
import {
  formEditorClass,
  FieldSegmentedControl,
  FieldNumber,
  FieldInput,
  FieldSelect,
  FieldSwitch,
  FormShell,
  defineField,
  defineGroupField,
  defineRowField,
  defineSection,
} from '@/components/custom/form-builder';
import { StateIndicator } from '@/components/custom/state-indicator';
import { Button } from '@/components/ui/button';
import { useCopyToClipboard } from '@/hooks/useCopyToClipboard';
import { useRealtimeGroup } from '@/hooks/useRealtimeGroup';
import { Constants } from '@/lib/constants';
import { useMutate, useRead, useSaveResource } from '@/lib/hooks';
import { MonacoEditor } from '@/lib/monaco';
import { RequiredFormComponents, RequiredFormFields } from '@/pages/types';
import { useQueryClient } from '@tanstack/react-query';
import { RealtimeConnection } from '@/lib/realtime-connection';
import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { useParams } from 'react-router';
import { BuildPoolInfoActions, invalidateBuildPoolQueries } from './actions';

type BuildPoolInput = BuildAgentPoolInput | UpdateBuildAgentPoolInput;
type BuildPoolFormResource = AuthorizedPool & RequiredFormFields;
type AwsEc2ProviderSpec = Extract<BuildAgentPoolProviderSpec, { $type: 'AwsEc2' }>;
type SelfManagedVmProviderSpec = Extract<BuildAgentPoolProviderSpec, { $type: 'SelfManagedVm' }>;
type BuildPoolProviderSpec = BuildAgentPoolProviderSpec;

const defaultAwsSpec: AwsEc2ProviderSpec = {
  $type: 'AwsEc2',
  region: '',
  instanceType: 'c5.2xlarge',
  architecture: CpuArchitecture.Amd64,
  amiId: '',
  rootVolumeSizeGb: 50,
  subnetId: '',
  securityGroupIds: [],
  instanceProfileName: null,
  assignPublicIp: false,
  awsCredentialSecretId: null,
  assumeRoleArn: null,
  keyPairName: null,
  tags: null,
};

const defaultSelfManagedVmSpec: SelfManagedVmProviderSpec = {
  $type: 'SelfManagedVm',
  endpoint: '',
  architecture: CpuArchitecture.Amd64,
  registrationSecretId: null,
  labels: [],
  connectionMode: BuildAgentPoolConnectionMode.InboundAgent,
};

const defaultBuildPool: BuildAgentPoolInput = {
  name: '',
  description: null,
  enabled: true,
  providerSpec: defaultSelfManagedVmSpec,
  maxActiveBuilders: 1,
  queueTimeoutSeconds: 3600,
  provisioningTimeoutSeconds: 600,
  registrationTimeoutSeconds: 300,
  heartbeatTimeoutSeconds: 90,
  cleanupTimeoutSeconds: 600,
  maximumInstanceLifetimeSeconds: 7200,
  failureRetentionMinutes: 0,
  tagIds: [],
};

export const BuildPoolFormComponents: RequiredFormComponents<BuildPoolFormResource> = {
  AddForm: {
    Header: {
      title: 'Build Pool',
    },
    Content: () => <BuildPoolForm mode="add" />,
  },
  EditForm: {
    Header: {
      Indicator: ({ resource }) => <BuildPoolHeaderIndicator pool={resource as AuthorizedPool} />,
      PrimaryAction: BuildPoolInfoActions.test,
      ActionButtons: resourceActions(BuildPoolInfoActions, ['edit']),
      Tags: resourceTags('BuildAgentPool'),
    },
    Tabs: [configTab(BuildPoolForm), activitiesTab('BuildAgentPool')],
    useData(id: string) {
      const queryClient = useQueryClient();
      const { data, isLoading, error, refetch, isFetching } = useRead('getBuildAgentPool', { id });
      const [pool, setPool] = useState<BuildPoolFormResource | undefined>(
        data?.data as BuildPoolFormResource | undefined,
      );
      const lastDataRef = useRef<AuthorizedPool | undefined>(data?.data);

      useEffect(() => {
        if (data?.data && data.data !== lastDataRef.current) {
          lastDataRef.current = data.data;
          setPool(data.data as BuildPoolFormResource);
        }
      }, [data?.data]);

      const handleBuildAgentPoolInfoUpdated = useCallback(
        (nextPool: AuthorizedPool) => {
          if (nextPool.id !== id) return;

          setPool(nextPool as BuildPoolFormResource);
          const queryKey = ['getBuildAgentPoolEdgeStatus', { id }];
          const current = queryClient.getQueryData<ResourceResponse<'getBuildAgentPoolEdgeStatus'>>(queryKey);
          // Health snapshots also arrive on this topic. Fetch Edge metadata only
          // when its connection changes, not on every pool health update.
          if (nextPool.connectionStatus && current?.data.connectionStatus !== nextPool.connectionStatus) {
            void queryClient.invalidateQueries({ queryKey });
          }
        },
        [id, queryClient],
      );

      const setupEventListeners = useCallback(
        (hubConnection: RealtimeConnection) => {
          hubConnection.on('BuildAgentPoolInfoUpdated', handleBuildAgentPoolInfoUpdated);
        },
        [handleBuildAgentPoolInfoUpdated],
      );

      const removeEventListeners = useCallback(
        (hubConnection: RealtimeConnection) => {
          hubConnection.off('BuildAgentPoolInfoUpdated', handleBuildAgentPoolInfoUpdated);
        },
        [handleBuildAgentPoolInfoUpdated],
      );

      useRealtimeGroup({
        groupName: `build-agent-pool:${id}`,
        setupEventListeners,
        removeEventListeners,
      });

      return { error, refetch, isFetching, item: pool, isLoading };
    },
  },
};

function BuildPoolForm({
  mode,
  resource,
  disabled,
}: {
  mode: 'add' | 'edit';
  resource?: AuthorizedPool;
  disabled?: boolean;
}) {
  const id = useParams().id;
  const queryClient = useQueryClient();
  const [update, setUpdate] = useState<Partial<BuildPoolInput>>({});
  const [enrollment, setEnrollment] = useState<EdgeEnrollmentView | undefined>();
  const createPool = useMutate('createBuildAgentPool');
  const updatePool = useMutate('updateBuildAgentPool');
  const createEdgeEnrollment = useMutate('createBuildAgentPoolEdgeEnrollment');

  const { save, isPending } = useSaveResource<BuildPoolInput, any>({
    mode,
    basePath: 'build-pools',
    entityName: 'Build Pool',
    onCreate: (payload) => createPool.mutateAsync({ data: normalizePoolPayload(payload, mode) as BuildAgentPoolInput }),
    onUpdate: (payload) =>
      updatePool.mutateAsync({ id: id!, data: normalizePoolPayload(payload, mode) as UpdateBuildAgentPoolInput }),
    onRefresh: () => {
      localStorage.removeItem(`BuildAgentPool:${id ?? 'new'}`);
      invalidateBuildPoolQueries(queryClient, id);
    },
    extractName: (payload, response) =>
      response?.data?.name ?? ('name' in payload ? payload.name : undefined) ?? resource?.name ?? 'Build Pool',
  });

  const original = useMemo<BuildPoolInput>(() => {
    if (!resource) return defaultBuildPool;

    return {
      description: resource.description,
      enabled: resource.enabled,
      providerSpec: resource.providerSpec,
      maxActiveBuilders: resource.maxActiveBuilders,
      queueTimeoutSeconds: resource.queueTimeoutSeconds,
      provisioningTimeoutSeconds: resource.provisioningTimeoutSeconds,
      registrationTimeoutSeconds: resource.registrationTimeoutSeconds,
      heartbeatTimeoutSeconds: resource.heartbeatTimeoutSeconds,
      cleanupTimeoutSeconds: resource.cleanupTimeoutSeconds,
      maximumInstanceLifetimeSeconds: resource.maximumInstanceLifetimeSeconds,
      failureRetentionMinutes: resource.failureRetentionMinutes,
    };
  }, [resource]);

  const providerSpec = useMemo(
    () => normalizeProviderSpec(update.providerSpec ?? original.providerSpec),
    [original.providerSpec, update.providerSpec],
  );
  const provider = getProvider(providerSpec);
  const awsSpec = useMemo(() => normalizeAwsSpec(providerSpec), [providerSpec]);
  const vmSpec = useMemo(() => normalizeSelfManagedVmSpec(providerSpec), [providerSpec]);
  const isEdgePool =
    provider === BuildAgentPoolProvider.SelfManagedVm &&
    vmSpec.connectionMode === BuildAgentPoolConnectionMode.EdgeAgent;
  const edgeStatusQuery = useRead(
    'getBuildAgentPoolEdgeStatus',
    { id: id ?? '' },
    {
      enabled: mode === 'edit' && Boolean(id) && isEdgePool,
    },
  );
  const isEdgeStatusLoading = edgeStatusQuery.isFetching;
  const edgeStatus =
    edgeStatusQuery.isSuccess && edgeStatusQuery.fetchStatus === 'idle' ? edgeStatusQuery.data.data : undefined;
  const {
    data: setupData,
    error: setupError,
    isFetching: checkingSetup,
    refetch: retrySetup,
    isFetchedAfterMount,
  } = useRead(
    'getBuildAgentPoolAgentSetup',
    { id: resource?.id ?? '' },
    {
      refetchOnMount: 'always',
      enabled:
        mode === 'edit' &&
        Boolean(resource?.id) &&
        provider === BuildAgentPoolProvider.SelfManagedVm &&
        !isEdgePool &&
        !disabled,
    },
  );
  const directSetup = isFetchedAfterMount && !setupError && !disabled ? setupData : undefined;
  const regenerateEnrollment = useCallback(async () => {
    if (!id) return;
    const result = await createEdgeEnrollment.mutateAsync({ id });
    setEnrollment(result.data);
    await queryClient.invalidateQueries({ queryKey: ['getBuildAgentPoolEdgeStatus'] });
  }, [createEdgeEnrollment, id, queryClient]);
  const setProviderSpec = useCallback(
    (spec: BuildPoolProviderSpec) => setUpdate((prev) => ({ ...prev, providerSpec: spec })),
    [],
  );
  const setAwsSpec = useCallback(
    (patch: Partial<AwsEc2ProviderSpec>) => setProviderSpec({ ...normalizeAwsSpec(providerSpec), ...patch }),
    [providerSpec, setProviderSpec],
  );
  const setVmSpec = useCallback(
    (patch: Partial<SelfManagedVmProviderSpec>) =>
      setProviderSpec({ ...normalizeSelfManagedVmSpec(providerSpec), ...patch }),
    [providerSpec, setProviderSpec],
  );

  const schema = useMemo(
    () => ({
      General: defineSection<BuildPoolInput>({
        title: '',
        items: [
          ...(mode === 'add'
            ? [
                resourceDetails({
                  nameHint: 'Internal name used when selecting this pool from a build project.',
                  namePlaceholder: 'build-pool',
                  descriptionHint: 'Optional notes about where these builders run.',
                  tagsHint: 'Optional tags for filtering and access policies.',
                  validateName: (v) =>
                    !new RegExp(Constants.validNameIdentifier).test(v ?? '') ? 'Invalid name format' : null,
                }),
              ]
            : []),
          defineGroupField<BuildPoolInput>({
            id: 'state',
            navigation: { icon: Activity },
            label: 'State',
            items: [
              defineField({
                key: 'enabled',
                label: 'Enabled',
                inlineDescription: true,
                description: 'Disabled pools cannot be selected for new build runs.',
                render: (value, set) => (
                  <FieldSwitch
                    id="build-pool-enabled"
                    checked={value !== false}
                    onChange={(enabled) => set({ enabled })}
                  />
                ),
              }),
            ],
          }),
        ],
      }),
      Provider: defineSection<BuildPoolInput>({
        title: 'Provider',
        items: [
          defineGroupField<BuildPoolInput>({
            id: 'provider',
            navigation: { icon: Server },
            label: 'Provider',
            items: [
              defineField({
                id: 'provider-type',
                key: 'providerSpec',
                dirtyKey: 'providerSpec.provider',
                label: 'Type',
                disabled: provider === BuildAgentPoolProvider.AwsEc2,
                required: true,
                description: 'Self-managed VM pools use pre-provisioned hosts. AWS EC2 provisioning is not supported.',
                render: () => (
                  <FieldSelect
                    value={provider}
                    disabled={disabled || provider === BuildAgentPoolProvider.AwsEc2}
                    onChange={(nextProvider) =>
                      setProviderSpec(
                        nextProvider === BuildAgentPoolProvider.SelfManagedVm
                          ? { ...defaultSelfManagedVmSpec }
                          : { ...defaultAwsSpec },
                      )
                    }
                    options={[
                      ...(provider === BuildAgentPoolProvider.AwsEc2
                        ? [{ value: BuildAgentPoolProvider.AwsEc2, label: 'AWS EC2 (unsupported)' }]
                        : []),
                      { value: BuildAgentPoolProvider.SelfManagedVm, label: 'Self-managed VM / Static VM' },
                    ]}
                  />
                ),
              }),
            ],
          }),
          provider === BuildAgentPoolProvider.SelfManagedVm
            ? selfManagedVmFields(
                vmSpec,
                setVmSpec,
                mode,
                resource?.id,
                enrollment,
                edgeStatus,
                isEdgeStatusLoading,
                createEdgeEnrollment.isPending,
                regenerateEnrollment,
                disabled,
              )
            : awsEc2Fields(awsSpec, setAwsSpec, true),
          ...(provider === BuildAgentPoolProvider.SelfManagedVm && !isEdgePool
            ? [
                defineGroupField<BuildPoolInput>({
                  id: 'direct-agent-setup',
                  navigation: { icon: Terminal },
                  label: 'Agent Setup',
                  description:
                    mode === 'add'
                      ? 'Save this pool, then open its configuration to copy the Agent install command.'
                      : 'Run this command on the builder. Its unique Agent ID is already configured. Adjust the published port and TLS paths for this host.',
                  items:
                    mode === 'edit' && resource?.id && !disabled
                      ? [
                          defineField({
                            id: 'direct-agent-command',
                            key: 'providerSpec',
                            label: 'Docker Command',
                            render: () =>
                              setupError ? (
                                <ResourceReadError error={setupError} refetch={retrySetup} isFetching={checkingSetup} />
                              ) : directSetup?.data ? (
                                <>
                                  {directSetup.data.direct && (
                                    <DirectAgentPolicy
                                      key={`${directSetup.data.agentId}-${directSetup.data.direct.revision}`}
                                      agentId={directSetup.data.agentId}
                                      status={directSetup.data.direct}
                                      refreshing={checkingSetup}
                                      disabled={disabled}
                                      buildPool
                                    />
                                  )}
                                  {directSetup.data?.direct?.policy !== 'Revoked' && (
                                    <SetupCommandEditor
                                      value={directSetup.data.dockerRunCommand}
                                      filename="citadel-build-agent.sh"
                                    />
                                  )}
                                </>
                              ) : (
                                <p role="status">Loading Agent setup…</p>
                              ),
                          }),
                        ]
                      : [],
                }),
              ]
            : []),
        ],
      }),
      Limits: defineSection<BuildPoolInput>({
        title: 'Limits',
        items: [
          defineGroupField<BuildPoolInput>({
            id: 'timeouts',
            navigation: { icon: Timer },
            label: 'Capacity and Timeouts',
            items: [
              defineNumberField(
                'maxActiveBuilders',
                'Maximum concurrent builds',
                'Maximum builds this pool can run at the same time.',
              ),
              defineNumberField('queueTimeoutSeconds', 'Queue timeout', 'Maximum time a run can wait for a builder.'),
              defineNumberField(
                'maximumInstanceLifetimeSeconds',
                'Max lifetime',
                'Hard lifetime cap for temporary builders.',
              ),
              defineNumberField(
                'provisioningTimeoutSeconds',
                'Provisioning timeout',
                'Time allowed for builder provisioning.',
              ),
              defineNumberField(
                'registrationTimeoutSeconds',
                'Registration timeout',
                'Time allowed for the builder to connect back.',
              ),
              defineNumberField(
                'heartbeatTimeoutSeconds',
                'Heartbeat timeout',
                'Time without heartbeat before a builder is stale.',
              ),
              defineNumberField('cleanupTimeoutSeconds', 'Cleanup timeout', 'Time allowed for builder cleanup.'),
              defineNumberField(
                'failureRetentionMinutes',
                'Failure retention',
                'How long failed builders may be retained for inspection.',
              ),
            ],
          }),
        ],
      }),
    }),
    [
      awsSpec,
      directSetup,
      checkingSetup,
      setupError,
      retrySetup,
      isEdgePool,
      createEdgeEnrollment.isPending,
      disabled,
      edgeStatus,
      enrollment,
      isEdgeStatusLoading,
      mode,
      provider,
      regenerateEnrollment,
      resource?.id,
      setAwsSpec,
      setProviderSpec,
      setVmSpec,
      vmSpec,
    ],
  );

  return (
    <FormShell<BuildPoolInput>
      title=""
      schema={schema}
      original={original}
      update={update}
      setUpdate={setUpdate}
      onSave={save}
      disabled={disabled}
      pending={isPending}
      mode={mode}
      draftKey={`BuildAgentPool:${id ?? 'new'}`}
      draftVersion={resource?.rowVersion ?? 'new'}
    />
  );
}

function BuildPoolHeaderIndicator({ pool }: { pool: AuthorizedPool }) {
  const title = [validationLabel(pool.lastValidationStatus), pool.lastValidationMessage].filter(Boolean).join(' - ');

  return (
    <span className="inline-flex items-center" title={title}>
      <StateIndicator
        variant="badge"
        value={pool.lastValidationStatus}
        kind="buildAgentPoolValidation"
        isProcessing={pool.controlState === ResourceControlState.Processing}
      />
    </span>
  );
}

function validationLabel(status: BuildAgentPoolValidationStatus) {
  switch (status) {
    case BuildAgentPoolValidationStatus.NotTested:
      return 'Not tested';
    case BuildAgentPoolValidationStatus.Ready:
      return 'Ready';
    case BuildAgentPoolValidationStatus.Invalid:
      return 'Invalid';
    case BuildAgentPoolValidationStatus.Degraded:
      return 'Degraded';
    default:
      return String(status);
  }
}

function awsEc2Fields(
  awsSpec: AwsEc2ProviderSpec,
  setAwsSpec: (patch: Partial<AwsEc2ProviderSpec>) => void,
  disabled?: boolean,
) {
  return defineGroupField<BuildPoolInput>({
    id: 'aws',
    navigation: { icon: Cloud },
    label: 'AWS EC2 Settings',
    description: 'AWS EC2 provisioning is not supported. Saved settings are shown read-only and are preserved.',
    items: [
      defineField({
        id: 'aws-region',
        key: 'providerSpec',
        dirtyKey: 'providerSpec.region',
        label: 'Region',
        required: true,
        inlineDescription: true,
        description: 'AWS region where builder instances are launched.',
        render: () => (
          <FieldInput value={awsSpec.region} disabled={disabled} onChange={(region) => setAwsSpec({ region })} />
        ),
      }),
      defineField({
        id: 'aws-instance-type',
        key: 'providerSpec',
        dirtyKey: 'providerSpec.instanceType',
        label: 'Instance type',
        required: true,
        inlineDescription: true,
        description: 'EC2 instance shape used for each builder.',
        render: () => (
          <FieldInput
            value={awsSpec.instanceType}
            disabled={disabled}
            onChange={(instanceType) => setAwsSpec({ instanceType })}
            placeholder="c5.2xlarge"
          />
        ),
      }),
      defineField({
        id: 'aws-architecture',
        key: 'providerSpec',
        dirtyKey: 'providerSpec.architecture',
        label: 'Architecture',
        required: true,
        inlineDescription: true,
        description: 'CPU architecture expected by the builder AMI.',
        render: () => (
          <FieldSegmentedControl
            value={awsSpec.architecture}
            disabled={disabled}
            onChange={(architecture) => setAwsSpec({ architecture: architecture as CpuArchitecture })}
            options={architectureOptions}
          />
        ),
      }),
      defineField({
        id: 'aws-ami-id',
        key: 'providerSpec',
        dirtyKey: 'providerSpec.amiId',
        label: 'AMI ID',
        required: true,
        inlineDescription: true,
        description: 'AMI that boots the Citadel builder runtime.',
        render: () => (
          <FieldInput value={awsSpec.amiId} disabled={disabled} onChange={(amiId) => setAwsSpec({ amiId })} />
        ),
      }),
      defineField({
        id: 'aws-root-volume-size-gb',
        key: 'providerSpec',
        dirtyKey: 'providerSpec.rootVolumeSizeGb',
        label: 'Root volume size',
        required: true,
        description: 'Ephemeral disk size used for checkout, Docker cache, and image layers.',
        render: () => (
          <FieldNumber
            unit="GB"
            value={awsSpec.rootVolumeSizeGb}
            disabled={disabled}
            onChange={(rootVolumeSizeGb) => setAwsSpec({ rootVolumeSizeGb })}
          />
        ),
      }),
      defineField({
        id: 'aws-subnet-id',
        key: 'providerSpec',
        dirtyKey: 'providerSpec.subnetId',
        label: 'Subnet ID',
        required: true,
        inlineDescription: true,
        description: 'Subnet where builders are launched.',
        render: () => (
          <FieldInput value={awsSpec.subnetId} disabled={disabled} onChange={(subnetId) => setAwsSpec({ subnetId })} />
        ),
      }),
      defineField({
        id: 'aws-security-group-ids',
        key: 'providerSpec',
        dirtyKey: 'providerSpec.securityGroupIds',
        label: 'Security group IDs',
        required: true,
        description: 'Comma-separated security group IDs attached to builder instances.',
        render: () => (
          <FieldInput
            value={(awsSpec.securityGroupIds ?? []).join(', ')}
            disabled={disabled}
            onChange={(value) => setAwsSpec({ securityGroupIds: splitCsv(value) })}
            placeholder="sg-123, sg-456"
          />
        ),
      }),
      defineField({
        id: 'aws-instance-profile',
        key: 'providerSpec',
        dirtyKey: 'providerSpec.instanceProfileName',
        label: 'Instance profile',
        inlineDescription: true,
        description: 'Optional IAM instance profile attached to builders.',
        render: () => (
          <FieldInput
            value={awsSpec.instanceProfileName ?? ''}
            disabled={disabled}
            onChange={(instanceProfileName) => setAwsSpec({ instanceProfileName: instanceProfileName || null })}
          />
        ),
      }),
      defineField({
        id: 'aws-assume-role-arn',
        key: 'providerSpec',
        dirtyKey: 'providerSpec.assumeRoleArn',
        label: 'Assume role ARN',
        inlineDescription: true,
        description: 'Optional AWS role Citadel assumes before provisioning builders.',
        render: () => (
          <FieldInput
            value={awsSpec.assumeRoleArn ?? ''}
            disabled={disabled}
            onChange={(assumeRoleArn) => setAwsSpec({ assumeRoleArn: assumeRoleArn || null })}
          />
        ),
      }),
      defineField({
        id: 'aws-assign-public-ip',
        key: 'providerSpec',
        dirtyKey: 'providerSpec.assignPublicIp',
        label: 'Assign public IP',
        description: 'Attach a public IP when the subnet does not provide outbound NAT.',
        render: () => (
          <FieldSwitch
            id="build-pool-public-ip"
            checked={awsSpec.assignPublicIp ?? false}
            onChange={(assignPublicIp) => setAwsSpec({ assignPublicIp })}
          />
        ),
      }),
      defineField({
        id: 'aws-key-pair',
        key: 'providerSpec',
        dirtyKey: 'providerSpec.keyPairName',
        label: 'Key pair',
        inlineDescription: true,
        description: 'Optional EC2 key pair for emergency access.',
        render: () => (
          <FieldInput
            value={awsSpec.keyPairName ?? ''}
            disabled={disabled}
            onChange={(keyPairName) => setAwsSpec({ keyPairName: keyPairName || null })}
          />
        ),
      }),
    ],
  });
}

function selfManagedVmFields(
  vmSpec: SelfManagedVmProviderSpec,
  setVmSpec: (patch: Partial<SelfManagedVmProviderSpec>) => void,
  mode: 'add' | 'edit',
  poolId?: string,
  enrollment?: EdgeEnrollmentView,
  edgeStatus?: EdgeStatusView,
  isEdgeStatusLoading?: boolean,
  isEnrollmentPending?: boolean,
  onRegenerateEnrollment?: () => void,
  disabled?: boolean,
) {
  const connectionMode = vmSpec.connectionMode ?? BuildAgentPoolConnectionMode.InboundAgent;
  const isEdge = connectionMode === BuildAgentPoolConnectionMode.EdgeAgent;

  return defineGroupField<BuildPoolInput>({
    id: 'self-managed-vm',
    navigation: { icon: ServerCog },
    label: 'Self-managed VM Settings',
    items: [
      defineField({
        id: 'self-managed-connection-mode',
        key: 'providerSpec',
        dirtyKey: 'providerSpec.connectionMode',
        label: 'Connection mode',
        required: true,
        description:
          'Inbound Agent requires Core to reach the builder. Edge Agent uses the outbound Edge Agent channel.',
        render: () => (
          <FieldSegmentedControl
            value={connectionMode}
            disabled={disabled}
            onChange={(next) =>
              setVmSpec({
                connectionMode: next as BuildAgentPoolConnectionMode,
                endpoint: next === BuildAgentPoolConnectionMode.EdgeAgent ? null : (vmSpec.endpoint ?? ''),
              })
            }
            options={[
              { value: BuildAgentPoolConnectionMode.InboundAgent, label: 'Inbound Agent endpoint' },
              { value: BuildAgentPoolConnectionMode.EdgeAgent, label: 'Edge Agent' },
            ]}
          />
        ),
      }),
      defineField({
        id: 'self-managed-architecture',
        key: 'providerSpec',
        dirtyKey: 'providerSpec.architecture',
        label: 'Architecture',
        required: true,
        inlineDescription: true,
        description: 'CPU architecture supported by the self-managed builders.',
        render: () => (
          <FieldSegmentedControl
            value={vmSpec.architecture}
            disabled={disabled}
            onChange={(architecture) => setVmSpec({ architecture: architecture as CpuArchitecture })}
            options={architectureOptions}
          />
        ),
      }),
      ...(isEdge
        ? [
            defineField<BuildPoolInput>({
              id: 'self-managed-edge-enrollment',
              key: 'providerSpec',
              dirtyKey: 'providerSpec.__edgeEnrollment',
              label: 'Edge Agent enrollment',
              description:
                mode === 'add'
                  ? 'Save the build pool first, then generate the Edge Agent command from this pool.'
                  : 'This pool uses its own outbound Edge Agent connection. Manage enrollment from the saved pool.',
              render: () => (
                <EdgeBuildPoolEnrollmentPanel
                  poolId={poolId}
                  enrollment={enrollment}
                  edgeStatus={edgeStatus}
                  isEdgeStatusLoading={isEdgeStatusLoading}
                  isPending={isEnrollmentPending}
                  onRegenerate={onRegenerateEnrollment}
                  disabled={disabled}
                  mode={mode}
                />
              ),
            }),
          ]
        : [
            defineField<BuildPoolInput>({
              id: 'self-managed-endpoint',
              key: 'providerSpec',
              dirtyKey: 'providerSpec.endpoint',
              label: 'Endpoint',
              required: true,
              inlineDescription: true,
              description: 'Stable URL used by Citadel Core to reach the inbound build agent.',
              render: () => (
                <FieldInput
                  value={vmSpec.endpoint ?? ''}
                  disabled={disabled}
                  onChange={(endpoint) => setVmSpec({ endpoint })}
                  placeholder="https://builder-01.example.com:9000"
                />
              ),
            }),
          ]),

      defineRowField<BuildPoolInput>({
        id: 'self-managed-vm-optional',
        fields: [
          defineField({
            id: 'self-managed-registration-secret-id',
            key: 'providerSpec',
            dirtyKey: 'providerSpec.registrationSecretId',
            label: 'Registration secret ID',
            description: 'Optional Citadel secret ID used by future builder registration flows.',
            render: () => (
              <FieldInput
                value={vmSpec.registrationSecretId ?? ''}
                disabled={disabled}
                onChange={(registrationSecretId) => setVmSpec({ registrationSecretId: registrationSecretId || null })}
                placeholder="00000000-0000-0000-0000-000000000000"
              />
            ),
          }),
          defineField({
            id: 'self-managed-labels',
            key: 'providerSpec',
            dirtyKey: 'providerSpec.labels',
            label: 'Labels',
            description: 'Comma-separated labels used to describe builder capabilities.',
            render: () => (
              <FieldInput
                value={(vmSpec.labels ?? []).join(', ')}
                disabled={disabled}
                onChange={(value) => setVmSpec({ labels: splitCsv(value) })}
                placeholder="linux, docker, amd64"
              />
            ),
          }),
        ],
      }),
    ],
  });
}

function defineNumberField(key: keyof BuildAgentPoolInput, label: string, description: string) {
  return defineField<BuildPoolInput, any>({
    key: key as any,
    label,
    description,
    required: true,
    validate: (value) =>
      key === 'maxActiveBuilders' && (!Number.isInteger(value) || value < 1 || value > 100)
        ? 'Use a whole number between 1 and 100.'
        : null,
    render: (value, set) => {
      const onChange = (next: number | undefined) => set({ [key]: next });
      return key === 'maxActiveBuilders' ? (
        <FieldNumber stepper min={1} max={100} value={value} onChange={onChange} />
      ) : (
        <FieldNumber unit={key === 'failureRetentionMinutes' ? 'min' : 's'} value={value} onChange={onChange} />
      );
    },
  });
}

function EdgeBuildPoolEnrollmentPanel({
  poolId,
  enrollment,
  edgeStatus,
  isEdgeStatusLoading,
  isPending,
  onRegenerate,
  disabled,
  mode,
}: {
  poolId?: string;
  enrollment?: EdgeEnrollmentView;
  edgeStatus?: EdgeStatusView;
  isEdgeStatusLoading?: boolean;
  isPending?: boolean;
  onRegenerate?: () => void;
  disabled?: boolean;
  mode: 'add' | 'edit';
}) {
  const dockerCommand = enrollment?.instructions.dockerRunCommand ?? '';
  const isSaved = mode === 'edit' && Boolean(poolId);
  if (!isSaved) {
    return (
      <div className="rounded-md border border-dashed border-border bg-muted/20 p-4 text-sm text-muted-foreground">
        Save this build pool to generate its Edge Agent enrollment command.
      </div>
    );
  }

  return (
    <div className="flex flex-col gap-4">
      <EdgeEnrollment
        target="build pool"
        edgeStatus={edgeStatus}
        enrollment={enrollment}
        isEdgeStatusLoading={isEdgeStatusLoading}
        isPending={isPending}
        disabled={disabled}
        onRegenerate={onRegenerate}
      />
      {enrollment && edgeStatus?.connectionStatus === 'PendingEnrollment' && (
        <EdgeCoreAddress coreUrl={enrollment.instructions.coreUrl} dockerCommand={dockerCommand}>
          {(command) => <SetupCommandEditor value={command} filename="citadel-edge-build-agent.sh" />}
        </EdgeCoreAddress>
      )}
    </div>
  );
}

function SetupCommandEditor({ value, filename }: { value: string; filename: string }) {
  const [copied, copy] = useCopyToClipboard(3000);
  const isCopied = copied === value;

  return (
    <div className="relative max-w-full">
      <Button
        type="button"
        size="icon-xs"
        variant="outline"
        className="absolute right-5 top-4 z-10 bg-background/80"
        onClick={() => value && copy(value)}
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
}

function normalizePoolPayload(payload: BuildPoolInput, mode: 'add' | 'edit') {
  const normalized = {
    ...payload,
    description: payload.description ?? null,
    providerSpec: normalizeProviderSpec(payload.providerSpec),
    maxActiveBuilders: Number(payload.maxActiveBuilders ?? 1),
    queueTimeoutSeconds: Number(payload.queueTimeoutSeconds ?? 3600),
    provisioningTimeoutSeconds: Number(payload.provisioningTimeoutSeconds ?? 600),
    registrationTimeoutSeconds: Number(payload.registrationTimeoutSeconds ?? 300),
    heartbeatTimeoutSeconds: Number(payload.heartbeatTimeoutSeconds ?? 90),
    cleanupTimeoutSeconds: Number(payload.cleanupTimeoutSeconds ?? 600),
    maximumInstanceLifetimeSeconds: Number(payload.maximumInstanceLifetimeSeconds ?? 7200),
    failureRetentionMinutes: Number(payload.failureRetentionMinutes ?? 0),
  };

  if (mode === 'edit') {
    // API views expand sparse AWS records with defaults. Leave the stored JSON
    // untouched when saving these read-only settings.
    if (getProvider(payload.providerSpec) === BuildAgentPoolProvider.AwsEc2) {
      delete (normalized as Partial<BuildAgentPoolInput>).providerSpec;
    }
    delete (normalized as Partial<BuildAgentPoolInput>).name;
    delete (normalized as Partial<BuildAgentPoolInput>).tagIds;
  }

  return normalized;
}

function normalizeProviderSpec(value: unknown): BuildPoolProviderSpec {
  const provider = getProvider(value);
  return provider === BuildAgentPoolProvider.SelfManagedVm
    ? normalizeSelfManagedVmSpec(value)
    : normalizeAwsSpec(value);
}

function normalizeAwsSpec(value: unknown): AwsEc2ProviderSpec {
  const spec = { ...defaultAwsSpec, ...(value as Partial<AwsEc2ProviderSpec>) };
  return {
    ...spec,
    $type: 'AwsEc2',
    rootVolumeSizeGb: Number(spec.rootVolumeSizeGb ?? 50),
    securityGroupIds: Array.isArray(spec.securityGroupIds) ? spec.securityGroupIds : [],
    instanceProfileName: spec.instanceProfileName || null,
    awsCredentialSecretId: spec.awsCredentialSecretId || null,
    assumeRoleArn: spec.assumeRoleArn || null,
    keyPairName: spec.keyPairName || null,
    tags: spec.tags ?? null,
  };
}

function normalizeSelfManagedVmSpec(value: unknown): SelfManagedVmProviderSpec {
  const spec = {
    ...defaultSelfManagedVmSpec,
    ...(value as Partial<SelfManagedVmProviderSpec>),
  };
  return {
    ...spec,
    $type: 'SelfManagedVm',
    endpoint: spec.connectionMode === BuildAgentPoolConnectionMode.EdgeAgent ? null : (spec.endpoint ?? ''),
    registrationSecretId: spec.registrationSecretId || null,
    labels: Array.isArray(spec.labels) ? spec.labels : [],
    connectionMode: spec.connectionMode ?? BuildAgentPoolConnectionMode.InboundAgent,
  };
}

function getProvider(value: unknown): BuildAgentPoolProvider {
  const spec = value as { $type?: string } | null | undefined;
  if (spec?.$type === 'SelfManagedVm') {
    return BuildAgentPoolProvider.SelfManagedVm;
  }
  return BuildAgentPoolProvider.AwsEc2;
}

const architectureOptions = [
  { value: CpuArchitecture.Amd64, label: 'amd64' },
  { value: CpuArchitecture.Arm64, label: 'arm64' },
];

function splitCsv(value: string) {
  return value
    .split(',')
    .map((item) => item.trim())
    .filter(Boolean);
}
