import { CitadelIcons } from '@/lib/icons';
import { Activity, Cpu, RefreshCw, Tags, Terminal, Timer } from 'lucide-react';
import {
  RestartCondition,
  SwarmServiceResources,
  SwarmServiceSpec,
  SwarmServiceImageInfo,
  UpdateFailureAction,
  UpdateOrder,
  UpdateBehavior,
} from '@/api/generated/api.types';
import {
  formEditorClass,
  FieldNumber,
  type Path,
  defineField,
  defineGroupField,
  defineSection,
  FieldInput,
  FieldSwitch,
  ItemSelector,
} from '@/components/custom/form-builder';
import { MonacoToArrayEditor, MonacoToDictionaryEditor } from '@/lib/monaco';
import { WebhookConfigField } from '@/components/custom/webhook-config-field';
import {
  findResourceProfile,
  validateResourceLimits,
  ResourceProfileSelector,
  resourceProfiles,
  type ResourceProfile,
} from '@/components/custom/resource-profile-selector';
import type { FormValue } from './form';

const NANO_CPUS_PER_CPU = 1_000_000_000;
const BYTES_PER_MEBIBYTE = 1024 * 1024;

export const getSwarmResourceProfile = (resources: SwarmServiceResources | null | undefined): ResourceProfile => {
  if (resources?.reservationNanoCpus != null || resources?.reservationMemoryBytes != null) return 'custom';

  return findResourceProfile(
    resources?.limitNanoCpus == null ? null : Number(resources.limitNanoCpus) / NANO_CPUS_PER_CPU,
    resources?.limitMemoryBytes == null ? null : Number(resources.limitMemoryBytes) / BYTES_PER_MEBIBYTE,
  );
};

export const getSwarmResourcesForProfile = (profile: ResourceProfile): SwarmServiceResources | null => {
  if (profile === 'automatic') return null;

  const limits = resourceProfiles[profile];
  if (limits.cpuCores == null || limits.memoryMiB == null) return null;

  return {
    limitNanoCpus: limits.cpuCores * NANO_CPUS_PER_CPU,
    limitMemoryBytes: limits.memoryMiB * BYTES_PER_MEBIBYTE,
    reservationNanoCpus: null,
    reservationMemoryBytes: null,
  };
};

const restartConditions = {
  None: { label: 'Never', description: 'Do not restart failed tasks.' },
  OnFailure: { label: 'On failure', description: 'Restart only tasks that fail.' },
  Any: { label: 'Always', description: 'Restart tasks after any exit.' },
};

const updateOrders = {
  StopFirst: { label: 'Stop first', description: 'Stop the old task before starting its replacement.' },
  StartFirst: { label: 'Start first', description: 'Start the replacement before stopping the old task.' },
};

const failureActions = {
  Pause: { label: 'Pause', description: 'Pause the rollout after a task failure.' },
  Continue: { label: 'Continue', description: 'Continue the rollout after a task failure.' },
  Rollback: { label: 'Rollback', description: 'Ask Swarm to roll back the failed update.' },
};

const optionalNumber = (value: string | number | undefined | null): number | null =>
  value === '' || value == null ? null : Number(value);

const secondsToNanoseconds = (value: string | number | undefined | null): number | null => {
  const seconds = optionalNumber(value);
  return seconds == null ? null : seconds * 1_000_000_000;
};

const nanosecondsToSeconds = (value: string | number | undefined | null): number | '' => {
  const nanoseconds = optionalNumber(value);
  return nanoseconds == null ? '' : nanoseconds / 1_000_000_000;
};

const validateNonNegativeOptional = (label: string) => (value: unknown) => {
  if (value === '' || value == null) return null;
  return Number.isFinite(Number(value)) && Number(value) >= 0 ? null : `${label} cannot be negative.`;
};

const validateCount = (label: string) => (value: unknown) => {
  if (value === '' || value == null) return null;
  if (!Number.isInteger(Number(value))) return `${label} must be a whole number.`;
  return validateNonNegativeOptional(label)(value);
};

export const validateNonNegativeRequired = (label: string) => (value: unknown) => {
  if (value === '' || value == null) return `${label} is required.`;
  return validateCount(label)(value);
};

