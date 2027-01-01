import { CitadelIcons } from '@/lib/icons';
import { Activity, ClipboardList, Moon, Scan } from 'lucide-react';
import { formatActivityEvent } from '@/lib/utils';
import {
  AlertResourceType,
  AlertResourceScope,
  AlertType,
  AlertSeverity,
  DeploymentView,
  AlertRuleStatus,
  AlertRuleInput,
  PatchAlertRuleInput,
  LookupResourceType,
  LicenseCapability,
} from '@/api/generated/api.types';
import {
  FieldNumber,
  FormShell,
  defineField,
  defineGroupField,
  defineSection,
  FieldInput,
  FieldSlider,
  ItemSelector,
} from '@/components/custom/form-builder';
import { useState, useMemo, useCallback } from 'react';
import { useMutate, useSaveResource } from '@/lib/hooks';
import { useParams } from 'react-router';
import { MultiResourceSelectorField } from '@/components/custom/common';
import { ResourceType } from '@/api/types';
import { QuietHoursField } from '@/components/custom/quiet-hours-field';
import { useQueryClient } from '@tanstack/react-query';
import { useLicenseEntitlements } from '@/features/license/use-license-entitlements';
import { AlertMessage } from '@/components/custom/alert-message';
import { LicensedFeatureDescription } from '@/components/custom/license-feature-indicator';

type AlertRuleFormResource = AlertRuleFormInput & {
  isSystem?: boolean;
};

type AlertRuleFormInput = AlertRuleInput | PatchAlertRuleInput;

const alertTypeOptions = Object.fromEntries(Object.values(AlertType).map((type) => [type, formatActivityEvent(type)]));

