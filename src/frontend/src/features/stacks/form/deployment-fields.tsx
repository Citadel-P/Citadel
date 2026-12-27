import { GitCompareArrows, Terminal, Trash } from 'lucide-react';
import { StackDriftMode, StackDriftPolicy } from '@/api/generated/api.types';
import {
  formEditorClass,
  defineField,
  defineGroupField,
  FieldInput,
  ItemSelector,
  FieldSwitch,
} from '@/components/custom/form-builder';
import { MonacoToArrayEditor } from '@/lib/monaco';
import { getDriftModePreset } from './drift-policy';
import type { StackInput } from './form';

function driftPolicyFields(
  currentDriftPolicy: StackDriftPolicy,
  disabled: boolean | undefined,
  patchDriftPolicy: (previous: Partial<StackInput>, patch: Partial<StackDriftPolicy>) => Partial<StackInput>,
) {
  function driftSwitch(key: Exclude<keyof StackDriftPolicy, 'mode'>, id: string, label: string, description?: string) {
    return defineField<StackInput>({
      key: `driftPolicy.${key}`,
      label,
      inlineDescription: key === 'markDegraded',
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
          driftSwitch('alertOnDrift', 'stack-drift-alert-on-drift', 'Alert on drift'),
          driftSwitch(
            'markDegraded',
            'stack-drift-mark-degraded',
            'Mark degraded',
            'Also record the change in Activities.',
          ),
        ]
      : []),
    ...(currentDriftPolicy.mode === StackDriftMode.AutoFix
      ? [
          driftSwitch('autoStartStoppedContainers', 'stack-drift-auto-start', 'Start stopped containers'),
          driftSwitch('autoResumePausedContainers', 'stack-drift-auto-resume', 'Resume paused containers'),
          driftSwitch(
            'removeExtraContainers',
            'stack-drift-remove-extra',
            'Remove extra containers',
            'Reserved for destructive cleanup. It stays off unless explicitly enabled for auto-fix.',
          ),
        ]
      : []),
  ];
}

function deployCommandGroup(key: 'preDeploy' | 'postDeploy', disabled: boolean, host: boolean) {
  const label = key === 'preDeploy' ? 'Pre Deploy' : 'Post Deploy';
  const timing = key === 'preDeploy' ? 'before' : 'after';
  const description = `Run commands on Core or the Agent ${timing} Compose starts the workload. An administrator must apply manually.`;
  return defineGroupField<StackInput>({
    id: `spec.${key}`,
    navigation: { icon: Terminal },
    label,
    title: label,
    description: host ? `Host deployments do not run custom commands ${timing} Compose.` : description,
    items: host
      ? []
      : [
          defineField<StackInput>({
            key: `spec.${key}.path`,
            disabled,
            label: 'Path',
            inlineDescription: true,
            description: 'Working directory relative to the run directory.',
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
                className={formEditorClass}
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
  host = false,
  draftPolicy,
  originalPolicy,
  isComposeImport,
  disabled,
  duplicating,
  operationalGuardrailsEnabled,
}: {
  host?: boolean;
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
      description: host
        ? 'Citadel tracks changes to the selected host files separately. Review changes before deploying.'
        : isComposeImport
          ? 'Disabled during import. Edit the stack after importing it to configure drift management.'
          : 'Compare running containers with the Compose file.',
      items: [
        defineField<StackInput, 'driftPolicy.mode'>({
          key: 'driftPolicy.mode',
          label: 'Mode',
          inlineDescription: true,
          description: host
            ? 'Runtime drift checks and automatic repairs are unavailable for Host files.'
            : 'Report differences or automatically apply selected repairs.',
          disabled: host || isComposeImport || duplicating,
          render: (value, set) => (
            <ItemSelector
              collection={licensedDriftModes}
              value={host ? StackDriftMode.Disabled : (value ?? currentDriftPolicy.mode)}
              disabled={host || disabled || duplicating}
              onChange={(mode: StackDriftMode) => set((prev) => patchDriftPolicy(prev, getDriftModePreset(mode)))}
            />
          ),
        }),
        ...(host ? [] : driftPolicyFields(currentDriftPolicy, disabled, patchDriftPolicy)),
      ],
    }),
    deployCommandGroup('preDeploy', duplicating, host),
    deployCommandGroup('postDeploy', duplicating, host),

    defineField<StackInput, 'spec.destroyBeforeDeploy'>({
      key: 'spec.destroyBeforeDeploy',
      navigation: { icon: Trash },
      label: 'Destroy',
      inlineDescription: true,
      description: host
        ? 'Host deployments preserve existing project resources and never run Compose down.'
        : `Run 'docker compose down' before redeploying the stack.`,
      required: false,
      disabled: host || isComposeImport,
      render: (value, set) => (
        <FieldSwitch
          disabled={host}
          checked={host ? false : (value ?? true)}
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
