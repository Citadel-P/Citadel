import { CalendarClock, GitFork, Settings2, Zap } from 'lucide-react';
import type { ReactNode } from 'react';
import { WorkflowEventOutcome, type WorkflowDefinitionView } from '@/api/generated/api.types';
import { TargetField } from './target-field';
import {
  defineField,
  defineGroupField,
  defineSection,
  FieldInput,
  FieldNumber,
  FieldSegmentedControl,
  FieldSwitch,
  FieldTextArea,
  type FieldChange,
} from '@/components/custom/form-builder';
import { LicensedFeatureLabel } from '@/components/custom/license-feature-indicator';
import { TimezoneSelectField } from '@/components/custom/timezone-select';
import { defaultParallelism, maxParallelism, maxNameLength, workflowNamePattern, maxDescriptionLength } from './nodes';

import { ResourceTagSelector } from '@/features/tags/components';
import type { ReviewedTargets, useNodeTargets } from './targets';
import type { Step } from './designer';
import { CitadelIcons } from '@/lib/icons';
import type { StartWorkflowInput } from '@/api/generated/api.types';

export type WorkflowFields = Config & {
  name: string;
  tagIds: string[];
  steps: Step[];
  yamlSource?: string;
  rules: Pick<StartWorkflowInput, 'successRuleId' | 'failureRuleId' | 'cancellationRuleId' | 'unconfirmedRuleId'>;
  reviewed?: ReviewedTargets;
};

type Config = {
  description: string;
  parallelism: number | null;
  trigger: 'Manual' | 'Schedule' | 'Event';
  enabled: boolean;
  cron: string;
  timeZone: string;
  scriptId: string;
  outcome: WorkflowEventOutcome;
};

export function initialConfig(source?: WorkflowDefinitionView, copying = false): Config {
  return {
    description: source?.description ?? '',
    parallelism: source?.parallelism ?? defaultParallelism,
    trigger: source?.schedule ? 'Schedule' : source?.event ? 'Event' : 'Manual',
    enabled: !copying && (source?.enabled ?? true),
    cron: source?.schedule?.cron ?? '',
    timeZone: source?.schedule?.timeZone ?? 'UTC',
    scriptId: source?.event?.scriptId ?? '',
    outcome: source?.event?.outcome ?? WorkflowEventOutcome.Succeeded,
  };
}

export function definitionConfig(config: Config) {
  return {
    description: config.description || undefined,
    parallelism: config.parallelism,
    enabled: config.enabled,
    schedule: config.trigger === 'Schedule' ? { cron: config.cron.trim(), timeZone: config.timeZone } : undefined,
    event: config.trigger === 'Event' ? { scriptId: config.scriptId, outcome: config.outcome } : undefined,
  };
}

export function checkParallelism(value: number | null) {
  return !value || !Number.isInteger(value) || value < 1 || value > maxParallelism
    ? 'Choose a whole number from 1 to 8.'
    : null;
}

// Mirror the numeric ranges in CronSchedule::parse. Core checks that a
// matching occurrence exists for the selected time zone before saving.
export function checkCron(value: string) {
  const fields = value.trim().split(/\s+/);
  if (value.trim().length > 128 || fields.length !== 5)
    return 'Enter a five-field numeric cron expression, for example 0 2 * * *.';
  const ranges = [
    ['minute', 0, 59],
    ['hour', 0, 23],
    ['day of month', 1, 31],
    ['month', 1, 12],
    ['day of week', 0, 7],
  ] as const;
  for (const [index, field] of fields.entries()) {
    const [label, min, max] = ranges[index];
    for (const part of field.split(',')) {
      const match = /^(?:\*|(\d+)(?:-(\d+))?)(?:\/(\d+))?$/.exec(part);
      const start = Number(match?.[1] ?? min);
      const end = Number(match?.[2] ?? start);
      const step = Number(match?.[3] ?? 1);
      if (!match || start < min || end > max || start > end || step < 1 || step > 4294967295)
        return 'Check the cron ' + label + ' field. Use values from ' + min + ' to ' + max + ' and positive steps.';
    }
  }
  return null;
}

