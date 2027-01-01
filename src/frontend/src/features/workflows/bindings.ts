import type { ScriptContractSummary, WorkflowStepOutput } from '@/api/generated/api.types';
import { workflowOutputFields } from '@/api/generated/foundation-api';
import { parameterValueError } from '@/lib/parameters';
import type { Node, WorkflowLink } from './nodes';

// Both the visual editor and YAML resolve authorized targets in graph order.
export type StepContracts = readonly (ScriptContractSummary | null | undefined)[];

// A new node or a changed wire type must agree with the generated binding catalog.
type OutputType<T> = T extends number
  ? 'number'
  : T extends string[]
    ? 'string[]'
    : T extends boolean
      ? 'boolean'
      : T extends string
        ? 'string'
        : never;
type OutputFields<T> = { [F in Exclude<keyof T, 'kind' | 'outputs'>]-?: OutputType<NonNullable<T[F]>> };
const fields: { [K in Node['kind']]: OutputFields<Extract<WorkflowStepOutput, { kind: K }>> } = workflowOutputFields;

export function outputReference(value: unknown) {
  if (typeof value !== 'string') return;
  const match = /^\$\{\{\s*steps\.([\w-]{1,64})\.outputs\.([A-Za-z]\w{0,63})\s*\}\}$/.exec(value);
  if (match) return { id: match[1], field: match[2] };
}

// File order alone never establishes a dependency. Traverse links backwards
// so parallel siblings cannot supply a value until their branches join.
export function upstreamOutputs(nodes: Node[], graph: WorkflowLink[], index: number, contracts: StepContracts) {
  const sources = new Set(graph[index]?.needs);
  // A failure or always-run edge can cross a skipped or failed producer.
  // Leave those sources selectable, but never assume their results exist.
  const required = new Set(graph[index]?.condition === 'Success' ? graph[index].needs : []);
  const choices = [];
  for (let i = index - 1; i >= 0; i--) {
    const { id, needs, condition } = graph[i];
    if (!sources.has(id)) continue;
    needs.forEach((parent) => sources.add(parent));
    if (required.has(id) && condition === 'Success') needs.forEach((parent) => required.add(parent));
    const node = nodes[i];
    const outputs = { ...fields[node.kind], ...contracts[i]?.outputs };
    for (const [field, type] of Object.entries(outputs)) {
      choices.push({
        id,
        index: i,
        field,
        type,
        required: required.has(id),
        value: '${{ steps.' + id + '.outputs.' + field + ' }}',
      });
    }
  }
  return choices;
}

// Derive references from the current visual draft. Never feed an inferred
// value back into the explicit choices when another input is edited.
export function matchStepInputs(
  nodes: Node[],
  graph: WorkflowLink[],
  index: number,
  contracts: StepContracts,
  useDefaults: string[],
) {
  const link = graph[index];
  const declared = contracts[index]?.inputs;
  const ambiguous: string[] = [];
  if (!declared || !link.needs.length || link.condition !== 'Success') return { link, ambiguous };
  const inputs = { ...link.inputs };
  const seen = new Set<string>();
  for (const { field, type, value, required } of upstreamOutputs(nodes, graph, index, contracts)) {
    if (declared[field] !== type || Object.hasOwn(link.inputs ?? {}, field) || useDefaults.includes(field)) continue;
    if (seen.has(field)) {
      delete inputs[field];
      if (!ambiguous.includes(field)) ambiguous.push(field);
    } else {
      seen.add(field);
      if (required) inputs[field] = value;
    }
  }
  return { link: Object.keys(inputs).length ? { ...link, inputs } : link, ambiguous };
}

const encoder = new TextEncoder();
export function inputBytes(step: WorkflowLink) {
  return step.inputs ? encoder.encode(JSON.stringify(step.inputs)).length : 0;
}

export function bindingIssue(nodes: Node[], graph: WorkflowLink[], index: number, contracts: StepContracts) {
  const inputs = graph[index].inputs ?? {};
  const contract = contracts[index];
  const declared = contract?.inputs ?? {};
  for (const name of Object.keys(inputs)) {
    if (!Object.hasOwn(declared, name)) return 'This step does not declare input “' + name + '”.';
  }
  let sources: ReturnType<typeof upstreamOutputs> | undefined;
  for (const [name, type] of Object.entries(declared)) {
    if (!Object.hasOwn(inputs, name)) {
      if (!contract?.defaults?.includes(name)) return 'Provide a value for “' + name + '”.';
      continue;
    }
    const value = inputs[name];
    const ref = outputReference(value);
    if (ref) {
      sources ??= upstreamOutputs(nodes, graph, index, contracts);
      const field = sources.find((s) => s.id === ref.id && s.field === ref.field);
      if (!field) return 'Choose an output from a connected upstream step for “' + name + '”.';
      if (field.type !== type) return 'Input “' + name + '” requires ' + type + '. This output is ' + field.type + '.';
    } else if (typeof value === 'string' && value.includes('${{')) {
      return 'Use a single output reference as the entire value for “' + name + '”.';
    } else {
      const error = parameterValueError(type, value);
      if (error) return 'Input “' + name + '” · ' + error;
    }
  }
}