export const AlertRuleForm = ({
  mode,
  resource,
  disabled,
}: {
  mode: 'add' | 'edit';
  resource?: AlertRuleFormResource;
  disabled?: boolean;
}) => {
  const id = useParams().id;
  const queryClient = useQueryClient();
  const [update, setUpdate] = useState<Partial<AlertRuleFormInput>>({});
  const { hasCapability } = useLicenseEntitlements();
  const hasAdvancedAlerting = hasCapability(LicenseCapability.AdvancedAlerting);
  const formDisabled = disabled || (mode === 'add' && !hasAdvancedAlerting);
  const advancedFieldsDisabled = disabled || !hasAdvancedAlerting;
  const isSystemRule = resource?.isSystem === true;

  const { mutateAsync: createAlertRule } = useMutate('createAlertRule');
  const { mutateAsync: updateAlertRule } = useMutate('updateAlertRule');

  const { save: handleSave, isPending } = useSaveResource<AlertRuleFormInput, any>({
    mode,
    basePath: 'alert-rules',
    entityName: 'Alert rule',
    onCreate: (payload) => createAlertRule({ data: payload as AlertRuleInput }),
    onUpdate: (payload) => updateAlertRule({ id: id!, data: payload as PatchAlertRuleInput }),
    onRefresh: () => {
      localStorage.removeItem(`AlertRule:${id ?? 'new'}`);
      queryClient.invalidateQueries({ queryKey: ['getAlertRuleConfig', { id }] });
    },
  });

  const original = useMemo(() => (resource ?? {}) as AlertRuleFormInput, [resource]);

  const merged = useMemo(
    () => ({
      ...original,
      ...update,
      limitedTo: update.limitedTo ?? original.limitedTo ?? [],
    }),
    [original, update],
  );
  const showThresholdFields =
    merged.type === AlertType.PlatformCpuHigh ||
    merged.type === AlertType.PlatformRamHigh ||
    merged.type === AlertType.PlatformDiskHigh;

  const noCooldownTypes: AlertType[] = [
    AlertType.UnmanagedContainerCreated,
    AlertType.StackAutoUpdated,
    AlertType.StackAutoDeployFailed,
    AlertType.StackServiceAutoUpdated,
    AlertType.StackServiceAutoDeployFailed,
    AlertType.StackDriftAutoReconciled,
    AlertType.DeploymentAutoUpdated,
    AlertType.DeploymentAutoDeployFailed,
    AlertType.SwarmServiceOperationFailed,
    AlertType.ScriptRunFailed,
    AlertType.BuildRunFailed,
    AlertType.BackupRunFailed,
    AlertType.LicenseEnteredGracePeriod,
    AlertType.LicenseExpired,
    AlertType.CoreUpdateAvailable,
    AlertType.AgentUpdatesAvailable,
  ];
  const showCooldown = !!merged.type && !noCooldownTypes.includes(merged.type);

  const resourceFromAlertType = useCallback((): ResourceType => {
    if (!merged.type) return 'Platform';
    if ([AlertType.CoreUpdateAvailable, AlertType.AgentUpdatesAvailable].includes(merged.type)) return 'Updates';
    if (merged.type.startsWith('Script')) return 'Script';
    if (merged.type.startsWith('Webhook')) return 'Webhook';
    if (merged.type.startsWith('License')) return 'License';
    if (merged.type === AlertType.BuildAgentPoolUnavailable) return 'BuildAgentPool';
    if (merged.type.startsWith('Backup')) return 'BackupPolicy';
    if (merged.type.startsWith('Build')) return 'Build';
    if (merged.type.startsWith('Deployment')) return 'Deployment';
    if (merged.type.startsWith('SwarmService')) return 'SwarmService';
    if (merged.type.startsWith('Workflow')) return 'Stack';
    if (merged.type.includes('Stack')) return 'Stack';
    return 'Platform';
  }, [merged.type]);
  const showScope = !['Webhook', 'License', 'Updates'].includes(resourceFromAlertType());

  const schema = useMemo(
    () => ({
      '': defineSection<AlertRuleFormInput>({
        title: '',
        items: [
          defineGroupField<AlertRuleFormInput>({
            id: 'type',
            navigation: { icon: CitadelIcons.Alert },
            label: 'Alert Type',
            items: [
              defineField({
                key: 'type',
                label: 'Alert Type',
                description:
                  mode === 'edit'
                    ? 'The event that triggers this alert. It is fixed after creation.'
                    : 'The type of event that triggers this alert.',
                required: true,
                disabled: mode === 'edit',
                render: (value, set) => (
                  <ItemSelector
                    collection={alertTypeOptions}
                    value={value}
                    disabled={mode === 'edit'}
                    onChange={(v: AlertType) =>
                      set({
                        type: v,
                        threshold: undefined,
                        requiredMatches: undefined,
                        cooldownSeconds: undefined,
                      })
                    }
                  />
                ),
              }),
              ...(mode === 'add'
                ? [
                    defineField<AlertRuleFormInput, 'name'>({
                      key: 'name',
                      label: 'Name',
                      required: true,

                      validate: (v) => (!v ? 'Name is required' : null),
                      render: (val, set) => (
                        <FieldInput
                          value={val}
                          onChange={(v) => set({ name: v })}
                          placeholder="e.g. CPU > 90% – Platform"
                        />
                      ),
                    }),
                  ]
                : []),
            ],
          }),
          defineField({
            label: 'Status',
            key: 'status',
            navigation: { icon: Activity },

            render: (value, set) => (
              <ItemSelector
                segmented
                collection={AlertRuleStatus}
                value={value}
                disabled={disabled || (!hasAdvancedAlerting && !isSystemRule && value === AlertRuleStatus.Disabled)}
                onChange={(v: AlertRuleStatus) => set({ status: v })}
              />
            ),
          }),
          defineGroupField<AlertRuleFormInput>({
            id: 'details',
            navigation: { icon: ClipboardList },
            label: 'Details',
            items: [
              defineField({
                key: 'severity',
                label: 'Severity',
                disabled: advancedFieldsDisabled,
                inlineDescription: true,
                description: 'How critical this alert is.',
                required: true,
                render: (val, set) => (
                  <ItemSelector
                    segmented
                    collection={AlertSeverity}
                    value={val}
                    disabled={advancedFieldsDisabled}
                    onChange={(v: AlertSeverity) => set({ severity: v })}
                  />
                ),
              }),

              ...(showCooldown
                ? [
                    defineField<AlertRuleFormInput, 'cooldownSeconds'>({
                      key: 'cooldownSeconds',
                      label: 'Cooldown',
                      inlineDescription: true,
                      description: 'Minimum seconds between repeated alerts of this type.',
                      render: (val, set) => (
                        <FieldNumber
                          unit="s"
                          min={0}
                          max={604800}
                          value={val ?? ''}
                          placeholder="e.g. 300"
                          disabled={advancedFieldsDisabled}
                          onChange={(v) => {
                            const n = Number(v);
                            if (v === undefined) set({ cooldownSeconds: v });
                            else set({ cooldownSeconds: Math.max(0, Math.min(604800, n)) });
                          }}
                        />
                      ),
                    }),
                  ]
                : []),
              ...(merged.type === AlertType.BuildAgentPoolUnavailable
                ? [
                    defineField<AlertRuleFormInput, 'threshold'>({
                      key: 'threshold',
                      label: 'Unavailable grace period',
                      description:
                        'Alert after the pool cannot accept builds for this long. Recovery resolves the incident automatically.',
                      render: (val, set) => (
                        <FieldNumber
                          unit="s"
                          value={val ?? 90}
                          disabled={advancedFieldsDisabled}
                          onChange={(v) => set({ threshold: v })}
                        />
                      ),
                    }),
                  ]
                : []),
              ...(showThresholdFields
                ? [
                    defineField<AlertRuleFormInput, 'threshold'>({
                      key: 'threshold',
                      label: 'Threshold',
                      disabled: advancedFieldsDisabled,
                      required: true,
                      inlineDescription: true,
                      description: 'The percentage that must be exceeded to trigger the alert.',
                      validate: (v) => (!v || v.length === 0 ? 'must be greater than 0' : null),
                      render: (val, set) => (
                        <FieldSlider
                          value={typeof val === 'number' ? val : Number(val) || 0}
                          min={0}
                          max={100}
                          step={1}
                          unit="%"
                          disabled={advancedFieldsDisabled}
                          onChange={(v) => set({ threshold: v })}
                        />
                      ),
                    }),
                    defineField<AlertRuleFormInput, 'requiredMatches'>({
                      key: 'requiredMatches',
                      label: 'Required Matches',
                      disabled: advancedFieldsDisabled,
                      required: true,
                      inlineDescription: true,
                      description: 'Number of consecutive matches before the alert fires.',
                      validate: (v) =>
                        Number.isInteger(Number(v)) && Number(v) >= 1 && Number(v) <= 10000
                          ? null
                          : 'Use a whole number between 1 and 10,000.',
                      render: (val, set) => (
                        <FieldNumber
                          stepper
                          value={typeof val === 'number' ? val : Number(val) || ''}
                          min={1}
                          max={10000}
                          step={1}
                          disabled={advancedFieldsDisabled}
                          onChange={(v) => set({ requiredMatches: v })}
                        />
                      ),
                    }),
                  ]
                : []),
            ],
          }),

          ...(showScope
            ? [
                defineGroupField<AlertRuleFormInput>({
                  id: 'scope',
                  navigation: { icon: Scan },
                  label: 'Scope',
                  items: [
                    defineField({
                      label: 'Applies to',
                      key: 'limitedTo',
                      description: `Optionally limit this alert rule to specific ${resourceFromAlertType().toLocaleLowerCase()}s.`,
                      render: (value, set) => (
                        <MultiResourceSelectorField
                          className="max-w-full! min-h-(--control-height)"
                          targetType={LookupResourceType[resourceFromAlertType() as keyof typeof LookupResourceType]}
                          sourceType={LookupResourceType.Alert}
                          sourceResourceId={mode == 'add' ? undefined : id}
                          selected={
                            (value as Array<string | AlertResourceScope> | undefined)?.map((item) =>
                              typeof item === 'string' ? item : item.resourceId,
                            ) ?? []
                          }
                          disabled={advancedFieldsDisabled}
                          onSelect={(v: DeploymentView[] | undefined) =>
                            set(() => ({
                              limitedTo:
                                v?.map((d) => ({
                                  resourceType: resourceFromAlertType() as AlertResourceType,
                                  resourceId: d.id,
                                })) ?? [],
                            }))
                          }
                          placeholder={`Select resources`}
                        />
                      ),
                    }),
                  ],
                }),
              ]
            : []),
          defineGroupField<AlertRuleFormInput>({
            id: 'channels',
            navigation: { icon: CitadelIcons.AlertChannel },
            label: 'Channels',
            items: [
              defineField({
                label: 'Notification Channels',
                key: 'channelIds',
                inlineDescription: true,
                description: 'Select which notification channels will receive this alert.',
                render: (value, set) => (
                  <MultiResourceSelectorField
                    className="max-w-full! min-h-(--control-height)"
                    targetType={LookupResourceType.AlertChannel}
                    sourceType={LookupResourceType.Alert}
                    sourceResourceId={mode == 'add' ? undefined : id}
                    selected={(value as string[]) ?? []}
                    disableUnselectedOptions={!hasAdvancedAlerting && !isSystemRule}
                    onSelect={(v: any[] | undefined) =>
                      set(() => ({
                        channelIds: v?.map((c) => c.id) ?? [],
                      }))
                    }
                    placeholder="Select channels"
                  />
                ),
              }),
            ],
          }),
          defineGroupField<AlertRuleFormInput>({
            id: 'quietHours',
            navigation: { icon: Moon },
            label: 'Quiet Hours',
            items: [
              defineField({
                label: 'Quiet Hours',
                key: 'quietHours',
                description: `Suppress alerts during scheduled maintenance windows.`,
                render: (value, set) => (
                  <QuietHoursField
                    windowLabel="Quiet Hours"
                    quietHours={value ?? []}
                    disabled={advancedFieldsDisabled}
                    onChange={(next) => set({ quietHours: next })}
                  />
                ),
              }),
            ],
          }),
        ],
      }),
    }),
    [
      advancedFieldsDisabled,
      disabled,
      hasAdvancedAlerting,
      id,
      isSystemRule,
      merged.type,
      mode,
      resourceFromAlertType,
      showCooldown,
      showScope,
      showThresholdFields,
    ],
  );

  return (
    <div className="flex flex-col gap-3 xl:grow">
      {!hasAdvancedAlerting ? (
        <AlertMessage type="info" title="Advanced alerting">
          <LicensedFeatureDescription requiredLicense="Team">
            Create custom alert rules and configure advanced conditions. Existing rules can still be disabled or
            deleted.
          </LicensedFeatureDescription>
        </AlertMessage>
      ) : null}
      <FormShell
        mode={mode}
        schema={schema}
        original={original}
        update={update}
        setUpdate={setUpdate}
        onSave={handleSave}
        pending={isPending}
        disabled={formDisabled}
        draftKey={`AlertRule:${id ?? 'new'}`}
        draftVersion={1}
      />
    </div>
  );
};
