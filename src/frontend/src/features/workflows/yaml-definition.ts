import type { TargetRefs, TargetCatalog } from './targets';
import { Document, LineCounter, Scalar, isMap, isNode, isScalar, isSeq, parseDocument } from 'yaml';
import {
  AlertType,
  WorkflowCondition,
  WorkflowEventOutcome,
  type WorkflowDefinitionView,
} from '@/api/generated/api.types';
import { checkCron, checkParallelism, validateName, validateDescription } from './config';
import { coordinateLimit, initialGraph } from './designer';
import { upstreamOutputs } from './bindings';
import {
  linearGraph,
  isStackAction,
  stepIssues,
  type Node,
  type WorkflowLink,
  registry,
  nodeTarget,
  inputTarget,
  inputOption,
  stepContracts,
  type ScriptOption,
  maxSteps,
  defaultParallelism,
} from './nodes';

export const maxYamlBytes = 64 * 1024;
const parseOptions = { prettyErrors: false, stringKeys: true, resolveKnownTags: false };
type Option = {
  platformId?: string;
  label: string;
  value: string;
  name?: string;
  type?: AlertType;
  stackId?: string;
  stackIds?: string[];
};
export type Catalog = Record<
  | 'platforms'
  | 'actionDeployments'
  | 'containers'
  | 'gitRepositories'
  | 'builds'
  | 'deployments'
  | 'stacks'
  | 'actionStacks'
  | 'policies'
  | 'rules',
  Option[]
> & {
  scripts: (ScriptOption & Option)[];
};
const alertTypes = {
  success: AlertType.WorkflowSucceeded,
  failure: AlertType.WorkflowFailed,
  cancellation: AlertType.WorkflowCancelled,
  unconfirmed: AlertType.WorkflowUnconfirmed,
};
export const outcomes = Object.keys(alertTypes) as (keyof typeof alertTypes)[];
export function rulesFor(rules: Option[], key: string, stack?: string | null) {
  return rules.filter(
    (rule) =>
      (!rule.type || rule.type === alertTypes[key as keyof typeof alertTypes]) &&
      (!rule.stackIds?.length || (!!stack && rule.stackIds.includes(stack))),
  );
}

export function policiesFor(policies: Option[], stack?: string | null) {
  return policies.filter((policy) => !policy.stackId || policy.stackId === stack);
}

// During completion a document can be syntactically incomplete. Only use
// scoped options once the selected Stack resolves unambiguously.
export function activeStack(source: string, catalog: Catalog) {
  if (source.length > maxYamlBytes) return;
  try {
    const stack = parseDocument(source, parseOptions).get('stack');
    return resolve(stack, 'stack', catalog.stacks);
  } catch {
    return;
  }
}

// Root stack and stackAction.stack use different permissions. Check the
// actual key location so indentation and partially edited values are safe.
export function stackSuggestions(source: string, line: number, catalog: Catalog) {
  const context = lifecycleContext(source, line);
  if (context?.catalog === 'actionStacks')
    return catalog.actionStacks.filter((s) => s.value !== activeStack(source, catalog));
  return catalog.stacks;
}
export function lifecycleContext(
  source: string,
  line: number,
): { catalog: TargetCatalog; platform?: unknown } | undefined {
  if (source.length > maxYamlBytes) return;
  try {
    const lines = new LineCounter();
    const doc = parseDocument(source, { ...parseOptions, lineCounter: lines });
    const steps = doc.get('steps', true);
    if (isSeq(steps)) {
      for (const step of steps.items.slice(0, maxSteps)) {
        for (const spec of specs) {
          if (spec.input !== 'lifecycle') continue;
          const action = isMap(step) && step.get(spec.yaml, true);
          if (!isMap(action)) continue;
          for (const { key } of action.items) {
            if (isScalar(key) && key.range && lines.linePos(key.range[0]).line === line) {
              if (key.value === spec.label.toLowerCase())
                return { catalog: spec.catalog, platform: action.get('platform') };
              if (key.value === 'platform' && spec.yaml === 'containerAction') return { catalog: 'platforms' };
            }
          }
        }
      }
    }
    return;
  } catch {
    return;
  }
}

