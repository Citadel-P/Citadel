import { useState } from 'react';
import { GitBranchPlus, GripVertical, Plus, Search, Play, Square, Pause, RotateCw, StepForward } from 'lucide-react';
import { Button } from '@/components/ui/button';
import { Input } from '@/components/ui/input';
import { Popover, PopoverContent, PopoverTrigger } from '@/components/ui/popover';
import { cn } from '@/lib/utils';
import type { Designer, Step } from './designer';
import {
  registry,
  stepGroups,
  type Kind,
  maxSteps,
  singleton,
  nodeTitle,
  stackActions,
  lifecycleKinds,
  isLifecycle,
  type Node,
} from './nodes';

export const stepMime = 'application/x-citadel-workflow-node';
export const actionMime = 'application/x-citadel-workflow-action';
const actionIcons = { Start: Play, Stop: Square, Pause, Restart: RotateCw, Resume: StepForward };
export const stepKinds = Object.keys(registry) as Kind[];

export function StepPicker({
  editor,
  after,
  mode,
}: {
  editor: Designer;
  after: Step;
  mode: 'append' | 'branch' | 'toolbar';
}) {
  const [open, setOpen] = useState(false);
  const title = after.node ? nodeTitle(after.node) : 'Start';
  const branch = mode === 'branch';
  const label = branch ? 'Add branch from ' + title : mode === 'toolbar' ? 'Add step' : 'Add step after ' + title;
  return (
    <Popover open={open} onOpenChange={setOpen}>
      <PopoverTrigger asChild>
        <Button
          type="button"
          disabled={editor.steps.length > maxSteps}
          variant={branch ? 'ghost' : 'outline'}
          size={mode === 'toolbar' ? 'sm' : 'icon-xs'}
          className={mode === 'append' ? 'size-7 rounded-full bg-card shadow-xs' : undefined}
          title={label}
          aria-label={label}>
          {branch ? <GitBranchPlus /> : <Plus />}
          {mode === 'toolbar' && 'Add step'}
        </Button>
      </PopoverTrigger>
      <PopoverContent align={mode === 'toolbar' ? 'start' : 'center'} className="w-64 p-2">
        <p className="truncate px-2 pb-2 text-xs text-muted-foreground">
          {branch ? 'Branch from ' : 'After '}
          {title}
        </p>
        <Palette editor={editor} after={after.id} before={null} done={() => setOpen(false)} />
      </PopoverContent>
    </Popover>
  );
}

export function Palette({
  editor,
  after,
  before,
  library = false,
  done,
}: {
  editor: Designer;
  after: string;
  before?: string | null;
  library?: boolean;
  done?: () => void;
}) {
  const [filter, setFilter] = useState('');
  const target = before ? editor.steps.find((s) => s.id === before && s.condition !== 'Success') : undefined;
  const inherit = target?.inputs.length === 1;
  const search = filter.trim().toLowerCase();
  const previous = editor.steps.find((s) => s.id === after)?.node;
  const preferred =
    lifecycleKinds.find((k) => search.includes(registry[k].label.toLowerCase())) ??
    (previous && isLifecycle(previous)
      ? previous.kind
      : previous?.kind === 'Deploy'
        ? 'StackAction'
        : 'DeploymentAction');
  const choices: Node[] = stepKinds
    .map((k) => registry[k].initial)
    .filter((n) => !isLifecycle(n) && registry[n.kind].title.toLowerCase().includes(search));
  for (const action of stackActions) {
    if (
      !search ||
      'lifecycle'.includes(search) ||
      lifecycleKinds.some(
        (k) =>
          (action + ' ' + registry[k].label).toLowerCase().includes(search) ||
          registry[k].title.toLowerCase().includes(search),
      )
    )
      choices.push({ ...registry[preferred].initial, action });
  }
  return (
    <div className="space-y-2">
      <div className="relative">
        <Search className="absolute left-2.5 top-2.5 size-3.5 text-muted-foreground" />
        <Input
          aria-label="Search steps"
          placeholder="Search steps…"
          className="h-8 pl-8 text-xs"
          value={filter}
          onChange={(e) => setFilter(e.target.value)}
        />
      </div>
      {target && (
        <p className="px-2 text-xs text-muted-foreground">
          {inherit
            ? 'The new step inherits ' +
              (target.condition === 'Failure' ? 'On failure' : 'Always') +
              '. The next step waits for it to succeed. Backup and deployment checks require On success.'
            : 'This join keeps its condition and checks the new step’s result.'}
        </p>
      )}
      {!choices.length && <p className="p-2 text-xs text-muted-foreground">No matching steps</p>}
      <div className="max-h-[min(48dvh,24rem)] overflow-y-auto overscroll-contain">
        {stepGroups.map((group) => {
          const items = choices.filter(({ kind }) => registry[kind].group === group);
          if (!items.length) return null;
          return (
            <div key={group} role="group" aria-label={group}>
              <p className="px-2 pt-2 pb-1 text-xs font-medium text-muted-foreground">{group}</p>
              {items.map((node) => {
                const { kind } = node;
                const Icon = isLifecycle(node) ? actionIcons[node.action] : registry[kind].Icon;
                const title = isLifecycle(node)
                  ? search.includes(registry[node.kind].label.toLowerCase())
                    ? nodeTitle(node)
                    : node.action
                  : registry[kind].title;
                const used = singleton(kind) && editor.steps.some((s) => s.node?.kind === kind);
                const disabled = used || editor.steps.length > maxSteps || (inherit && singleton(kind));
                return (
                  <Button
                    key={title}
                    type="button"
                    className={cn('w-full justify-start gap-2', library && 'cursor-grab')}
                    variant="ghost"
                    size="sm"
                    disabled={disabled}
                    title={
                      used
                        ? 'Already in this workflow'
                        : !library
                          ? 'Insert step'
                          : 'Click to append or drag onto the canvas'
                    }
                    draggable={library && !disabled}
                    onDragStart={(e) => {
                      e.dataTransfer.effectAllowed = 'copy';
                      e.dataTransfer.setData(stepMime, kind);
                      if (isLifecycle(node)) e.dataTransfer.setData(actionMime, node.action);
                    }}
                    onClick={() => {
                      editor.add(node, after, undefined, before);
                      done?.();
                    }}>
                    <Icon className={registry[kind].color.icon} />
                    {title}
                    {used ? (
                      <span aria-hidden className="ml-auto text-xs text-muted-foreground">
                        Added
                      </span>
                    ) : (
                      library && <GripVertical className="ml-auto size-3.5 text-muted-foreground" />
                    )}
                  </Button>
                );
              })}
            </div>
          );
        })}
      </div>
    </div>
  );
}
