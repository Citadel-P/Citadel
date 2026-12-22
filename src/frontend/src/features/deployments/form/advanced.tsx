import { Cpu, Shield, Tags, Terminal, Timer } from 'lucide-react';
import { ResourceLimitWarning } from '@/features/platforms/forms/platform-security';
import {
  type LifeCycleSpec,
  type ResourceSpec,
  type PlatformWorkloadPolicy,
  PlatformPolicyMode,
  PlatformProtection,
  ContainerRestartPolicy,
  StopSignal,
} from '@/api/generated/api.types';
import {
  formEditorClass,
  FieldSegmentedControl,
  FieldNumber,
  defineField,
  defineGroupField,
  defineSection,
  FieldInput,
  ItemSelector,
  FieldSwitch,
} from '@/components/custom/form-builder';
import { MonacoToArrayEditor, MonacoToDictionaryEditor } from '@/lib/monaco';
import {
  findResourceProfile,
  validateResourceLimits,
  ResourceProfileSelector,
  resourceProfiles,
} from '@/components/custom/resource-profile-selector';
import type { DeploymentInput } from './form';

function patchLifecycle(patch: LifeCycleSpec) {
  return (previous: Partial<DeploymentInput>) => ({
    spec: {
      ...previous.spec!,
      lifeCycleSpec: { ...previous.spec?.lifeCycleSpec, ...patch },
    },
  });
}

const restart_policies = {
  No: { label: 'No', description: 'Do not automatically restart' },
  Always: {
    label: 'Always',
    description: 'Automatically restarts the container whenever it stops.',
  },
  UnlessStopped: {
    label: 'Unless Stopped',
    description: 'Restart always except when the user has manually stopped the container',
  },
  OnFailure: {
    label: 'On Failure',
    description: 'Restart only when the container exit code is non-zero',
  },
};

const stop_signals = {
  [StopSignal.SIGTERM]: {
    label: StopSignal.SIGTERM,
    description: 'Request a graceful shutdown. Default and recommended.',
  },
  [StopSignal.SIGINT]: {
    label: StopSignal.SIGINT,
    description: 'Gracefully interrupt the process (similar to Ctrl+C).',
  },
  [StopSignal.SIGKILL]: {
    label: StopSignal.SIGKILL,
    description: 'Forcefully stop the process immediately.',
  },
  [StopSignal.SIGQUIT]: {
    label: StopSignal.SIGQUIT,
    description: 'Request a graceful shutdown when supported by the application.',
  },
};

function securityField({
  key,
  label,
  description,
  required,
  disabled,
  option,
}: {
  key: 'privateCgroupNamespace' | 'noNewPrivileges';
  label: string;
  description: string;
  required: boolean;
  disabled?: boolean;
  option: { value: string; label: string };
}) {
  return defineField<DeploymentInput>({
    key: `spec.securitySpec.${key}`,
    label,
    description,
    inlineDescription: true,
    labelSuffix: required ? <span className="text-xs text-muted-foreground">Required by platform</span> : undefined,
    render: (value, set) => (
      <FieldSegmentedControl
        value={required || value ? option.value : 'default'}
        disabled={disabled || required}
        options={[{ value: 'default', label: 'Docker default' }, option]}
        onChange={(choice) =>
          set((prev) => ({
            spec: {
              ...prev.spec!,
              securitySpec: { ...prev.spec?.securitySpec, [key]: choice === option.value },
            },
          }))
        }
      />
    ),
  });
}

