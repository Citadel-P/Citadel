import { useState } from 'react';
import { Link } from 'react-router';
import { ArrowDown, ArrowUp, GripVertical, Play, Plus, X } from 'lucide-react';
import type { WorkflowRunView } from '@/api/generated/api.types';
import { SelectField } from '@/components/custom/common';
import { StateBadge } from '@/components/custom/state-badge';
import { Input } from '@/components/ui/input';
import { Button } from '@/components/ui/button';
import { Popover, PopoverContent, PopoverTrigger } from '@/components/ui/popover';
import type { useNodeTargets } from './targets';
import { cn } from '@/lib/utils';
import { registry, progress, type Kind, type Node } from './nodes';

function AddAction({ nodes, add }: { nodes: Node[]; add: (node: Node) => void }) {
  const [open, setOpen] = useState(false);
  return (
    <Popover open={open} onOpenChange={setOpen}>
      <PopoverTrigger asChild>
        <Button size="sm" type="button" variant="outline" disabled={nodes.length >= 32}>
          <Plus />
          Add step
        </Button>
      </PopoverTrigger>
      <PopoverContent align="start" className="w-56 p-1">
        {(Object.keys(registry) as Kind[]).map((kind) => {
          const { title, Icon, initial } = registry[kind];
          const used = ['Backup', 'Deploy', 'Health'].includes(kind) && nodes.some((n) => n.kind === kind);
          return (
            <Button
              key={kind}
              type="button"
              className="w-full justify-start"
              variant="ghost"
              size="sm"
              disabled={used}
              onClick={() => {
                add(initial);
                setOpen(false);
              }}>
              <Icon />
              {title}
            </Button>
          );
        })}
      </PopoverContent>
    </Popover>
  );
}

