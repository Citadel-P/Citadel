import { lazy, Suspense, useRef, useState, useContext } from 'react';
import { CircleAlert, CodeXml, Maximize2, Minimize2 } from 'lucide-react';
import type { WorkflowDefinitionView, StartWorkflowInput } from '@/api/generated/api.types';
import { Button } from '@/components/ui/button';
import type { yamlDocument } from '../yaml-definition';
import { SegmentedControl } from '@/components/ui/segmented-control';
import { ResourceReadError } from '@/components/custom/resource-read-error';
import Loader from '@/components/ui/loader';
import { CitadelIcons } from '@/lib/icons';
import { cn } from '@/lib/utils';
import { Dialog, DialogContent, DialogTitle } from '@/components/ui/dialog';
import { FormSaveControl, type FieldChange } from '@/components/custom/form-builder';
import type { WorkflowFields } from '../config';
import { maxSteps } from '../nodes';
import { useDesigner } from '../designer';
import { Inspector } from '../inspector';
import { WorkflowAlerts } from '../alerts';
import { StackFields } from '../settings';
import { workflowFields, type WorkflowFormState } from './useWorkflowForm';
const Canvas = lazy(() => import('../canvas').then((m) => ({ default: m.Canvas })));
const WorkflowYaml = lazy(() => import('../yaml').then((m) => ({ default: m.WorkflowYaml })));

export function DesignerField({
  state,
  set,
  document,
}: {
  state: WorkflowFormState;
  set: FieldChange<WorkflowFields>;
  document?: ReturnType<typeof yamlDocument>;
}) {
  const {
    config,
    details,
    nodeTargets,
    alerts,
    definitions,
    busy,
    yaml,
    setYaml,
    yamlDirty,
    errors,
    invalidStep,
    stepNumber,
    stale,
  } = state;
  const { stack, policy, review } = details;
  const editor = useDesigner(state.editor, (steps) => set({ steps }));
  const [expanded, setExpanded] = useState(false);
  const save = useContext(FormSaveControl);
  const expandButton = useRef<HTMLButtonElement>(null);
  const inspector = useRef<HTMLElement>(null);
  const focusInspector = useRef(false);
  function change(patch: Partial<StartWorkflowInput>) {
    const rules = { ...config.rules };
    for (const key of Object.keys(rules) as (keyof typeof rules)[]) if (key in patch) rules[key] = patch[key] ?? null;
    set({ rules });
  }
  function chooseBackup(stackId: string, backupPolicyId = '') {
    const steps = config.steps.map((s) =>
      s.node?.kind === 'Backup' ? { ...s, backup: { stackId, backupPolicyId } } : s,
    );
    set({ steps, reviewed: review(stackId, backupPolicyId) });
  }
  function applyYaml(next: WorkflowDefinitionView) {
    set({
      ...workflowFields(next),
      yamlSource: undefined,
      tagIds: config.tagIds,
      reviewed: review(next.stackId, next.backupPolicyId),
    });
    editor.clearHistory();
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
  const message =
    !yamlDirty && !state.emptyDesigner && (stale ? state.disabledReason : (state.problem ?? details.issue));
  const content = (
    <div className={cn('flex min-w-0 flex-col gap-2 text-sm', expanded && 'h-full min-h-0')}>
      <div className="flex shrink-0 flex-wrap items-center gap-2">
        {expanded && <DialogTitle className="mr-2 truncate">{config.name || 'Workflow designer'}</DialogTitle>}
        <SegmentedControl
          aria-label="Editor mode"
          value={yaml ? 'yaml' : 'visual'}
          disabled={busy}
          onValueChange={(value) => {
            if (value === 'visual' && yamlDirty) {
              if (document?.definition) applyYaml(document.definition);
            } else setYaml(value === 'yaml');
          }}
          options={[
            {
              value: 'visual',
              disabled: yamlDirty && !document?.definition,
              title:
                yamlDirty && !document?.definition
                  ? 'Fix the YAML errors or reset the form to switch to Visual.'
                  : undefined,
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
        <span className="text-xs text-muted-foreground">
          {editor.nodes.length} / {maxSteps} steps
        </span>
        <div className="ml-auto flex items-center gap-2">
          {expanded && save}
          <Button
            type="button"
            ref={expandButton}
            size="icon-sm"
            variant="ghost"
            title={expanded ? 'Collapse editor' : 'Expand editor'}
            aria-label={expanded ? 'Collapse editor' : 'Expand editor'}
            onClick={() => setExpanded(!expanded)}>
            {expanded ? <Minimize2 /> : <Maximize2 />}
          </Button>
        </div>
      </div>
      {(message || (state.needsStack && details.changed) || invalidStep) && !yamlDirty && (
        <div className="flex shrink-0 flex-wrap items-center gap-2 text-xs text-muted-foreground">
          {message && (
            <span role="status" className={state.problem ? 'text-destructive' : undefined}>
              {message}
            </span>
          )}
          {state.needsStack && details.changed && (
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
      )}
      {document ? (
        <div inert={busy} className={expanded ? 'flex min-h-0 flex-1 flex-col overflow-y-auto' : undefined}>
          <Suspense fallback={<Loader />}>
            <WorkflowYaml
              expanded={expanded}
              document={document}
              onApply={applyYaml}
              onChange={(yamlSource) => {
                setYaml(true);
                set({ yamlSource });
              }}
              onTargets={state.setYamlTargets}
            />
          </Suspense>
        </div>
      ) : (
        <div
          inert={busy}
          className={cn(
            'relative flex min-h-0 overflow-hidden rounded-lg border',
            expanded ? 'flex-1' : 'h-[clamp(28rem,62dvh,42rem)]',
          )}>
          <Suspense fallback={<Loader />}>
            <Canvas editor={editor} labels={labels} errors={errors} />
          </Suspense>
          {editor.inspecting && (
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
              className="z-10 w-76 max-w-full shrink-0 space-y-4 overflow-y-auto overscroll-contain border-l bg-card p-4 focus-visible:outline-2 focus-visible:-outline-offset-2 focus-visible:outline-ring max-lg:absolute max-lg:inset-y-0 max-lg:right-0 max-lg:shadow-lg">
              <Inspector editor={editor} labels={labels} error={errors.get(editor.selected.id)}>
                <StackFields settings={details} chooseBackup={chooseBackup} />
                <p className="text-xs leading-relaxed text-muted-foreground">
                  Live file backups may be inconsistent. There is no automatic rollback.
                </p>
              </Inspector>
            </aside>
          )}
        </div>
      )}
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
    </div>
  );
  return (
    <>
      {expanded ? (
        <Dialog open onOpenChange={setExpanded}>
          <DialogContent
            showCloseButton={false}
            aria-describedby={undefined}
            onCloseAutoFocus={(event) => {
              event.preventDefault();
              expandButton.current?.focus();
            }}
            className="flex h-dvh max-h-dvh max-w-full flex-col rounded-none border-0 bg-background p-3 sm:max-w-full">
            {content}
          </DialogContent>
        </Dialog>
      ) : (
        content
      )}
      {!yaml && (
        <div inert={busy} className="mt-3 text-sm">
          <WorkflowAlerts alerts={alerts} change={change} />
        </div>
      )}
    </>
  );
}