export function advancedSection({
  disabled,
  policy,
  originalResources,
}: {
  disabled?: boolean;
  policy?: PlatformWorkloadPolicy;
  originalResources?: ResourceSpec | null;
}) {
  const cgroupRequired =
    policy?.mode === PlatformPolicyMode.Enforced && policy.protections.includes(PlatformProtection.HostNamespaces);
  const noNewPrivilegesRequired =
    policy?.mode === PlatformPolicyMode.Enforced && policy.protections.includes(PlatformProtection.NoNewPrivileges);

  return defineSection<DeploymentInput>({
    title: 'Advanced',
    items: [
      defineField({
        key: 'spec.resourceSpec',
        navigation: { icon: Cpu },
        label: 'Resources',
        inlineDescription: true,
        description: 'Set CPU and memory limits for the container.',
        validate: (limits) =>
          validateResourceLimits(
            limits?.nanoCpus === originalResources?.nanoCpus ? null : limits?.nanoCpus,
            limits?.memoryLimit === originalResources?.memoryLimit ? null : limits?.memoryLimit,
          ),
        render: (value, set) => {
          const profile = findResourceProfile(
            value?.nanoCpus == null ? null : Number(value.nanoCpus),
            value?.memoryLimit == null ? null : Number(value.memoryLimit),
          );
          const setLimits = (limits: { cpuCores: number | null; memoryMiB: number | null }) =>
            set((prev) => ({
              spec: {
                ...(prev.spec as DeploymentInput['spec']),
                resourceSpec:
                  limits.cpuCores == null && limits.memoryMiB == null
                    ? null
                    : { nanoCpus: limits.cpuCores, memoryLimit: limits.memoryMiB },
              },
            }));
          return (
            <div className="space-y-3">
              <ResourceLimitWarning
                policy={policy}
                limits={{ cpuCores: Number(value?.nanoCpus || 0), memoryMiB: Number(value?.memoryLimit || 0) }}
              />
              <ResourceProfileSelector
                value={profile}
                disabled={disabled}
                limits={{ cpuCores: value?.nanoCpus ?? null, memoryMiB: value?.memoryLimit ?? null }}
                onLimitsChange={setLimits}
                onChange={(next) => setLimits(resourceProfiles[next])}
              />
            </div>
          );
        },
      }),
      defineGroupField({
        id: 'lifecycle',
        navigation: { icon: Timer },
        label: 'Lifecycle',
        title: 'Lifecycle',
        items: [
          defineField({
            key: 'spec.lifeCycleSpec.restartPolicy',
            label: 'Restart Policy',
            inlineDescription: true,
            description: 'When to restart the container after it exits.',
            render: (value, set) => (
              <ItemSelector
                collection={restart_policies}
                value={value}
                onChange={(policy: ContainerRestartPolicy) => set(patchLifecycle({ restartPolicy: policy }))}
              />
            ),
          }),
          defineField({
            key: 'spec.lifeCycleSpec.runAsUid',
            label: 'Runtime user ID',
            description: 'Leave blank for the image user. Use a positive UID to run as non-root.',
            render: (value, set) => (
              <FieldInput
                type="number"
                value={value ?? ''}
                onChange={(v) => set(patchLifecycle({ runAsUid: v === '' || v == null ? null : Number(v) }))}
              />
            ),
          }),
          defineField({
            key: 'spec.lifeCycleSpec.stopSignal',
            label: 'Stop Signal',
            inlineDescription: true,
            description: 'Signal sent to start shutdown.',
            render: (value, set) => (
              <ItemSelector
                collection={stop_signals}
                value={value}
                onChange={(sig: StopSignal) => set(patchLifecycle({ stopSignal: sig }))}
              />
            ),
          }),
          defineField({
            key: 'spec.lifeCycleSpec.stopTimeout',
            label: 'Stop Timeout',
            inlineDescription: true,
            description: 'Seconds to wait before forcing the container to stop.',
            render: (val, set) => (
              <FieldNumber
                unit="s"
                value={val}
                onChange={(v) => set(patchLifecycle({ stopTimeout: v }))}
                placeholder="e.g. 10"
              />
            ),
          }),
          defineField({
            key: 'spec.lifeCycleSpec.readOnlyRoot',
            label: 'Read-only root filesystem',
            inlineDescription: true,
            description: 'Allow writes only to writable mounts.',
            render: (value, set) => (
              <FieldSwitch
                id="deployment-read-only-root"
                checked={!!value}
                onChange={(readOnlyRoot) => set(patchLifecycle({ readOnlyRoot }))}
              />
            ),
          }),
        ],
      }),
      defineGroupField({
        id: 'security',
        navigation: { icon: Shield },
        label: 'Security',
        title: 'Security',
        items: [
          securityField({
            key: 'privateCgroupNamespace',
            label: 'Cgroup namespace',
            description: 'A private namespace limits which cgroups the container can see.',
            required: cgroupRequired,
            disabled,
            option: { value: 'private', label: 'Private' },
          }),
          securityField({
            key: 'noNewPrivileges',
            label: 'Prevent privilege escalation',
            description: 'Block privilege gains when a process runs another program.',
            required: noNewPrivilegesRequired,
            disabled,
            option: { value: 'enabled', label: 'Enabled' },
          }),
        ],
      }),
      defineField({
        label: 'Command',
        key: 'spec.command',
        navigation: { icon: Terminal },
        inlineDescription: true,
        description: 'Overrides the image default command.',
        required: false,
        render: (value, set) => (
          <MonacoToArrayEditor
            className={formEditorClass}
            value={value}
            helperText="# --housekeeping_interval=5s"
            language="key_value"
            onChange={(cmd: string[] | undefined) =>
              set((prev) => ({
                spec: {
                  ...prev.spec!,
                  command: cmd ?? [],
                },
              }))
            }
          />
        ),
      }),

      defineField({
        key: 'spec.labels',
        navigation: { icon: Tags },
        label: 'Labels',
        inlineDescription: true,
        description: 'User-defined key/value metadata.',
        render: (value, set) => (
          <MonacoToDictionaryEditor
            className={formEditorClass}
            value={value}
            helperText="# KEY=value"
            language="key_value"
            onChange={(e: Record<string, string> | undefined) =>
              set((prev) => ({
                spec: {
                  ...prev.spec!,
                  labels: e ?? {},
                },
              }))
            }
          />
        ),
      }),
    ],
  });
}
