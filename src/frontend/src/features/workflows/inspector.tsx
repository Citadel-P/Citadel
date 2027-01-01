import type { ReactNode } from 'react';
import { ArrowLeft, ArrowRight, Copy, Play, Trash2, Unlink } from 'lucide-react';
import { WorkflowCondition } from '@/api/generated/api.types';
import { SelectField } from '@/components/custom/common';
import { Button } from '@/components/ui/button';
import { SegmentedControl } from '@/components/ui/segmented-control';
import { Input } from '@/components/ui/input';
import {
  type Designer,
  canConnect,
  connect,
  disconnect,
  isLinear,
  remove,
  reorder,
  singleton,
  startId,
} from './designer';
import { registry } from './nodes';
import { describe, type Labels } from './steps';

export function Inspector({
  editor,
  labels,
  children,
  error,
}: {
  editor: Designer;
  labels: Labels;
  children: ReactNode;
  error?: string;
}) {
  const { selected, ordered, steps, update, configure, detached } = editor;
  const { targets } = labels;
  const { node, id } = selected;
  const startTitle = labels.trigger ?? 'Manual start';
  const { Icon, title } = node ? registry[node.kind] : { Icon: Play, title: startTitle };
  const index = ordered.indexOf(selected);
  const previous = steps.filter((s) => selected.inputs.includes(s.id));
  const linear = !detached.length && isLinear(ordered);
  const dependency = (step: typeof selected) => {
    const number = ordered.indexOf(step);
    return step.node
      ? (number > 0 ? number + '. ' : '') + registry[step.node.kind].title + ' · ' + describe(step.node, labels)
      : startTitle;
  };
  const available = steps.filter((s) => canConnect(steps, s.id, id));
  return (
    <div className="space-y-4">
      <div className="flex items-center gap-2 font-medium">
        <Icon className="size-4 text-primary" />
        {title}
        {index > 0 && <span className="ml-auto text-xs font-normal text-muted-foreground">Step {index}</span>}
      </div>
      {error && (
        <p role="alert" className="text-xs text-destructive">
          {error}
        </p>
      )}
      {!node && (
        <p>
          Start the workflow manually or configure a trigger. Add a branch from Start to run independent steps in
          parallel.
        </p>
      )}
      {node?.kind === 'Backup' && children}
      {(node?.kind === 'Deploy' || node?.kind === 'Health') && (
        <>
          <p className="break-words">
            {node.kind === 'Deploy'
              ? 'Apply the saved Stack configuration after a verified backup.'
              : 'Verify every deployed container within five minutes of deployment.'}
          </p>
          <div className="text-xs text-muted-foreground">Stack</div>
          <div className="break-words">{labels.stack}</div>
          {steps.some((s) => s.node?.kind === 'Backup') ? (
            <Button
              size="sm"
              type="button"
              variant="outline"
              onClick={() => editor.select(steps.find((s) => s.node?.kind === 'Backup')!.id)}>
              Configure backup
            </Button>
          ) : (
            <p>Add a Back up step to choose the Stack.</p>
          )}
        </>
      )}
      {node?.kind === 'Delay' && (
        <label htmlFor="workflow-delay" className="block space-y-1.5">
          <span>Delay in seconds</span>
          <Input
            id="workflow-delay"
            type="number"
            min={1}
            max={86400}
            value={node.seconds || ''}
            onChange={(e) => configure({ kind: 'Delay', seconds: Number(e.target.value) })}
          />
          <span className="text-xs text-muted-foreground">1 second to 24 hours</span>
        </label>
      )}
      {node?.kind === 'Script' && (
        <div className="space-y-1.5">
          <span>Script</span>
          <SelectField
            aria-label="Script"
            value={node.scriptId}
            options={targets.scriptOptions}
            selectableLabel={false}
            placeholder="Choose a Script"
            allLabel="Enabled Scripts"
            onChange={(scriptId) => configure({ kind: 'Script', scriptId })}
          />
          <p className="text-xs text-muted-foreground">Uses the saved code and default arguments.</p>
        </div>
      )}
      {node?.kind === 'Deployment' && (
        <div className="space-y-1.5">
          <span>Deployment</span>
          <SelectField
            aria-label="Deployment"
            value={node.deploymentId}
            options={targets.deploymentOptions}
            selectableLabel={false}
            placeholder="Choose a Deployment"
            allLabel="Deployments"
            onChange={(deploymentId) => configure({ kind: 'Deployment', deploymentId })}
          />
          <p className="text-xs text-muted-foreground">
            Applies the saved configuration. This action does not back up the Deployment.
          </p>
        </div>
      )}
      {node && (
        <>
          <div className="space-y-1.5 border-t pt-3">
            <span>Depends on</span>
            {previous.map((step) => (
              <div key={step.id} className="flex items-center gap-1">
                <Button
                  type="button"
                  className="h-auto min-w-0 flex-1 justify-start px-0 py-1 text-xs"
                  variant="link"
                  onClick={() => editor.select(step.id)}>
                  <span className="truncate" title={dependency(step)}>
                    {dependency(step)}
                  </span>
                </Button>
                <Button
                  type="button"
                  variant="ghost"
                  size="icon"
                  className="size-7 shrink-0"
                  aria-label={
                    previous.length === 1 ? 'Disconnect from previous step' : 'Disconnect from ' + dependency(step)
                  }
                  title="Disconnect from previous step"
                  onClick={() => update(disconnect(steps, step.id, id))}>
                  <Unlink />
                </Button>
              </div>
            ))}
            {!previous.length && <p className="text-xs text-muted-foreground">No connections yet</p>}
          </div>
          {!!available.length && (
            <div className="space-y-1.5">
              <span>Connect after</span>
              <SelectField
                aria-label="Connect after"
                value=""
                placeholder={
                  previous.length && previous[0].id !== startId ? 'Add dependency' : 'Choose a previous step'
                }
                allLabel="Available steps"
                selectableLabel={false}
                options={available.map((s) => ({
                  value: s.id,
                  label: dependency(s),
                }))}
                onChange={(source) => update(connect(steps, source, id))}
              />
            </div>
          )}
          {(!singleton(node.kind) || selected.condition !== 'Success') && (
            <div className="space-y-1.5">
              <span className="block">Run when</span>
              <SegmentedControl
                aria-label="Run when"
                value={selected.condition}
                options={[
                  { value: 'Success', label: 'On success' },
                  { value: 'Failure', label: 'On failure', disabled: !previous.length || previous[0].id === startId },
                  { value: 'Always', label: 'Always' },
                ]}
                onValueChange={(condition) => {
                  if (
                    condition === WorkflowCondition.Success ||
                    condition === WorkflowCondition.Failure ||
                    condition === WorkflowCondition.Always
                  )
                    update(steps.map((s) => (s === selected ? { ...s, condition } : s)));
                }}
              />
              <p className="text-xs text-muted-foreground">
                {selected.condition === 'Success'
                  ? 'Wait for all dependencies to succeed.'
                  : selected.condition === 'Failure'
                    ? 'Run if any direct dependency fails.'
                    : 'Wait for all dependencies, including failed and skipped steps.'}
              </p>
            </div>
          )}
          <div className="flex flex-wrap gap-1 border-t pt-3">
            <Button
              type="button"
              variant="outline"
              size="icon"
              title="Move earlier"
              aria-label={'Move ' + title + ' up'}
              disabled={!linear || index <= 1}
              onClick={() => update(reorder(steps, id, -1))}>
              <ArrowLeft />
            </Button>
            <Button
              type="button"
              variant="outline"
              size="icon"
              title="Move later"
              aria-label={'Move ' + title + ' down'}
              disabled={!linear || index === ordered.length - 1}
              onClick={() => update(reorder(steps, id, 1))}>
              <ArrowRight />
            </Button>
            {!singleton(node.kind) && (
              <Button
                type="button"
                variant="outline"
                size="icon"
                title="Duplicate step"
                aria-label={'Duplicate ' + title}
                disabled={steps.length >= 33}
                onClick={() => editor.duplicate()}>
                <Copy />
              </Button>
            )}
            <Button
              type="button"
              variant="ghost"
              size="icon"
              className="ml-auto text-destructive"
              title="Remove step"
              aria-label={'Remove ' + title}
              onClick={() => {
                update(remove(steps, id));
                editor.select(previous[0]?.id ?? startId);
              }}>
              <Trash2 />
            </Button>
          </div>
        </>
      )}
    </div>
  );
}
