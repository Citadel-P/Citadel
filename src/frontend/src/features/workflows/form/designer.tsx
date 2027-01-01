import { lazy, Suspense, useRef, useState } from 'react';
import { CircleAlert, CodeXml } from 'lucide-react';
import type { WorkflowDefinitionView, StartWorkflowInput } from '@/api/generated/api.types';
import { Button } from '@/components/ui/button';
import { ConfirmDialog } from '@/components/custom/confirm-delete-dialog';
import { SegmentedControl } from '@/components/ui/segmented-control';
import { ResourceReadError } from '@/components/custom/resource-read-error';
import Loader from '@/components/ui/loader';
import { CitadelIcons } from '@/lib/icons';
import type { FieldChange } from '@/components/custom/form-builder';
import type { WorkflowFields } from '../config';
import { useDesigner } from '../designer';
import { Inspector } from '../inspector';
import { WorkflowAlerts } from '../alerts';
import { StackFields, option } from '../settings';
import { workflowFields, type WorkflowFormState } from './useWorkflowForm';
const Canvas = lazy(() => import('../canvas').then((m) => ({ default: m.Canvas })));
const WorkflowYaml = lazy(() => import('../yaml').then((m) => ({ default: m.WorkflowYaml })));

export function DesignerField({ state, set }: { state: WorkflowFormState; set: FieldChange<WorkflowFields> }) {
  const {
    config,
    details,
    targets,
    nodeTargets,
    alerts,
    definitions,
    settings,
    input,
    draft,
    busy,
    yaml,
    setYaml,
    yamlDirty,
    setYamlDirty,
    errors,
    invalidStep,
    stepNumber,
    stale,
  } = state;
  const { stack, policy, candidates } = details;
  const { stackList, policyList } = targets;
  const editor = useDesigner(config.steps, (steps) => set({ steps }));
  const inspector = useRef<HTMLElement>(null);
  const focusInspector = useRef(false);
  const [discardYaml, setDiscardYaml] = useState(false);
  function change(patch: Partial<StartWorkflowInput>) {
    const rules = { ...config.rules };
    for (const key of Object.keys(rules) as (keyof typeof rules)[]) if (key in patch) rules[key] = patch[key] ?? null;
    set({ rules });
  }
  function reviewed(stackId?: string | null, backupPolicyId?: string | null) {
    return {
      stackId: stackId ?? '',
      backupPolicyId: backupPolicyId ?? '',
      stackVersion:
        stackId === settings?.stackId
          ? settings?.stackVersion
          : (stackList.find((s) => s.id === stackId)?.rowVersion ?? 0),
      backupPolicyVersion:
        backupPolicyId === settings?.backupPolicyId
          ? settings?.backupPolicyVersion
          : (policyList.find((p) => p.id === backupPolicyId)?.rowVersion ?? 0),
    };
  }
  function chooseBackup(stackId: string, backupPolicyId = '') {
    const steps = config.steps.map((s) =>
      s.node?.kind === 'Backup' ? { ...s, backup: { stackId, backupPolicyId } } : s,
    );
    set({ steps, reviewed: reviewed(stackId, backupPolicyId) });
  }
  function applyYaml(next: WorkflowDefinitionView) {
    set({ ...workflowFields(next), tagIds: config.tagIds, reviewed: reviewed(next.stackId, next.backupPolicyId) });
    editor.clearHistory();
    setYamlDirty(false);
    setYaml(false);
  }
  const labels = {
    trigger:
      config.trigger === 'Manual' || !config.enabled
        ? undefined
        : config.trigger === 'Event'
          ? 'Script event or manual'
          : 'Schedule or manual',
    targets: nodeTargets,
    stack: stack?.name ?? 'Choose a Stack',
    policy: policy?.name ?? 'Choose a policy',
  };
  return (
    <>
      <div className="mb-2 flex flex-wrap items-center gap-2 text-xs text-muted-foreground">
        <span>{editor.nodes.length} / 32 steps</span>
        <span role="status" className={state.problem ? 'text-destructive' : undefined}>
          {state.disabledReason ??
            details.issue ??
            (state.needsStack
              ? 'Live file backups may be inconsistent. There is no automatic rollback.'
              : 'Independent steps can run together.')}
        </span>
        {state.needsStack && state.changed && (
          <Button
            type="button"
            size="sm"
            variant="ghost"
            disabled={busy || yamlDirty}
            onClick={async () => {
              const reviewed = await state.refresh();
              if (reviewed) set({ reviewed });
            }}>
            Refresh settings
          </Button>
        )}
        {invalidStep && !stale && !yamlDirty && (
          <Button
            type="button"
            variant="ghost"
            size="sm"
            disabled={busy}
            className="text-destructive"
            onClick={() => {
              setYaml(false);
              focusInspector.current = !inspector.current;
              editor.select(invalidStep.id);
              inspector.current?.focus();
            }}>
            <CircleAlert />
            {stepNumber > 0 ? 'Review step ' + stepNumber : 'Review detached step'}
          </Button>
        )}
      </div>
      <div className="space-y-2 text-sm">
        <SegmentedControl
          aria-label="Editor mode"
          value={yaml ? 'yaml' : 'visual'}
          disabled={busy}
          onValueChange={(value) => {
            if (yamlDirty && value === 'visual') setDiscardYaml(true);
            else setYaml(value === 'yaml');
          }}
          options={[
            {
              value: 'visual',
              label: (
                <>
                  <CitadelIcons.Workflow className="mr-1.5 size-3.5" />
                  Visual
                </>
              ),
            },
            {
              value: 'yaml',
              label: (
                <>
                  <CodeXml className="mr-1.5 size-3.5" />
                  YAML
                </>
              ),
              disabled: !!editor.detached.length,
              title: editor.detached.length ? 'Connect or remove detached steps first.' : undefined,
            },
          ]}
        />
        {yaml ? (
          <div inert={busy}>
            <Suspense fallback={<Loader />}>
              <WorkflowYaml
                definition={draft}
                catalog={{
                  scripts: nodeTargets.scriptOptions,
                  deployments: nodeTargets.deploymentOptions,
                  stacks: candidates.map(option),
                  policies: policyList
                    .filter(
                      (p) => p.capabilities?.canExecute && p.enabled && !p.archivedAt && p.source.$type === 'Stack',
                    )
                    .map((p) => ({
                      ...option(p),
                      stackId: p.source.$type === 'Stack' ? p.source.stackId : undefined,
                    })),
                  rules: alerts.catalog.map((rule) => ({
                    ...option(rule),
                    type: rule.type,
                    stackIds: rule.stackIds,
                  })),
                }}
                onApply={applyYaml}
                onDirtyChange={setYamlDirty}
              />
            </Suspense>
          </div>
        ) : (
          <div
            inert={busy}
            className="flex overflow-hidden rounded-lg border min-h-[min(64vh,640px)] flex-col lg:flex-row">
            <Suspense fallback={<Loader />}>
              <Canvas editor={editor} labels={labels} errors={errors} />
            </Suspense>
            <aside
              ref={(element) => {
                inspector.current = element;
                if (element && focusInspector.current) {
                  focusInspector.current = false;
                  element.focus();
                }
              }}
              tabIndex={-1}
              aria-label="Step settings"
              className="min-w-0 space-y-4 border-t p-4 focus-visible:outline-2 focus-visible:-outline-offset-2 focus-visible:outline-ring lg:w-72 lg:shrink-0 lg:border-l lg:border-t-0">
              <Inspector editor={editor} labels={labels} error={errors.get(editor.selected.id)}>
                <StackFields input={input} settings={details} targets={targets} chooseBackup={chooseBackup} />
              </Inspector>
              <WorkflowAlerts alerts={alerts} change={change} />
              {definitions.isError && (
                <ResourceReadError
                  error={definitions.error}
                  refetch={definitions.refetch}
                  isFetching={definitions.isFetching}
                />
              )}
              {nodeTargets.failed && (
                <ResourceReadError
                  error={nodeTargets.failed.error}
                  refetch={nodeTargets.failed.refetch}
                  isFetching={nodeTargets.failed.isFetching}
                />
              )}
            </aside>
          </div>
        )}
      </div>
      <ConfirmDialog
        open={discardYaml}
        title="Discard YAML changes?"
        description="The visual draft will keep the settings from before these YAML edits."
        confirmLabel="Discard"
        onOpenChange={setDiscardYaml}
        onConfirm={() => {
          setYamlDirty(false);
          setYaml(false);
          setDiscardYaml(false);
        }}
      />
    </>
  );
}
