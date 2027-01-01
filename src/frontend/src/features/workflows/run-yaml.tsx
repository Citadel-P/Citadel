import { useMemo } from 'react';
import type { WorkflowDefinitionView } from '@/api/generated/api.types';
import { MonacoEditor } from '@/lib/monaco';
import { workflowYaml } from './yaml-definition';

export default function RunYaml({ definition, expanded }: { definition: WorkflowDefinitionView; expanded: boolean }) {
  // Current catalog names and draft text may have changed since this run.
  const source = useMemo(
    () =>
      workflowYaml(definition, {
        stacks: [],
        platforms: [],
        containers: [],
        actionDeployments: [],
        actionStacks: [],
        scripts: [],
        gitRepositories: [],
        builds: [],
        deployments: [],
        policies: [],
        rules: [],
      }),
    [definition],
  );
  return (
    <div className={expanded ? 'h-[calc(100dvh-11rem)] min-h-80' : 'h-[55dvh] min-h-64'}>
      <MonacoEditor
        language="yaml"
        filename="workflow-run.yaml"
        readOnly
        folding
        fillHeight
        value={source}
        options={{ ariaLabel: 'Executed workflow YAML' }}
      />
    </div>
  );
}
