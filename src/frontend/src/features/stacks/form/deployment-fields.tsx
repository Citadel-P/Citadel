import { GitCompareArrows, Terminal, Trash } from 'lucide-react';
import { StackDriftMode, StackDriftPolicy } from '@/api/generated/api.types';
import { defineField, defineGroupField, FieldInput, ItemSelector, FieldSwitch } from '@/components/custom/form-builder';
import { MonacoToArrayEditor } from '@/lib/monaco';
import { getDriftModePreset } from './drift-policy';
import type { StackInput } from './form';

function driftPolicyFields(
  currentDriftPolicy: StackDriftPolicy,
  disabled: boolean | undefined,
  patchDriftPolicy: (previous: Partial<StackInput>, patch: Partial<StackDriftPolicy>) => Partial<StackInput>,
) {
  function driftSwitch(key: Exclude<keyof StackDriftPolicy, 'mode'>, id: string, label: string, description: string) {
    return defineField<StackInput>({
      key: `driftPolicy.${key}`,
      label,
      description,
      render: (value, set) => (
        <FieldSwitch
          id={id}
          checked={value ?? currentDriftPolicy[key]}
          disabled={disabled}
          onChange={(checked) => set((prev) => patchDriftPolicy(prev, { [key]: checked }))}
        />
      ),
    });
  }
  return [
    ...(currentDriftPolicy.mode !== StackDriftMode.Disabled
      ? [
          driftSwitch(
            'alertOnDrift',
            'stack-drift-alert-on-drift',
            'Alert On Drift',
            'Emit a StackDriftDetected alert when drift is detected.',
          ),
          driftSwitch(
            'markDegraded',
            'stack-drift-mark-degraded',
            'Mark Degraded',
            'Mark the stack degraded and record an activity event when drift is detected.',
          ),
        ]
      : []),
    ...(currentDriftPolicy.mode === StackDriftMode.AutoFix
      ? [
          driftSwitch(
            'autoStartStoppedContainers',
            'stack-drift-auto-start',
            'Auto Start Stopped Containers',
            'When auto-fix is enabled, start containers that belong to this stack but are stopped.',
          ),
          driftSwitch(
            'autoResumePausedContainers',
            'stack-drift-auto-resume',
            'Auto Resume Paused Containers',
            'When auto-fix is enabled, resume containers that belong to this stack but are paused.',
          ),
          driftSwitch(
            'removeExtraContainers',
            'stack-drift-remove-extra',
            'Remove Extra Containers',
            'Reserved for destructive cleanup. It stays off unless explicitly enabled for auto-fix.',
          ),
        ]
      : []),
  ];
}

function deployCommandGroup(key: 'preDeploy' | 'postDeploy', disabled: boolean) {
  const label = key === 'preDeploy' ? 'Pre Deploy' : 'Post Deploy';
  const timing = key === 'preDeploy' ? 'before' : 'after';
  const description = `Run commands on the Core or Agent ${timing} Compose starts the workload. Requires a manual apply by an administrator. Paths are relative to the run directory.`;
  return defineGroupField<StackInput>({
    id: `spec.${key}`,
    navigation: { icon: Terminal },
    label,
    title: label,
    description,
    items: [
      defineField<StackInput>({
        key: `spec.${key}.path`,
        disabled,
        label: 'Path',
        render: (val, set) => (
          <FieldInput
            value={val}
            onChange={(v) =>
              set((prev) => ({
                spec: {
                  ...prev.spec!,
                  [key]: {
                    ...(prev.spec?.[key] ?? {}),
                    path: v,
                    commands: prev.spec?.[key]?.commands ?? [],
                  },
                },
              }))
            }
            placeholder="Command working directory"
          />
        ),
      }),
      defineField<StackInput>({
        key: `spec.${key}.commands`,
        disabled,
        label: 'Commands',
        required: false,
        render: (value, set) => (
          <MonacoToArrayEditor
            value={value}
            helperText="# Add multiple commands on new lines"
            language="string_list"
            onChange={(v: string[] | undefined) =>
              set((prev) => ({
                spec: {
                  ...prev.spec!,
                  [key]: {
                    ...(prev.spec?.[key] ?? {}),
                    commands: v ?? [],
                  },
                },
              }))
            }
          />
        ),
      }),
    ],
  });
}