export function configIssue(config: Config, licensed: boolean, targets: ReturnType<typeof useNodeTargets>) {
  const invalid = validateDescription(config.description) ?? checkParallelism(config.parallelism);
  if (invalid) return invalid;
  if (config.trigger === 'Manual') return;
  if (config.trigger === 'Schedule') return checkCron(config.cron);
  if (config.enabled && !licensed)
    return 'Script events require Automated Operations. Pause the trigger or choose Schedule or Manual only.';
  if (!targets.issue && !targets.options.scripts.some((s) => s.value === config.scriptId))
    return 'Choose an enabled Script you can execute as the event source.';
}

export function validateName(value: string) {
  if (!value) return 'Enter a workflow name.';
  if (value.length > maxNameLength) return 'Limit the workflow name to 64 characters.';
  if (/\s/.test(value)) return 'Replace spaces in the workflow name with hyphens or underscores.';
  if (!workflowNamePattern.test(value))
    return 'Start the workflow name with a letter or digit. Use letters, digits, dots, hyphens or underscores.';
  return null;
}
export function validateDescription(value: string) {
  if (value.includes('\0')) return 'Remove null characters from the description.';
  return [...value].length > maxDescriptionLength ? 'Limit the description to 1,024 characters.' : null;
}

export function workflowSchema(
  value: WorkflowFields,
  adding: boolean,
  metadataChanged: boolean,
  licensed: boolean,
  targets: ReturnType<typeof useNodeTargets>,
  issue: string | undefined,
  designer: (set: FieldChange<WorkflowFields>) => ReactNode,
  locked: boolean,
) {
  const { trigger, enabled } = value;
  const automated = trigger !== 'Manual';
  return {
    General: defineSection<WorkflowFields>({
      title: 'Workflow',
      items: [
        ...(adding || metadataChanged
          ? [
              defineField<WorkflowFields>({
                key: 'name',
                label: 'Name',
                required: !locked,
                disabled: locked,
                validate: locked ? undefined : validateName,
                render: (value, set) => (
                  <FieldInput value={value} placeholder="image-verification-test" onChange={(name) => set({ name })} />
                ),
              }),
              defineField<WorkflowFields>({
                key: 'description',
                disabled: locked,
                label: 'Description',
                navigation: { icon: Settings2 },
                validate: locked ? undefined : validateDescription,
                render: (value, set) => (
                  <FieldTextArea
                    value={value}
                    onChange={(description) => set({ description })}
                    placeholder="What does this workflow do?"
                  />
                ),
              }),
            ]
          : []),
        ...(adding
          ? [
              defineField<WorkflowFields>({
                key: 'tagIds',
                label: 'Tags',
                disabled: locked,
                render: (value, set) => <ResourceTagSelector value={value} onChange={(tagIds) => set({ tagIds })} />,
              }),
            ]
          : []),
        defineField({
          key: 'parallelism',
          disabled: locked,
          label: 'Parallel steps',
          navigation: { icon: GitFork },
          description: 'Maximum number of steps that can run at the same time. Choose 1 to run one step at a time.',
          validate: locked ? undefined : checkParallelism,
          render: (value, set) => (
            <FieldNumber
              value={value}
              min={1}
              max={maxParallelism}
              stepper
              onChange={(n) => set({ parallelism: n ?? null })}
            />
          ),
        }),
      ],
    }),
    Designer: defineSection<WorkflowFields>({
      title: 'Steps',
      items: [
        defineField<WorkflowFields>({
          key: 'steps',
          dirtyKey: locked ? 'yamlSource' : 'steps',
          label: 'Designer',
          navigation: { icon: CitadelIcons.Workflow },
          validate: () => issue ?? null,
          hideValidationMessage: true,
          render: (_, set) => designer(set),
        }),
      ],
    }),
    Triggers: defineSection<WorkflowFields>({
      title: 'Triggers',
      items: [
        defineGroupField<WorkflowFields>({
          id: 'automation',
          label: 'Automatic runs',
          navigation: { icon: trigger === 'Event' ? Zap : CalendarClock },
          description: 'Automatic runs use your permissions. You can always start a manual run.',
          items: [
            defineField({
              key: 'trigger',
              disabled: locked,
              label: 'Start on',
              render: (value, set) => (
                <FieldSegmentedControl<Config['trigger']>
                  value={value}
                  onChange={(next) => set({ trigger: next })}
                  options={[
                    { value: 'Manual', label: 'Manual only' },
                    { value: 'Schedule', label: 'Schedule', icon: CalendarClock },
                    {
                      value: 'Event',
                      label: (
                        <LicensedFeatureLabel requiredLicense={licensed ? undefined : 'Team'}>
                          Script event
                        </LicensedFeatureLabel>
                      ),
                      icon: Zap,
                      disabled: !licensed,
                    },
                  ]}
                />
              ),
            }),
            ...(automated
              ? [
                  defineField<WorkflowFields>({
                    key: 'enabled',
                    disabled: locked,
                    label: 'Enable automatic runs',
                    description: enabled
                      ? 'Automatic runs start after saving.'
                      : 'Automation is paused. Your trigger settings will be saved.',
                    render: (value, set) => (
                      <FieldSwitch
                        id="workflow-trigger-enabled"
                        checked={value}
                        disabled={trigger === 'Event' && !licensed && !value}
                        onChange={(enabled) => set({ enabled })}
                      />
                    ),
                  }),
                ]
              : []),
            ...(trigger === 'Schedule'
              ? [
                  defineField<WorkflowFields>({
                    key: 'cron',
                    disabled: locked,
                    label: 'Cron',
                    description: 'Minute, hour, day of month, month and day of week. Missed runs are skipped.',
                    required: !locked,
                    validate: locked ? undefined : checkCron,
                    render: (value, set) => (
                      <FieldInput value={value} placeholder="0 2 * * *" onChange={(cron) => set({ cron })} />
                    ),
                  }),
                  defineField<WorkflowFields>({
                    key: 'timeZone',
                    disabled: locked,
                    label: 'Time zone',
                    required: !locked,
                    render: (value, set) => (
                      <TimezoneSelectField
                        value={value}
                        onChange={(timeZone) => set({ timeZone })}
                        className="w-full max-w-lg"
                      />
                    ),
                  }),
                ]
              : []),
            ...(trigger === 'Event'
              ? [
                  defineField<WorkflowFields>({
                    key: 'scriptId',
                    disabled: locked,
                    label: 'Source Script',
                    description:
                      'Runs by other users, including tests, can start this workflow with your permissions. Scripts started by workflows are ignored.',
                    required: !locked,
                    render: (value, set) => (
                      <TargetField
                        catalog="scripts"
                        label="Source Script"
                        value={value}
                        disabled={locked}
                        options={targets.options.scripts}
                        onChange={(scriptId) => set({ scriptId })}
                      />
                    ),
                  }),
                  defineField<WorkflowFields>({
                    key: 'outcome',
                    disabled: locked,
                    label: 'Outcome',
                    render: (value, set) => (
                      <FieldSegmentedControl<Config['outcome']>
                        value={value}
                        options={[
                          { value: WorkflowEventOutcome.Succeeded, label: 'Succeeded' },
                          { value: WorkflowEventOutcome.Failed, label: 'Failed' },
                        ]}
                        onChange={(outcome) => set({ outcome })}
                      />
                    ),
                  }),
                ]
              : []),
          ],
        }),
      ],
    }),
  };
}
