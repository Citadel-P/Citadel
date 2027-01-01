import type { WorkflowActivitySnapshot, WorkflowDefinitionView } from '@/api/generated/api.types';
import { ActivityConfiguration } from '@/components/custom/activity-configuration';
import { workflowYaml } from './yaml-definition';

type Props = {
  event: 'WorkflowCreated' | 'WorkflowUpdated' | 'WorkflowDeleted';
  snapshot: WorkflowActivitySnapshot;
};

export default function WorkflowActivity({ event, snapshot }: Props) {
  const { definition, previous, references, layoutChanged } = snapshot;
  // Both revisions use the same event-time labels. Current catalogs may be
  // unavailable or point to a different resource with the same name.
  const options = (kind: string) =>
    references.flatMap((r) => (r.kind === kind && r.name ? [{ value: r.id, label: r.name }] : []));
  const catalog = {
    stacks: options('Stack'),
    platforms: options('Platform'),
    containers: [],
    actionDeployments: options('Deployment'),
    actionStacks: options('Stack'),
    policies: options('BackupPolicy'),
    scripts: options('Script'),
    gitRepositories: options('GitRepository'),
    builds: options('Build'),
    deployments: options('Deployment'),
    rules: options('AlertRule'),
  };
  const tags = new Map(options('Tag').map(({ value, label }) => [value, label]));
  function settings(d: WorkflowDefinitionView) {
    return {
      name: d.name,
      description: d.description ?? undefined,
      tags: d.tagIds?.map((id) => tags.get(id) ?? id) ?? [],
      yaml: workflowYaml(d, catalog, 'activity'),
    };
  }
  const value = settings(definition);
  const before = previous ? settings(previous) : undefined;
  const layoutOnly = previous && layoutChanged && JSON.stringify(before) === JSON.stringify(value);
  return (
    <div className="min-w-0 space-y-3">
      {layoutOnly && <p className="text-sm text-muted-foreground">Layout updated</p>}
      <ActivityConfiguration
        kind="workflow"
        value={value}
        previous={before}
        title={
          event === 'WorkflowCreated'
            ? 'Initial configuration'
            : event === 'WorkflowDeleted'
              ? 'Deleted configuration'
              : 'Saved configuration'
        }
      />
    </div>
  );
}
