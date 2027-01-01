import type { JSONSchema, SchemasSettings } from 'monaco-yaml';
import { WorkflowCondition, WorkflowEventOutcome } from '@/api/generated/api.types';
import { parameterLimit } from '@/features/scripts/contract';
import { coordinateLimit } from './designer';
import {
  registry,
  stackActions,
  stepIdPattern,
  maxDelay,
  maxSteps,
  maxParallelism,
  defaultParallelism,
  maxNameLength,
  workflowNamePattern,
  maxDescriptionLength,
} from './nodes';
import { fields, outcomes } from './yaml-definition';

const reference = (description: string): JSONSchema => ({ type: 'string', pattern: '\\S', description });
const position: JSONSchema = {
  type: 'array',
  minItems: 2,
  maxItems: 2,
  items: { type: 'integer', minimum: -coordinateLimit, maximum: coordinateLimit },
  description: 'Optional canvas position [x, y]. Omit it for automatic placement.',
};

function actionSchema(spec: (typeof registry)[keyof typeof registry]): JSONSchema {
  const description = spec.help;
  if (spec.input === 'lifecycle')
    return {
      type: 'object',
      description,
      additionalProperties: false,
      required:
        spec.yaml === 'containerAction' ? ['platform', 'container', 'action'] : [spec.label.toLowerCase(), 'action'],
      properties: {
        ...(spec.yaml === 'containerAction'
          ? {
              platform: reference('Platform ID or unique name.'),
              container: reference('Exact Container inventory ID on this Platform.'),
            }
          : { [spec.label.toLowerCase()]: reference(spec.label + ' ID or unique name.') }),
        action: { type: 'string', enum: stackActions, description: 'Lifecycle action.' },
      },
    };
  if (spec.input === 'target') return reference(spec.label + ' ID or unique name. ' + description);
  if (spec.input === 'seconds')
    return { type: 'integer', minimum: 1, maximum: maxDelay, default: spec.initial.seconds, description };
  return { type: 'boolean', enum: [true], default: true, description };
}

const actions = Object.fromEntries(Object.values(registry).map((spec) => [spec.yaml, actionSchema(spec)]));
const step: JSONSchema = {
  type: 'object',
  description: 'Choose one action per step.',
  additionalProperties: false,
  // The workflow validator enforces one action. With oneOf the YAML worker
  // incorrectly tells users that the first action (backup) is required.
  properties: {
    id: {
      type: 'string',
      pattern: stepIdPattern.source,
      not: { const: 'start' },
      description: 'Unique step ID for dependencies. The default is step-1, step-2 and so on.',
    },
    ...actions,
    inputs: {
      type: 'object',
      description:
        'Public step inputs. Use literal values or a connected step output such as ${{ steps.backup.outputs.snapshotIds }}.',
      maxProperties: parameterLimit,
      additionalProperties: {
        anyOf: [
          { type: 'string' },
          { type: 'boolean' },
          { type: 'number', minimum: -Number.MAX_SAFE_INTEGER, maximum: Number.MAX_SAFE_INTEGER },
          { type: 'array', maxItems: 64, items: { type: 'string' } },
        ],
      },
    },
    needs: {
      type: 'array',
      uniqueItems: true,
      items: { type: 'string' },
      description: 'Wait for these earlier step IDs. Omit for the previous step or use [] to start a parallel branch.',
    },
    condition: {
      type: 'string',
      enum: Object.values(WorkflowCondition),
      default: WorkflowCondition.Success,
      description:
        'When to run after dependencies finish. Failure handles a failed dependency. Always also runs after failures.',
    },
    at: position,
  },
};

const properties = {
  name: {
    type: 'string',
    minLength: 1,
    maxLength: maxNameLength,
    pattern: workflowNamePattern.source,
    description: 'Start with a letter or digit. Use letters, digits, dots, hyphens or underscores.',
  },
  description: {
    type: 'string',
    maxLength: maxDescriptionLength,
    description: 'Optional description of this workflow.',
  },
  enabled: {
    type: 'boolean',
    default: true,
    description: 'Enable automatic triggers. Paused workflows can still run manually.',
  },
  parallelism: {
    type: 'integer',
    minimum: 1,
    maximum: maxParallelism,
    default: defaultParallelism,
    description: 'Maximum number of steps that can run at once.',
  },
  schedule: {
    type: 'object',
    additionalProperties: false,
    required: ['cron', 'timeZone'],
    description: 'Start on a schedule. Choose a schedule or a Script event.',
    properties: {
      cron: {
        type: 'string',
        description: 'Five-field numeric cron expression, for example "0 2 * * *" for 02:00 every day.',
      },
      timeZone: { type: 'string', description: 'IANA time zone for this schedule, such as Europe/Paris or UTC.' },
    },
  },
  event: {
    type: 'object',
    additionalProperties: false,
    required: ['script', 'outcome'],
    description: 'Start when a Script finishes with the selected outcome.',
    properties: {
      script: reference('Source Script ID or unique name.'),
      outcome: {
        type: 'string',
        enum: Object.values(WorkflowEventOutcome),
        description: 'Script outcome that starts the workflow.',
      },
    },
  },
  stack: reference('Standalone Stack ID or unique name for the backup and deployment steps.'),
  backupPolicy: reference('ID or unique name of an enabled backup policy for this Stack.'),
  alerts: {
    type: 'object',
    additionalProperties: false,
    description: 'Choose a workflow alert rule for each final outcome.',
    properties: Object.fromEntries(
      outcomes.map((key) => [key, reference('Workflow alert rule ID or unique name for ' + key + '.')]),
    ),
  },
  start: position,
  steps: {
    type: 'array',
    minItems: 1,
    maxItems: maxSteps,
    items: step,
    description: 'Actions in dependency order. Each step contains exactly one action.',
  },
} satisfies Record<(typeof fields)[number], JSONSchema>;

export const workflowYamlSchema = {
  fileMatch: ['file:///workflow.yaml'],
  uri: 'inmemory://schema/citadel-workflow.json',
  schema: {
    title: 'Citadel workflow',
    type: 'object',
    additionalProperties: false,
    required: ['name', 'steps'],
    not: { required: ['schedule', 'event'] },
    properties,
  },
} satisfies SchemasSettings;