const DEFAULT_DRIFT_POLICY = getDriftModePreset(StackDriftMode.DetectOnly);

const drift_modes = {
  [StackDriftMode.Disabled]: {
    label: 'Disabled',
    description: 'Do not check this stack for runtime drift.',
  },
  [StackDriftMode.DetectOnly]: {
    label: 'Detect only',
    description: 'Detect drift and leave remediation manual.',
  },
  [StackDriftMode.AutoFix]: {
    label: 'Auto-fix safe drift',
    description: 'Allow safe runtime fixes for stopped or paused containers.',
  },
};

const normalizeDriftPolicy = (policy?: Partial<StackDriftPolicy> | null): StackDriftPolicy => {
  const next = {
    ...DEFAULT_DRIFT_POLICY,
    ...(policy ?? {}),
  };

  if (next.mode === StackDriftMode.Disabled) {
    return {
      ...next,
      alertOnDrift: false,
      markDegraded: false,
      autoStartStoppedContainers: false,
      autoResumePausedContainers: false,
      removeExtraContainers: false,
    };
  }

  return next;
};

export function deploymentFields({
  draftPolicy,
  originalPolicy,
  isComposeImport,
  disabled,
  duplicating,
  operationalGuardrailsEnabled,
}: {
  draftPolicy?: StackInput['driftPolicy'];
  originalPolicy?: StackDriftPolicy | null;
  isComposeImport: boolean;
  disabled?: boolean;
  duplicating: boolean;
  operationalGuardrailsEnabled: boolean;
}) {
  const currentDriftPolicy = normalizeDriftPolicy({ ...originalPolicy, ...draftPolicy });
  const licensedDriftModes = {
    ...drift_modes,
    [StackDriftMode.AutoFix]: {
      ...drift_modes[StackDriftMode.AutoFix],
      disabled: !operationalGuardrailsEnabled,
      requiredLicense: !operationalGuardrailsEnabled ? ('Team' as const) : undefined,
    },
  };
  const patchDriftPolicy = (prev: Partial<StackInput>, patch: Partial<StackDriftPolicy>): Partial<StackInput> => ({
    driftPolicy: normalizeDriftPolicy({ ...originalPolicy, ...prev.driftPolicy, ...patch }),
  });
  return [
    defineGroupField<StackInput>({
      id: 'drift_policy',
      navigation: { icon: GitCompareArrows },
      label: 'Drift Management',
      title: 'Drift Management',
      description: isComposeImport
        ? 'Disabled during import. Edit the stack after importing it to configure drift management.'
        : 'Detect runtime differences between the compose file and the containers currently running on the platform.',
      items: [
        defineField<StackInput, 'driftPolicy.mode'>({
          key: 'driftPolicy.mode',
          label: 'Mode',
          description:
            'Detect only reports drift for manual reconciliation. Auto-fix also applies the configured repairs automatically.',
          disabled: isComposeImport || duplicating,
          render: (value, set) => (
            <ItemSelector
              collection={licensedDriftModes}
              value={value ?? currentDriftPolicy.mode}
              disabled={disabled || duplicating}
              onChange={(mode: StackDriftMode) => set((prev) => patchDriftPolicy(prev, getDriftModePreset(mode)))}
            />
          ),
        }),
        ...driftPolicyFields(currentDriftPolicy, disabled, patchDriftPolicy),
      ],
    }),
    deployCommandGroup('preDeploy', duplicating),
    deployCommandGroup('postDeploy', duplicating),

    defineField<StackInput, 'spec.destroyBeforeDeploy'>({
      key: 'spec.destroyBeforeDeploy',
      navigation: { icon: Trash },
      label: 'Destroy',
      description: `Ensure 'docker compose down' is run before redeploying the Stack.`,
      required: false,
      disabled: isComposeImport,
      render: (value, set) => (
        <FieldSwitch
          checked={value ?? true}
          id="spec.destroyBeforeDeploy"
          onChange={(value) =>
            set((prev) => ({
              spec: {
                ...prev.spec!,
                destroyBeforeDeploy: value,
              },
            }))
          }
        />
      ),
    }),
  ];
}