// Read only the steps preceding this one. Parsing the partial document
// avoids suggesting the current ID or an ID inside a multiline description.
export function earlierSteps(previous: string, newStep: boolean): string[] {
  if (previous.length > maxYamlBytes) return [];
  try {
    const steps = parseDocument(previous, parseOptions).get('steps', true);
    if (!isSeq(steps) || steps.items.length > maxSteps) return [];
    return steps.items.slice(0, newStep ? undefined : -1).flatMap((step, i) => {
      if (!isMap(step)) return [];
      const id = step.get('id') ?? 'step-' + (i + 1);
      return typeof id === 'string' ? [id] : [];
    });
  } catch {
    return [];
  }
}

// In a flow list, replace only the ID being typed. Step IDs cannot
// contain commas or quotes, even when YAML needs quotes around a scalar.
export function dependencyCompletions(previous: string, newStep: boolean, typed: string, suffix: string) {
  const ids = earlierSteps(previous, newStep);
  if (!typed.startsWith('[')) {
    return ['[]', ...ids.map((id) => JSON.stringify([id]))].map((label) => ({ offset: 0, label, insertText: label }));
  }
  if (typed.includes(']')) return [];
  const parts = typed.slice(1).split(',');
  const partial = parts.pop()!.trimStart();
  const remaining = suffix.split(']', 1)[0].split(',').slice(1);
  const used = new Set([...parts, ...remaining].map((part) => part.trim().replace(/^['"]|['"]$/g, '')));
  return ids
    .filter((id) => !used.has(id))
    .map((id) => ({
      offset: typed.length - partial.length,
      label: id,
      insertText: JSON.stringify(id) + (suffix.includes(']') ? '' : ']'),
    }));
}

const specs = Object.values(registry);
export const actions = specs.map((s) => s.yaml);
export const fields = [
  'name',
  'description',
  'enabled',
  'parallelism',
  'schedule',
  'event',
  'stack',
  'backupPolicy',
  'alerts',
  'start',
  'steps',
] as const;

// Resource IDs survive renames. Comments only help readers, and cannot
// change the target of an action when a name is reused.
export function workflowYaml(def: WorkflowDefinitionView, catalog: Catalog, mode: 'editor' | 'activity' = 'editor') {
  // History separates metadata from execution settings and ignores canvas placement.
  const positions = mode === 'editor' ? def.positions : undefined;
  function reference(id: string | null | undefined, options: Option[]) {
    if (!id) return;
    const value = new Scalar(id);
    const label = options.find((o) => o.value === id)?.label;
    if (label) value.comment = ' ' + label.replace(/\s+/g, ' ').slice(0, 128);
    return value;
  }
  function action(node: Node) {
    if (node.kind === 'DeploymentAction')
      return {
        deploymentAction: {
          deployment: reference(node.deploymentId, catalog.actionDeployments) ?? '',
          action: node.action,
        },
      };
    if (node.kind === 'ContainerAction')
      return {
        containerAction: {
          platform: reference(node.platformId, catalog.platforms) ?? '',
          container: reference(node.containerId, catalog.containers) ?? '',
          action: node.action,
        },
      };
    if (node.kind === 'StackAction') {
      return {
        [registry.StackAction.yaml]: {
          stack: reference(node.stackId, catalog.actionStacks) ?? '',
          action: node.action,
        },
      };
    }
    const target = nodeTarget(node);
    if (target) return { [target.spec.yaml]: reference(target.id, catalog[target.spec.catalog]) ?? '' };
    return { [registry[node.kind].yaml]: node.kind === 'Delay' ? node.seconds : true };
  }
  const graph = def.graph?.length ? def.graph : linearGraph(def.nodes);
  const alerts = Object.fromEntries(outcomes.map((key) => [key, reference(def[`${key}RuleId`], catalog.rules)]));
  const doc = new Document(
    {
      ...(mode === 'editor' ? { name: def.name, description: def.description ?? undefined } : {}),
      enabled: def.enabled ?? true,
      parallelism: def.parallelism ?? defaultParallelism,
      schedule: def.schedule ?? undefined,
      event: def.event
        ? { script: reference(def.event.scriptId, catalog.scripts) ?? '', outcome: def.event.outcome }
        : undefined,
      stack: reference(def.stackId, catalog.stacks),
      backupPolicy: reference(def.backupPolicyId, catalog.policies),
      alerts: Object.values(alerts).some(Boolean) ? alerts : undefined,
      start: positions?.[0],
      steps: def.nodes.map((node, i) => ({
        id: graph[i].id,
        ...action(node),
        inputs: graph[i].inputs,
        needs: graph[i].needs,
        condition: graph[i].condition === WorkflowCondition.Success ? undefined : graph[i].condition,
        at: positions?.[i + 1],
      })),
    },
    { aliasDuplicateObjects: false },
  );
  function inline(path: (string | number)[]) {
    const node = doc.getIn(path, true);
    if (isSeq(node)) node.flow = true;
  }
  inline(['start']);
  def.nodes.forEach((_, i) => {
    inline(['steps', i, 'needs']);
    inline(['steps', i, 'at']);
  });
  return doc.toString({ lineWidth: 0 });
}

class UnknownFieldError extends Error {}

function object(value: unknown, allowed: readonly string[]): Record<string, unknown> {
  if (!value || typeof value !== 'object' || Object.getPrototypeOf(value) !== Object.prototype)
    throw new Error('Expected a mapping of fields.');
  for (const key of Object.keys(value))
    if (!allowed.includes(key)) throw new UnknownFieldError('Unknown field “' + key + '”.');
  return value as Record<string, unknown>;
}

function text(value: unknown, field: string) {
  if (typeof value !== 'string' || !value.trim()) throw new Error('Enter a nonempty string for ' + field + '.');
  return value;
}

function resolve(value: unknown, field: string, options: Option[]) {
  const name = text(value, field);
  if (options.some((o) => o.value === name)) return name;
  // A deleted target must never be rebound to a new resource named after its UUID.
  const uuid = /^[a-f\d]{8}-(?:[a-f\d]{4}-){3}[a-f\d]{12}$/i.test(name);
  const matches = uuid ? [] : options.filter((o) => o.label === name || o.name === name);
  if (matches.length > 1) throw new Error('Ambiguous ' + field + ' name. Use the resource ID.');
  if (!matches.length) throw new Error('Choose an available ' + field + ' by name or ID.');
  return matches[0].value;
}

function point(value: unknown) {
  if (value === undefined) return;
  if (
    !Array.isArray(value) ||
    value.length !== 2 ||
    value.some((n) => !Number.isInteger(n) || Math.abs(n) > coordinateLimit)
  )
    throw new Error('Use an [x, y] pair of whole numbers from −100,000 to 100,000.');
  return value as number[];
}

function readAction(step: Record<string, unknown>, catalog: Catalog): Node {
  const present = specs.filter((s) => Object.hasOwn(step, s.yaml));
  if (present.length !== 1) throw new Error('Choose exactly one action per step.');
  const spec = present[0];
  const value = step[spec.yaml];
  if (spec.input === 'lifecycle') {
    if (spec.yaml === 'deploymentAction') {
      const { deployment, action } = object(value, ['deployment', 'action']);
      if (!isStackAction(action)) throw new Error('Choose a Deployment action.');
      return {
        kind: 'DeploymentAction',
        deploymentId: resolve(deployment, 'Deployment', catalog.actionDeployments),
        action,
      };
    }
    if (spec.yaml === 'containerAction') {
      const { platform, container, action } = object(value, ['platform', 'container', 'action']);
      if (!isStackAction(action)) throw new Error('Choose a Container action.');
      const platformId = resolve(platform, 'Platform', catalog.platforms);
      const containerId = resolve(
        container,
        'Container',
        catalog.containers.filter((c) => c.platformId === platformId && c.value === container),
      );
      return { kind: 'ContainerAction', platformId, containerId, action };
    }
    const { stack, action } = object(value, ['stack', 'action']);
    if (!isStackAction(action)) throw new Error('Choose Start, Stop, Restart, Pause or Resume for the Stack action.');
    return { kind: 'StackAction', stackId: resolve(stack, 'Stack', catalog.actionStacks), action };
  }
  if (spec.input === 'target') return spec.select(resolve(value, spec.yaml, catalog[spec.catalog]));
  if (spec.input === 'seconds') {
    if (typeof value !== 'number') throw new Error('Specify a delay in seconds.');
    return { kind: 'Delay', seconds: value };
  }
  if (value !== true) throw new Error('Set ' + spec.yaml + ' to true to include this step.');
  return { ...spec.initial };
}

function readLink(step: Record<string, unknown>, graph: WorkflowLink[]): WorkflowLink {
  const i = graph.length;
  const id = step.id === undefined ? 'step-' + (i + 1) : text(step.id, 'id');
  const needs = step.needs === undefined ? (i ? [graph[i - 1].id] : []) : step.needs;
  if (!Array.isArray(needs) || !needs.every((v) => typeof v === 'string'))
    throw new Error('Use a list of step IDs for needs.');
  const condition = step.condition === undefined ? WorkflowCondition.Success : step.condition;
  if (
    condition !== WorkflowCondition.Success &&
    condition !== WorkflowCondition.Failure &&
    condition !== WorkflowCondition.Always
  )
    throw new Error('Choose Success, Failure or Always for condition.');
  return { id, needs, condition };
}

// Probe the exact mapping under the cursor. An input may have the same name
// as a resource key (for example "stack") and must take precedence there.
export function inputCompletions(source: string, line: number, prefix: string, catalog: Catalog) {
  const match = /^(\s+)(\w*)(?:(:[ \t]*)(.*))?$/.exec(prefix);
  if (!match || source.length > maxYamlBytes || !source.includes('inputs:')) return;
  const [, indent, key, separator] = match;
  const lines = source.split(/\r?\n/);
  const marker = '__citadel_input_cursor__';
  lines[line - 1] = indent + marker + ': null';
  try {
    const doc = parseDocument(lines.join('\n'), parseOptions);
    const steps = doc.get('steps', true);
    if (!isSeq(steps) || steps.items.length > maxSteps) return;
    const index = steps.items.findIndex((step) => {
      const inputs = isMap(step) && step.get('inputs', true);
      return isMap(inputs) && inputs.has(marker);
    });
    if (index < 0) return;
    const rows = doc.toJS({ maxAliasCount: 0 }).steps.slice(0, index + 1) as Record<string, unknown>[];
    const current = rows[index];
    const node = readAction(current, catalog);
    const declared = inputOption(node, catalog)?.contract?.inputs;
    if (!declared) return [];
    if (!separator) {
      return Object.entries(declared)
        .filter(([name]) => !Object.hasOwn(current.inputs as object, name))
        .map(([name, type]) => ({
          start: indent.length + 1,
          label: name,
          insertText: name + ': ',
          detail: registry[node.kind].title + ' input · ' + type,
        }));
    }
    if (!Object.hasOwn(declared, key)) return [];
    const graph: WorkflowLink[] = [];
    const nodes = rows.map((row) => {
      graph.push(readLink(row, graph));
      return readAction(row, catalog);
    });
    return upstreamOutputs(nodes, graph, index, stepContracts(nodes, catalog))
      .filter((source) => source.type === declared[key])
      .map(({ value, id, field, type }) => ({
        start: indent.length + key.length + separator.length + 1,
        label: id + ' · ' + field,
        insertText: value,
        filterText: value,
        detail: 'Step output · ' + type,
      }));
  } catch {
    return [];
  }
}

export type YamlTargets = {
  stacks: boolean;
  refs: TargetRefs;
  rules: boolean;
};

export function yamlDocument(draft: WorkflowDefinitionView, catalog: Catalog, edits?: string) {
  const initial = workflowYaml(draft, catalog);
  const source = edits ?? initial;
  return { initial, source, catalog, dirty: edits !== undefined, ...readWorkflowYaml(source, draft, catalog) };
}

export function readWorkflowYaml(
  source: string,
  draft: WorkflowDefinitionView,
  catalog: Catalog,
): { targets?: YamlTargets } & (
  | { definition: WorkflowDefinitionView; issue?: never }
  | { issue: { lineNumber?: number; message: string }; definition?: never }
) {
  let targets: YamlTargets | undefined;
  const lines = new LineCounter();
  let lineNumber = 1;
  try {
    if (source.length > maxYamlBytes || new TextEncoder().encode(source).length > maxYamlBytes)
      throw new Error('Workflow YAML is limited to 64 KiB.');
    const doc = parseDocument(source, { ...parseOptions, lineCounter: lines });
    const error = doc.errors[0] ?? doc.warnings[0];
    if (error) return { issue: { lineNumber: lines.linePos(error.pos[0]).line, message: error.message } };
    if (doc.directives.yaml.version !== '1.2') throw new Error('Use YAML 1.2 for workflows.');
    function mark(...path: (string | number)[]) {
      const node = doc.getIn(path, true);
      lineNumber = isNode(node) && node.range ? lines.linePos(node.range[0]).line : 1;
    }
    const root = object(doc.toJS({ maxAliasCount: 0 }), fields);
    // Inspect actual YAML keys before validation so newly typed or imported
    // references can resolve even while their values are still incomplete.
    const steps = Array.isArray(root.steps) ? root.steps.slice(0, maxSteps) : [];
    const includes = (key: string) => steps.some((step) => step && Object.hasOwn(step, key));
    const refs: TargetRefs = {};
    function collect(key: TargetCatalog, value: unknown) {
      if (typeof value === 'string' && value.trim() && value.length <= 256) {
        const list = (refs[key] ??= []);
        if (!list.includes(value.trim())) list.push(value.trim());
      }
    }
    if (root.event && typeof root.event === 'object' && 'script' in root.event) collect('scripts', root.event.script);
    for (const step of steps) {
      if (!step || typeof step !== 'object') continue;
      for (const spec of specs) {
        if (spec.input === 'target') collect(spec.catalog, step[spec.yaml]);
        if (spec.input === 'lifecycle') {
          const action = step[spec.yaml];
          collect(spec.catalog, action?.[spec.label.toLowerCase()]);
          if (spec.yaml === 'containerAction') collect('platforms', action?.platform);
        }
      }
    }
    targets = {
      refs,
      stacks: root.stack !== undefined || root.backupPolicy !== undefined || includes(registry.Backup.yaml),
      rules: root.alerts !== undefined,
    };
    mark('name');
    const name = text(root.name, 'name');
    const nameError = draft.version > 0 && name === draft.name ? null : validateName(name);
    if (nameError) throw new Error(nameError);
    const def: WorkflowDefinitionView = { id: draft.id, version: draft.version, name, nodes: [] };
    mark('description');
    if (root.description !== undefined) {
      if (typeof root.description !== 'string') throw new Error('Enter a description as text.');
      const issue = validateDescription(root.description);
      if (issue) throw new Error(issue);
      def.description = root.description;
    }
    mark('parallelism');
    const parallelism = root.parallelism === undefined ? defaultParallelism : root.parallelism;
    if (typeof parallelism !== 'number' || checkParallelism(parallelism))
      throw new Error('Choose a whole number from 1 to 8 for parallelism.');
    def.parallelism = parallelism;
    mark('enabled');
    if (root.enabled !== undefined && typeof root.enabled !== 'boolean')
      throw new Error('Set enabled to true or false.');
    def.enabled = root.enabled ?? true;
    mark('schedule');
    if (root.schedule !== undefined) {
      if (root.event !== undefined) throw new Error('Choose a schedule or a Script event.');
      const schedule = object(root.schedule, ['cron', 'timeZone']);
      mark('schedule', 'cron');
      const cron = text(schedule.cron, 'cron').trim();
      const issue = checkCron(cron);
      if (issue) throw new Error(issue);
      mark('schedule', 'timeZone');
      const timeZone = text(schedule.timeZone, 'timeZone');
      try {
        if (/^[+-]/.test(timeZone)) throw new Error();
        new Intl.DateTimeFormat('en', { timeZone });
      } catch {
        throw new Error('Choose an IANA time zone such as Europe/Paris or UTC.');
      }
      def.schedule = { cron, timeZone };
    }
    mark('event');
    if (root.event !== undefined) {
      const event = object(root.event, ['script', 'outcome']);
      if (event.outcome !== WorkflowEventOutcome.Succeeded && event.outcome !== WorkflowEventOutcome.Failed)
        throw new Error('Choose Succeeded or Failed as the Script event outcome.');
      def.event = { scriptId: resolve(event.script, 'script', catalog.scripts), outcome: event.outcome };
    }
    mark('steps');
    if (!Array.isArray(root.steps) || !root.steps.length || root.steps.length > maxSteps)
      throw new Error('Include 1–32 steps.');
    const graph: WorkflowLink[] = [];
    mark('start');
    const points = [point(root.start)];
    for (const [i, value] of root.steps.entries()) {
      mark('steps', i);
      const step = object(value, ['id', 'needs', 'condition', 'at', 'inputs', ...actions]);
      const link = readLink(step, graph);
      const node = readAction(step, catalog);
      if (step.inputs !== undefined) {
        mark('steps', i, 'inputs');
        if (!inputTarget(node)) throw new Error('This step does not accept inputs.');
        if (!isMap(doc.getIn(['steps', i, 'inputs'], true))) throw new Error('Provide a mapping of step inputs.');
        const inputs = step.inputs as Record<string, unknown>;
        if (Object.keys(inputs).length) link.inputs = inputs;
      }
      graph.push(link);
      points.push(point(step.at));
      def.nodes.push(node);
    }
    if (def.nodes.some((node) => node.kind === 'Backup')) {
      mark('stack');
      def.stackId = resolve(root.stack, 'stack', catalog.stacks);
      mark('backupPolicy');
      def.backupPolicyId = resolve(root.backupPolicy, 'backup policy', policiesFor(catalog.policies, def.stackId));
    } else if (root.stack !== undefined || root.backupPolicy !== undefined) {
      mark('stack');
      throw new Error('Add a backup step or remove stack and backupPolicy.');
    }
    const issues = stepIssues(
      def.nodes,
      undefined,
      graph,
      def.parallelism,
      def.stackId,
      stepContracts(def.nodes, catalog),
    );
    const index = issues.findIndex(Boolean);
    if (index >= 0) {
      if (graph[index].inputs) mark('steps', index, 'inputs');
      else mark('steps', index);
      throw new Error(issues[index]);
    }
    if (root.alerts !== undefined) {
      mark('alerts');
      const alerts = object(root.alerts, outcomes);
      for (const key of outcomes) {
        if (alerts[key] === undefined) continue;
        mark('alerts', key);
        def[`${key}RuleId`] = resolve(alerts[key], 'alert rule', rulesFor(catalog.rules, key, def.stackId));
      }
    }
    def.graph = graph;
    def.positions = initialGraph(def.nodes, points, undefined, graph).map(({ position }) => [position.x, position.y]);
    return { definition: def, targets };
  } catch (error) {
    // The schema marks unknown keys at their exact range. Block Apply
    // without adding a second marker on the containing mapping.
    if (error instanceof UnknownFieldError) return { targets, issue: { message: error.message } };
    return {
      targets,
      issue: { lineNumber, message: error instanceof Error ? error.message : 'Invalid workflow YAML.' },
    };
  }
}
