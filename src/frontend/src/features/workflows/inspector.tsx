import type { ReactNode } from 'react';
import { Link } from 'react-router';
import { ExternalLink, ArrowLeft, ArrowRight, Copy, Ellipsis, Play, Trash2, Unlink, X } from 'lucide-react';
import { WorkflowCondition } from '@/api/generated/api.types';
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuTrigger,
} from '@/components/ui/dropdown-menu';
import { SelectField } from '@/components/custom/common';
import { Button } from '@/components/ui/button';
import { SegmentedControl } from '@/components/ui/segmented-control';
import { Input } from '@/components/ui/input';
import { type Designer, canConnect, connect, disconnect, isLinear, remove, reorder, startId } from './designer';
import {
  registry,
  singleton,
  describe,
  nodeTarget,
  inputOption,
  type ScriptOption,
  nodeTitle,
  stackActions,
  isStackAction,
  isLifecycle,
  lifecycleKinds,
  maxDelay,
  maxSteps,
  type Labels,
} from './nodes';
import { TargetField } from './target-field';
import { StepPicker } from './step-picker';
import { StepInputs } from './step-inputs';

function ScriptInputsHelp({ script }: { script: ScriptOption }) {
  return (
    <div className="space-y-1.5">
      <span className="font-medium">Inputs</span>
      <p className="text-xs text-muted-foreground">
        This Script has no configured inputs.{' '}
        {script.canWrite ? (
          <>Configure and save inputs in the Script to use values from earlier steps.</>
        ) : (
          'Ask a Script editor to configure inputs before linking step outputs.'
        )}
      </p>
      {script.canWrite && (
        <Link
          className="inline-flex items-center gap-1 text-xs text-primary hover:underline"
          to={'/scripts/edit/' + script.value + '/?section=script#config'}
          target="_blank"
          rel="noopener noreferrer">
          Configure Script inputs <ExternalLink className="size-3" />
        </Link>
      )}
    </div>
  );
}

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
  const { selected, ordered, steps, update, configure } = editor;
  const { targets } = labels;
  const { node, id } = selected;
  const startTitle = labels.trigger ?? 'Manual start';
  const spec = node && registry[node.kind];
  const target = node && nodeTarget(node);
  const option = node && !targets.issue && inputOption(node, targets.options);
  const backup = steps.find((s) => s.node?.kind === 'Backup');
  const Icon = spec?.Icon ?? Play;
  const title = node ? nodeTitle(node) : startTitle;
  const index = ordered.indexOf(selected);
  const previous = steps.filter((s) => selected.inputs.includes(s.id));

  const dependency = (step: typeof selected) => {
    const number = ordered.indexOf(step);
    return step.node
      ? (number > 0 ? number + '. ' : '') + nodeTitle(step.node) + ' · ' + describe(step.node, labels)
      : startTitle;
  };
  const available = steps.filter((s) => canConnect(steps, s.id, id));
  return (
    <div className="space-y-4">
      <div className="flex items-center gap-2 font-medium">
        <Icon className={'size-4 ' + (spec?.color.icon ?? 'text-primary')} />
        {title}
        {index > 0 && <span className="text-xs font-normal text-muted-foreground">Step {index}</span>}
        <div className="ml-auto lg:hidden">
          <StepPicker editor={editor} after={selected} mode="branch" />
        </div>
        <Button
          type="button"
          className="lg:ml-auto"
          size="icon-xs"
          variant="ghost"
          aria-label="Close step settings"
          onClick={() => editor.select(undefined)}>
          <X />
        </Button>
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
      {spec?.input === 'backup' && children}
      {spec?.input === 'stack' && (
        <>
          <p className="break-words">{spec.help}</p>
          <div className="text-xs text-muted-foreground">Stack</div>
          <div className="break-words">{labels.stack}</div>
          {backup ? (
            <Button size="sm" type="button" variant="outline" onClick={() => editor.select(backup.id)}>
              Configure backup
            </Button>
          ) : (
            <p>Add a Back up step to choose the Stack.</p>
          )}
        </>
      )}
      {node?.kind === 'Delay' && (
        <div className="space-y-1.5">
          <label htmlFor="workflow-delay">Delay in seconds</label>
          <Input
            id="workflow-delay"
            aria-describedby="workflow-delay-hint"
            type="number"
            min={1}
            max={maxDelay}
            value={node.seconds || ''}
            onChange={(e) => configure({ kind: 'Delay', seconds: Number(e.target.value) })}
          />
          <span id="workflow-delay-hint" className="text-xs text-muted-foreground">
            1 second to 24 hours
          </span>
        </div>
      )}
      {node && isLifecycle(node) && (
        <>
          <div className="space-y-1.5">
            <span className="block">Target type</span>
            <SegmentedControl
              aria-label="Target type"
              value={node.kind}
              options={lifecycleKinds.map((kind) => ({ value: kind, label: registry[kind].label }))}
              onValueChange={(value) => {
                const kind = lifecycleKinds.find((k) => k === value);
                if (kind && kind !== node.kind) configure({ ...registry[kind].initial, action: node.action });
              }}
            />
          </div>
          <div className="space-y-1.5">
            <span>Action</span>
            <SelectField
              aria-label="Action"
              value={node.action}
              placeholder="Choose an action"
              selectableLabel={false}
              allLabel="Lifecycle actions"
              options={stackActions}
              onChange={(action) => {
                if (isStackAction(action)) configure({ ...node, action });
              }}
            />
          </div>
          {node.kind === 'ContainerAction' && (
            <div className="space-y-1.5">
              <span>Platform</span>
              <TargetField
                catalog="platforms"
                label="Platform"
                value={node.platformId}
                options={targets.options.platforms}
                onChange={(platformId) => {
                  if (platformId !== node.platformId) configure({ ...node, platformId, containerId: '' });
                }}
              />
            </div>
          )}
        </>
      )}
      {target && (
        <div className="space-y-1.5">
          <span>{target.spec.label}</span>
          <TargetField
            key={target.spec.catalog + (node?.kind === 'ContainerAction' ? node.platformId : '')}
            catalog={target.spec.catalog}
            label={target.spec.label}
            value={target.id}
            options={targets.options[target.spec.catalog]}
            disabled={node?.kind === 'ContainerAction' && !node.platformId}
            platformId={node?.kind === 'ContainerAction' ? node.platformId : undefined}
            exclude={node?.kind === 'StackAction' ? backup?.backup?.stackId : undefined}
            onChange={(id) => configure(target.select(id))}
          />
          {!option && <p className="text-xs text-muted-foreground">{target.spec.help}</p>}
        </div>
      )}
      {option && target && (
        <StepInputs
          editor={editor}
          defaultLabel={'Use ' + target.spec.label + ' default'}
          empty={node?.kind === 'Script' && <ScriptInputsHelp script={option} />}
        />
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
          <div className="flex items-center gap-1 border-t pt-3">
            <StepActions editor={editor} step={selected} />
          </div>
        </>
      )}
    </div>
  );
}