type CanvasProps = {
  targets: ReturnType<typeof useNodeTargets>;
  nodes: Node[];
  update?: (nodes: Node[]) => void;
  stack: string;
  policy: string;
  run?: WorkflowRunView;
};
export function Canvas({ targets, nodes, update, stack, policy, run }: CanvasProps) {
  const [drag, setDrag] = useState<number>();
  const [over, setOver] = useState<number>();
  function move(from: number, to: number) {
    if (from === to || to < 0 || to >= nodes.length) return;
    const next = nodes.slice();
    const [node] = next.splice(from, 1);
    next.splice(to, 0, node);
    update?.(next);
  }
  const card = 'flex items-center gap-3 rounded-lg border bg-background p-3 shadow-xs';
  return (
    <div className="mx-auto w-full max-w-md text-sm">
      <ol aria-label="Workflow steps">
        <li className={card}>
          <Play className="size-4 text-primary" />
          <span className="mr-auto font-medium">Manual start</span>
          {run && <StateBadge kind="run" value="Succeeded" />}
        </li>
        {nodes.map((node, index) => {
          const { title, Icon } = registry[node.kind];
          const state = run && progress(index, run);
          const choose = update ? (next: Node) => update(nodes.map((n, i) => (i === index ? next : n))) : undefined;
          const log =
            node.kind === 'Backup'
              ? run?.backupRunId
              : node.kind === 'Deploy'
                ? run?.operationId
                : run?.nodeOperations?.[String(index)];
          return (
            <li
              key={index + node.kind}
              onDragOver={(e) => {
                if (drag !== undefined) {
                  e.preventDefault();
                  setOver(index);
                }
              }}
              onDrop={(e) => {
                if (drag !== undefined) {
                  e.preventDefault();
                  move(drag, index);
                  setDrag(undefined);
                  setOver(undefined);
                }
              }}>
              <ArrowDown className="ml-5 size-5 text-muted-foreground" aria-hidden />
              <div
                className={cn(
                  card,
                  (state === 'Running' || over === index) && 'border-primary',
                  state === 'Failed' && 'border-destructive',
                  drag === index && 'opacity-50',
                )}>
                {update && (
                  <span
                    draggable
                    title="Drag to reorder"
                    className="cursor-grab text-muted-foreground"
                    onDragStart={(e) => {
                      e.dataTransfer.effectAllowed = 'move';
                      e.dataTransfer.setData('text/plain', String(index));
                      setDrag(index);
                    }}
                    onDragEnd={() => {
                      setDrag(undefined);
                      setOver(undefined);
                    }}>
                    <GripVertical className="size-4" />
                  </span>
                )}
                <div className="min-w-0 flex-1">
                  <div className="flex items-center gap-2">
                    <Icon className="size-4 text-primary" />
                    <span className="mr-auto font-medium">{title}</span>
                    {state && (
                      <StateBadge kind="run" value={state} tone={state === 'Unconfirmed' ? 'warning' : undefined} />
                    )}
                    {update && (
                      <div className="flex">
                        <Button
                          type="button"
                          size="icon"
                          className="size-7"
                          variant="ghost"
                          aria-label={'Move ' + title + ' up'}
                          disabled={!index}
                          onClick={() => move(index, index - 1)}>
                          <ArrowUp />
                        </Button>
                        <Button
                          type="button"
                          size="icon"
                          className="size-7"
                          variant="ghost"
                          aria-label={'Move ' + title + ' down'}
                          disabled={index === nodes.length - 1}
                          onClick={() => move(index, index + 1)}>
                          <ArrowDown />
                        </Button>
                        <Button
                          type="button"
                          size="icon"
                          className="size-7"
                          variant="ghost"
                          aria-label={'Remove ' + title}
                          onClick={() => update(nodes.filter((_, i) => i !== index))}>
                          <X />
                        </Button>
                      </div>
                    )}
                  </div>
                  <div className="mt-1 space-y-1 break-words text-xs text-muted-foreground">
                    {node.kind === 'Backup' && policy}
                    {node.kind === 'Deploy' && stack}
                    {node.kind === 'Health' && 'All Stack containers · within 5 min of deployment'}
                    {node.kind === 'Delay' &&
                      (choose ? (
                        <label className="flex items-center gap-2">
                          <Input
                            type="number"
                            aria-label="Delay in seconds"
                            className="h-8 w-24"
                            min={1}
                            max={86400}
                            value={node.seconds || ''}
                            onChange={(e) => choose({ kind: 'Delay', seconds: Number(e.target.value) })}
                          />{' '}
                          seconds
                        </label>
                      ) : (
                        node.seconds + ' seconds'
                      ))}
                    {node.kind === 'Script' &&
                      (choose ? (
                        <>
                          <SelectField
                            aria-label="Script"
                            value={node.scriptId}
                            options={targets.scriptOptions}
                            selectableLabel={false}
                            placeholder="Choose a Script"
                            allLabel="Enabled Scripts"
                            onChange={(scriptId) => choose({ kind: 'Script', scriptId })}
                          />
                          <div>
                            {node.scriptId && !targets.scriptOptions.some((s) => s.value === node.scriptId)
                              ? 'Script unavailable. Choose another.'
                              : 'Uses the saved code and default arguments.'}
                          </div>
                        </>
                      ) : (
                        (targets.scripts.find((s) => s.id === node.scriptId)?.name ?? node.scriptId)
                      ))}
                    {node.kind === 'Deployment' &&
                      (choose ? (
                        <>
                          <SelectField
                            aria-label="Deployment"
                            value={node.deploymentId}
                            options={targets.deploymentOptions}
                            selectableLabel={false}
                            placeholder="Choose a Deployment"
                            allLabel="Deployments"
                            onChange={(deploymentId) => choose({ kind: 'Deployment', deploymentId })}
                          />
                          <div>
                            {node.deploymentId && !targets.deploymentOptions.some((d) => d.value === node.deploymentId)
                              ? 'Deployment unavailable. Choose another.'
                              : 'The Stack backup does not cover this Deployment.'}
                          </div>
                        </>
                      ) : (
                        (targets.deployments.find((d) => d.id === node.deploymentId)?.name ?? node.deploymentId)
                      ))}
                  </div>
                  {log && (
                    <Link
                      className="text-xs text-primary hover:underline"
                      to={'/activities?view=operations&operation=' + encodeURIComponent(log)}>
                      View logs
                    </Link>
                  )}
                </div>
              </div>
            </li>
          );
        })}
      </ol>
      {update && (
        <div className="ml-1 mt-3">
          <AddAction nodes={nodes} add={(node) => update([...nodes, node])} />
        </div>
      )}
    </div>
  );
}