function durationField({
  key,
  label,
  description,
  validationLabel,
  patch,
}: {
  key: Extract<Path<FormValue>, `spec.${string}Nanoseconds`>;
  label: string;
  description: string;
  validationLabel: string;
  patch: (nanoseconds: number | null) => Partial<SwarmServiceSpec>;
}) {
  return defineField<FormValue>({
    key,
    label,
    inlineDescription: true,
    description,
    validate: validateNonNegativeOptional(validationLabel),
    render: (value, set) => (
      <FieldNumber
        unit="s"
        step="any"
        min={0}
        value={nanosecondsToSeconds(value)}
        placeholder="Default"
        onChange={(seconds) =>
          set((previous) => ({
            spec: { ...previous.spec!, ...patch(secondsToNanoseconds(seconds)) },
          }))
        }
      />
    ),
  });
}

export function advancedSection({
  originalResources,
  disabled,
  imageType,
  automatedOperationsEnabled,
  id,
  duplicateFrom,
  healthCheck,
  restartPolicy,
  updatePolicy,
}: {
  disabled?: boolean;
  originalResources?: SwarmServiceResources | null;
  imageType: SwarmServiceImageInfo['$type'];
  automatedOperationsEnabled: boolean;
  id?: string;
  duplicateFrom: string | null;
  healthCheck: SwarmServiceSpec['healthCheck'];
  restartPolicy: SwarmServiceSpec['restartPolicy'];
  updatePolicy: SwarmServiceSpec['updatePolicy'];
}) {
  return defineSection<FormValue>({
    title: 'Advanced',
    items: [
      defineGroupField<FormValue>({
        id: 'resources',
        navigation: { icon: Cpu },
        label: 'Resources and Placement',
        title: 'Resources and Placement',
        items: [
          defineField<FormValue, 'spec.resources'>({
            key: 'spec.resources',
            label: 'Resources',
            inlineDescription: true,
            description: 'Set CPU and memory limits per task.',
            validate: (resources) =>
              validateResourceLimits(
                resources?.limitNanoCpus == null || resources.limitNanoCpus === originalResources?.limitNanoCpus
                  ? null
                  : resources.limitNanoCpus / NANO_CPUS_PER_CPU,
                resources?.limitMemoryBytes == null ||
                  resources.limitMemoryBytes === originalResources?.limitMemoryBytes
                  ? null
                  : resources.limitMemoryBytes / BYTES_PER_MEBIBYTE,
              ),
            render: (value, set) => (
              <ResourceProfileSelector
                limits={{
                  cpuCores: value?.limitNanoCpus == null ? null : value.limitNanoCpus / NANO_CPUS_PER_CPU,
                  memoryMiB: value?.limitMemoryBytes == null ? null : value.limitMemoryBytes / BYTES_PER_MEBIBYTE,
                }}
                onLimitsChange={({ cpuCores, memoryMiB }) =>
                  set((prev) => ({
                    spec: {
                      ...prev.spec!,
                      resources: {
                        ...prev.spec?.resources,
                        limitNanoCpus: cpuCores == null ? null : Math.round(cpuCores * NANO_CPUS_PER_CPU),
                        limitMemoryBytes: memoryMiB == null ? null : Math.round(memoryMiB * BYTES_PER_MEBIBYTE),
                      },
                    },
                  }))
                }
                value={getSwarmResourceProfile(value)}
                disabled={disabled}
                onChange={(profile) =>
                  set((previous) => ({
                    spec: { ...previous.spec!, resources: getSwarmResourcesForProfile(profile) },
                  }))
                }
              />
            ),
          }),
          defineField<FormValue, 'spec.placementConstraints'>({
            key: 'spec.placementConstraints',
            label: 'Placement Constraints',
            inlineDescription: true,
            description: 'One constraint per line.',
            render: (value, set) => (
              <MonacoToArrayEditor
                className={formEditorClass}
                value={value ?? []}
                helperText="# node.labels.region==eu-west"
                language="string_list"
                onChange={(placementConstraints) =>
                  set((previous) => ({
                    spec: { ...previous.spec!, placementConstraints: placementConstraints ?? [] },
                  }))
                }
              />
            ),
          }),
        ],
      }),
      ...(imageType === 'External'
        ? [
            defineGroupField<FormValue>({
              id: 'webhook',
              navigation: { icon: CitadelIcons.Webhook },
              label: 'Webhook',
              items: [
                defineField<FormValue, 'spec.webhook'>({
                  key: 'spec.webhook',
                  label: 'Webhook',
                  inlineDescription: true,
                  description: 'Trigger an image update check from Git or CI.',
                  requiredLicense: automatedOperationsEnabled ? undefined : 'Team',
                  render: (value, set) => (
                    <WebhookConfigField
                      resourceType="swarm-service"
                      resourceId={id}
                      execution="update"
                      showBranchFilter={false}
                      value={value ?? { enabled: false }}
                      disabled={disabled}
                      enableDisabled={!!duplicateFrom || !automatedOperationsEnabled}
                      onChange={(webhook) =>
                        set((previous) => ({
                          spec: {
                            ...previous.spec!,
                            webhook,
                            updateBehavior:
                              webhook.enabled && previous.spec?.updateBehavior === UpdateBehavior.Disabled
                                ? UpdateBehavior.Notify
                                : previous.spec?.updateBehavior,
                          },
                        }))
                      }
                    />
                  ),
                }),
              ],
            }),
          ]
        : []),
      defineGroupField<FormValue>({
        id: 'process',
        navigation: { icon: Terminal },
        label: 'Process',
        title: 'Process',
        items: [
          defineField<FormValue, 'spec.command'>({
            key: 'spec.command',
            label: 'Command',
            inlineDescription: true,
            description: 'Override the image entrypoint, one argument per line.',
            render: (value, set) => (
              <MonacoToArrayEditor
                className={formEditorClass}
                value={value ?? []}
                helperText="# /usr/bin/server"
                language="string_list"
                onChange={(command) => set((previous) => ({ spec: { ...previous.spec!, command: command ?? [] } }))}
              />
            ),
          }),
          defineField<FormValue, 'spec.arguments'>({
            key: 'spec.arguments',
            label: 'Arguments',
            inlineDescription: true,
            description: 'One argument per line.',
            render: (value, set) => (
              <MonacoToArrayEditor
                className={formEditorClass}
                value={value ?? []}
                helperText="# --port=8080"
                language="string_list"
                onChange={(argumentsValue) =>
                  set((previous) => ({
                    spec: { ...previous.spec!, arguments: argumentsValue ?? [] },
                  }))
                }
              />
            ),
          }),
          defineField<FormValue, 'spec.user'>({
            key: 'spec.user',
            label: 'User',
            inlineDescription: true,
            description: 'Username or UID.',
            render: (value, set) => (
              <FieldInput
                value={value ?? ''}
                placeholder="e.g. 1000:1000"
                onChange={(user) => set((previous) => ({ spec: { ...previous.spec!, user: user || null } }))}
              />
            ),
          }),
          defineField<FormValue, 'spec.workingDirectory'>({
            key: 'spec.workingDirectory',
            label: 'Working Directory',
            inlineDescription: true,
            description: 'Directory inside the container.',
            render: (value, set) => (
              <FieldInput
                value={value ?? ''}
                placeholder="e.g. /app"
                onChange={(workingDirectory) =>
                  set((previous) => ({
                    spec: { ...previous.spec!, workingDirectory: workingDirectory || null },
                  }))
                }
              />
            ),
          }),
          defineField<FormValue, 'spec.readOnlyRoot'>({
            key: 'spec.readOnlyRoot',
            label: 'Read-only root filesystem',
            inlineDescription: true,
            description: 'Allow writes only to writable mounts.',
            render: (value, set) => (
              <FieldSwitch
                id="swarm-service-read-only-root"
                checked={!!value}
                onChange={(readOnlyRoot) => set((previous) => ({ spec: { ...previous.spec!, readOnlyRoot } }))}
              />
            ),
          }),
        ],
      }),
      defineGroupField<FormValue>({
        id: 'health-check',
        navigation: { icon: Activity },
        label: 'Health Check',
        items: [
          defineField<FormValue, 'spec.healthCheck'>({
            key: 'spec.healthCheck',
            label: 'Health Check',
            inlineDescription: true,
            description: 'Override the image health check for each task.',
            render: (value, set) => (
              <FieldSwitch
                id="swarm-service-health-check"
                checked={!!value}
                onChange={(enabled) =>
                  set((previous) => ({
                    spec: {
                      ...previous.spec!,
                      healthCheck: enabled ? { test: ['CMD', 'true'] } : null,
                    },
                  }))
                }
              />
            ),
          }),
          ...(healthCheck
            ? [
                defineField<FormValue, 'spec.healthCheck.test'>({
                  key: 'spec.healthCheck.test',
                  label: 'Test',
                  description:
                    'After CMD, put each argument on its own line. After CMD-SHELL, use one line for the command.',
                  render: (value, set) => (
                    <MonacoToArrayEditor
                      className={formEditorClass}
                      value={value ?? []}
                      language="string_list"
                      onChange={(test) =>
                        set((previous) => ({
                          spec: {
                            ...previous.spec!,
                            healthCheck: { ...healthCheck, test: test ?? [] },
                          },
                        }))
                      }
                    />
                  ),
                }),
                durationField({
                  key: 'spec.healthCheck.intervalNanoseconds',
                  label: 'Interval',
                  description: 'Seconds between checks.',
                  validationLabel: 'Health check interval',
                  patch: (intervalNanoseconds) => ({
                    healthCheck: { ...healthCheck, intervalNanoseconds },
                  }),
                }),
                durationField({
                  key: 'spec.healthCheck.timeoutNanoseconds',
                  label: 'Timeout',
                  description: 'Seconds before a check is considered failed.',
                  validationLabel: 'Health check timeout',
                  patch: (timeoutNanoseconds) => ({
                    healthCheck: { ...healthCheck, timeoutNanoseconds },
                  }),
                }),
                defineField<FormValue, 'spec.healthCheck.retries'>({
                  key: 'spec.healthCheck.retries',
                  label: 'Retries',
                  inlineDescription: true,
                  description: 'Consecutive failures required before the task is unhealthy.',
                  validate: validateCount('Health check retries'),
                  render: (value, set) => (
                    <FieldNumber
                      stepper
                      min={0}
                      value={value ?? ''}
                      onChange={(retries) =>
                        set((previous) => ({
                          spec: {
                            ...previous.spec!,
                            healthCheck: {
                              ...healthCheck,
                              retries: optionalNumber(retries),
                            },
                          },
                        }))
                      }
                    />
                  ),
                }),
                durationField({
                  key: 'spec.healthCheck.startPeriodNanoseconds',
                  label: 'Start Period',
                  description: 'Startup grace period in seconds.',
                  validationLabel: 'Health check start period',
                  patch: (startPeriodNanoseconds) => ({
                    healthCheck: { ...healthCheck, startPeriodNanoseconds },
                  }),
                }),
              ]
            : []),
        ],
      }),
      defineGroupField<FormValue>({
        id: 'lifecycle',
        navigation: { icon: Timer },
        label: 'Lifecycle',
        title: 'Lifecycle',
        items: [
          durationField({
            key: 'spec.stopGracePeriodNanoseconds',
            label: 'Stop Grace Period',
            description: 'Seconds to wait for a task to stop cleanly.',
            validationLabel: 'Stop grace period',
            patch: (stopGracePeriodNanoseconds) => ({ stopGracePeriodNanoseconds }),
          }),
          defineField<FormValue, 'spec.restartPolicy'>({
            key: 'spec.restartPolicy',
            label: 'Restart Policy',
            inlineDescription: true,
            description: 'Override the default restart behavior.',
            render: (value, set) => (
              <FieldSwitch
                id="swarm-service-restart-policy"
                checked={!!value}
                onChange={(enabled) =>
                  set((previous) => ({
                    spec: {
                      ...previous.spec!,
                      restartPolicy: enabled ? { condition: RestartCondition.Any } : null,
                    },
                  }))
                }
              />
            ),
          }),
          ...(restartPolicy
            ? [
                defineField<FormValue, 'spec.restartPolicy.condition'>({
                  key: 'spec.restartPolicy.condition',
                  label: 'Restart Condition',
                  render: (value, set) => (
                    <ItemSelector
                      value={value}
                      segmented
                      collection={restartConditions}
                      onChange={(condition: RestartCondition) =>
                        set((previous) => ({
                          spec: {
                            ...previous.spec!,
                            restartPolicy: { ...restartPolicy, condition },
                          },
                        }))
                      }
                    />
                  ),
                }),
                durationField({
                  key: 'spec.restartPolicy.delayNanoseconds',
                  label: 'Restart Delay',
                  description: 'Seconds before restarting a task.',
                  validationLabel: 'Restart delay',
                  patch: (delayNanoseconds) => ({
                    restartPolicy: { ...restartPolicy, delayNanoseconds },
                  }),
                }),
                defineField<FormValue, 'spec.restartPolicy.maximumAttempts'>({
                  key: 'spec.restartPolicy.maximumAttempts',
                  label: 'Maximum Attempts',
                  validate: validateCount('Maximum attempts'),
                  render: (value, set) => (
                    <FieldNumber
                      stepper
                      min={0}
                      value={value ?? ''}
                      onChange={(maximumAttempts) =>
                        set((previous) => ({
                          spec: {
                            ...previous.spec!,
                            restartPolicy: {
                              ...restartPolicy,
                              maximumAttempts: optionalNumber(maximumAttempts),
                            },
                          },
                        }))
                      }
                    />
                  ),
                }),
                durationField({
                  key: 'spec.restartPolicy.windowNanoseconds',
                  label: 'Evaluation Window',
                  description: 'Restart evaluation window in seconds.',
                  validationLabel: 'Restart window',
                  patch: (windowNanoseconds) => ({
                    restartPolicy: { ...restartPolicy, windowNanoseconds },
                  }),
                }),
              ]
            : []),
        ],
      }),
      defineGroupField<FormValue>({
        id: 'update-policy',
        navigation: { icon: RefreshCw },
        label: 'Rolling Update',
        items: [
          defineField<FormValue, 'spec.updatePolicy'>({
            key: 'spec.updatePolicy',
            label: 'Rolling Update',
            inlineDescription: true,
            description: 'Customize how Swarm replaces tasks during updates.',
            render: (value, set) => (
              <FieldSwitch
                id="swarm-service-update-policy"
                checked={!!value}
                onChange={(enabled) =>
                  set((previous) => ({
                    spec: {
                      ...previous.spec!,
                      updatePolicy: enabled
                        ? {
                            parallelism: 1,
                            order: UpdateOrder.StopFirst,
                            failureAction: UpdateFailureAction.Pause,
                          }
                        : null,
                    },
                  }))
                }
              />
            ),
          }),
          ...(updatePolicy
            ? [
                defineField<FormValue, 'spec.updatePolicy.parallelism'>({
                  key: 'spec.updatePolicy.parallelism',
                  label: 'Parallelism',
                  inlineDescription: true,
                  description: 'Maximum number of tasks updated simultaneously.',
                  validate: validateNonNegativeRequired('Parallelism'),
                  render: (value, set) => (
                    <FieldNumber
                      stepper
                      min={0}
                      value={value ?? ''}
                      onChange={(parallelism) =>
                        set((previous) => ({
                          spec: {
                            ...previous.spec!,
                            updatePolicy: {
                              ...updatePolicy,
                              parallelism,
                            },
                          },
                        }))
                      }
                    />
                  ),
                }),
                durationField({
                  key: 'spec.updatePolicy.delayNanoseconds',
                  label: 'Delay',
                  description: 'Seconds between update batches.',
                  validationLabel: 'Update delay',
                  patch: (delayNanoseconds) => ({
                    updatePolicy: { ...updatePolicy, delayNanoseconds },
                  }),
                }),
                defineField<FormValue, 'spec.updatePolicy.order'>({
                  key: 'spec.updatePolicy.order',
                  label: 'Order',
                  render: (value, set) => (
                    <ItemSelector
                      value={value}
                      segmented
                      collection={updateOrders}
                      onChange={(order: UpdateOrder) =>
                        set((previous) => ({
                          spec: {
                            ...previous.spec!,
                            updatePolicy: { ...updatePolicy, order },
                          },
                        }))
                      }
                    />
                  ),
                }),
                defineField<FormValue, 'spec.updatePolicy.failureAction'>({
                  key: 'spec.updatePolicy.failureAction',
                  label: 'Failure Action',
                  render: (value, set) => (
                    <ItemSelector
                      value={value}
                      segmented
                      collection={failureActions}
                      onChange={(failureAction: UpdateFailureAction) =>
                        set((previous) => ({
                          spec: {
                            ...previous.spec!,
                            updatePolicy: { ...updatePolicy, failureAction },
                          },
                        }))
                      }
                    />
                  ),
                }),
              ]
            : []),
        ],
      }),
      defineField<FormValue, 'spec.labels'>({
        key: 'spec.labels',
        navigation: { icon: Tags },
        label: 'Labels',
        inlineDescription: true,
        description: 'Key-value metadata for the service.',
        render: (value, set) => (
          <MonacoToDictionaryEditor
            className={formEditorClass}
            value={value ?? {}}
            helperText="# KEY=value"
            language="key_value"
            onChange={(labels) => set((previous) => ({ spec: { ...previous.spec!, labels: labels ?? {} } }))}
          />
        ),
      }),
    ],
  });
}