export function StepActions({
  editor,
  step,
  done,
}: {
  editor: Designer;
  step: Designer['selected'];
  done?: () => void;
}) {
  const { ordered, steps, update } = editor;
  if (!step.node) return null;
  const title = nodeTitle(step.node);
  const index = ordered.indexOf(step);
  return (
    <>
      {!singleton(step.node.kind) && (
        <Button
          type="button"
          variant="ghost"
          size="sm"
          title="Duplicate step"
          aria-label={'Duplicate ' + title}
          disabled={steps.length > maxSteps}
          onClick={() => {
            editor.duplicate(step);
            done?.();
          }}>
          <Copy /> Duplicate
        </Button>
      )}
      {!editor.detached.length && ordered.length > 2 && isLinear(ordered) && (
        <DropdownMenu>
          <DropdownMenuTrigger asChild>
            <Button type="button" variant="ghost" size="icon-sm" aria-label={'Move ' + title} title="Reorder step">
              <Ellipsis />
            </Button>
          </DropdownMenuTrigger>
          <DropdownMenuContent align="start">
            <DropdownMenuItem
              disabled={index <= 1}
              onSelect={() => {
                update(reorder(steps, step.id, -1));
                done?.();
              }}>
              <ArrowLeft /> Move earlier
            </DropdownMenuItem>
            <DropdownMenuItem
              disabled={index === ordered.length - 1}
              onSelect={() => {
                update(reorder(steps, step.id, 1));
                done?.();
              }}>
              <ArrowRight /> Move later
            </DropdownMenuItem>
          </DropdownMenuContent>
        </DropdownMenu>
      )}
      <Button
        type="button"
        variant="ghost"
        size="icon-sm"
        className="ml-auto text-destructive"
        title="Remove step"
        aria-label={'Remove ' + title}
        onClick={() => {
          update(remove(steps, step.id));
          editor.select(undefined);
        }}>
        <Trash2 />
      </Button>
    </>
  );
}
