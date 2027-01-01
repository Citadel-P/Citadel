import type { WorkflowRunView } from '@/api/generated/api.types';
import { StateBadge } from '@/components/custom/state-badge';
import { AppearanceContext } from '@/lib/appearance/appearance-context';
import { useContext, useEffect, useRef, useState, type DragEvent, type KeyboardEvent } from 'react';
import {
  Background,
  BaseEdge,
  Controls,
  EdgeLabelRenderer,
  Handle,
  MarkerType,
  Position,
  ReactFlow,
  getSmoothStepPath,
  type Edge,
  type EdgeProps,
  type Node as FlowNode,
  type NodeProps,
  type ReactFlowInstance,
} from '@xyflow/react';
import {
  CircleAlert,
  GitBranchPlus,
  GripVertical,
  LayoutPanelLeft,
  ListOrdered,
  Play,
  Plus,
  Redo2,
  Search,
  Undo2,
  Unlink,
} from 'lucide-react';
import { Button } from '@/components/ui/button';
import { Input } from '@/components/ui/input';
import { Popover, PopoverContent, PopoverTrigger } from '@/components/ui/popover';
import { cn } from '@/lib/utils';
import {
  type Designer,
  type Point,
  type Step,
  arrange,
  canvasPoint,
  connect,
  canConnect,
  coordinateLimit,
  disconnect,
  initialGraph,
  height,
  remove,
  singleton,
  startId,
  width,
} from './designer';
import { describe, type Labels } from './steps';
import { progress, registry, type Kind } from './nodes';
import '@xyflow/react/dist/style.css';
import './canvas.css';

const mime = 'application/x-citadel-workflow-node';
const kinds = Object.keys(registry) as Kind[];
type Card = FlowNode<
  {
    step: Step;
    label: string;
    active: boolean;
    detached: boolean;
    status?: string;
    startTitle?: string;
    error?: string;
  },
  'action'
>;
type LinkEdge = Edge<{ editor: Designer }, 'path'>;

function Action({ data: { step, label, active, detached, status, startTitle, error } }: NodeProps<Card>) {
  const { Icon, title } = step.node ? registry[step.node.kind] : { Icon: Play, title: startTitle ?? 'Manual start' };
  return (
    <div
      title={error}
      aria-invalid={!!error}
      className={cn(
        'flex h-full items-center gap-2.5 rounded-lg border bg-card px-3 text-card-foreground shadow-sm',
        active && 'border-primary ring-2 ring-primary/15',
        detached && 'border-dashed',
        error && 'border-destructive ring-destructive/15',
      )}>
      {step.node && <Handle type="target" position={Position.Left} isConnectable={!status} />}
      {step.condition !== 'Success' && (
        <span className="absolute -top-2.5 right-2 rounded border bg-card px-1 text-2xs text-muted-foreground">
          {step.condition === 'Failure' ? 'On failure' : 'Always'}
        </span>
      )}
      <span className="flex size-8 shrink-0 items-center justify-center rounded-md bg-primary/10 text-primary">
        <Icon className="size-4" />
      </span>
      <div className="min-w-0 flex-1">
        <div className="truncate text-sm font-medium">{title}</div>
        <div className="mt-0.5 truncate text-xs text-muted-foreground" title={error ?? label}>
          {label}
        </div>
        {status && <StateBadge kind="run" value={status} tone={status === 'Unconfirmed' ? 'warning' : undefined} />}
      </div>
      {error && <CircleAlert className="size-4 shrink-0 text-destructive" aria-hidden />}
      <Handle type="source" position={Position.Right} isConnectable={!status} />
    </div>
  );
}

function Palette({
  editor,
  after,
  before,
  compact = false,
  done,
}: {
  editor: Designer;
  after: string;
  before?: string | null;
  compact?: boolean;
  done?: () => void;
}) {
  const [filter, setFilter] = useState('');
  const target = before ? editor.steps.find((s) => s.id === before && s.condition !== 'Success') : undefined;
  const inherit = target?.inputs.length === 1;
  const choices = kinds.filter((k) => registry[k].title.toLowerCase().includes(filter.trim().toLowerCase()));
  return (
    <div className="space-y-2">
      {!compact && (
        <div className="relative">
          <Search className="absolute left-2.5 top-2.5 size-3.5 text-muted-foreground" />
          <Input
            aria-label="Search nodes"
            placeholder="Search nodes…"
            className="h-8 pl-8 text-xs"
            value={filter}
            onChange={(e) => setFilter(e.target.value)}
          />
        </div>
      )}
      {target && (
        <p className="px-2 text-xs text-muted-foreground">
          {inherit
            ? 'The new step inherits ' +
              (target.condition === 'Failure' ? 'On failure' : 'Always') +
              '. The next step waits for it to succeed. Stack actions require On success.'
            : 'This join keeps its condition and checks the new step’s result.'}
        </p>
      )}
      {!choices.length && <p className="p-2 text-xs text-muted-foreground">No matching nodes</p>}
      {choices.map((kind) => {
        const { title, Icon, initial } = registry[kind];
        const used = singleton(kind) && editor.steps.some((s) => s.node?.kind === kind);
        const disabled = used || editor.steps.length >= 33 || (inherit && singleton(kind));
        return (
          <Button
            key={kind}
            type="button"
            className={cn('w-full justify-start gap-2', !compact && 'cursor-grab border bg-background shadow-xs')}
            variant="ghost"
            size="sm"
            disabled={disabled}
            title={
              used ? 'Already in this workflow' : compact ? 'Insert step' : 'Click to append or drag onto the canvas'
            }
            draggable={!compact && !disabled}
            onDragStart={(e) => {
              e.dataTransfer.effectAllowed = 'copy';
              e.dataTransfer.setData(mime, kind);
            }}
            onClick={() => {
              editor.add(initial, after, undefined, before);
              done?.();
            }}>
            <Icon className="text-primary" />
            {title}
            {!compact && <GripVertical className="ml-auto size-3.5 text-muted-foreground" />}
          </Button>
        );
      })}
    </div>
  );
}

function PathEdge(props: EdgeProps<LinkEdge>) {
  const [open, setOpen] = useState(false);
  const [d, x, y] = getSmoothStepPath(props);
  const editor = props.data!.editor;
  return (
    <>
      <BaseEdge id={props.id} path={d} style={props.style} markerEnd={props.markerEnd} interactionWidth={32} />
      <EdgeLabelRenderer>
        <div
          data-after={props.source}
          data-before={props.target}
          className="nodrag nopan absolute pointer-events-auto"
          style={{ transform: 'translate(-50%, -50%) translate(' + x + 'px,' + y + 'px)' }}>
          <Popover open={open} onOpenChange={setOpen}>
            <PopoverTrigger asChild>
              <Button
                type="button"
                size="icon"
                variant="outline"
                aria-label="Insert step"
                title="Insert step or disconnect"
                className="size-6 rounded-full bg-card">
                <Plus className="size-3.5" />
              </Button>
            </PopoverTrigger>
            <PopoverContent className="w-52 space-y-2 p-2">
              <Palette compact editor={editor} after={props.source} before={props.target} done={() => setOpen(false)} />
              <div className="border-t pt-1">
                <Button
                  type="button"
                  size="sm"
                  variant="ghost"
                  className="w-full justify-start"
                  onClick={() => {
                    editor.update(disconnect(editor.steps, props.source, props.target));
                    editor.select(props.target);
                    setOpen(false);
                  }}>
                  <Unlink />
                  Disconnect
                </Button>
              </div>
            </PopoverContent>
          </Popover>
        </div>
      </EdgeLabelRenderer>
    </>
  );
}
function graphEdges(steps: Step[], editor?: Designer): LinkEdge[] {
  return steps.flatMap((step) =>
    step.inputs.map((source): LinkEdge => ({
      id: source + ':' + step.id,
      source,
      target: step.id,
      type: editor ? 'path' : undefined,
      data: editor ? { editor } : undefined,
      style: { stroke: 'var(--muted-foreground)', strokeWidth: 1.5 },
      markerEnd: { type: MarkerType.ArrowClosed, color: 'var(--muted-foreground)' },
    })),
  );
}

const nodeTypes = { action: Action };
const edgeTypes = { path: PathEdge };
const fit = { padding: 0.12, maxZoom: 1 };

// Keep labels readable on long paths and narrow screens. The explicit Fit
// control still zooms out to show the entire workflow.
function framePath(flow: ReactFlowInstance<Card, LinkEdge>, host: HTMLElement, focus?: string) {
  const cards = flow.getNodes();
  const active = cards.find((c) => (focus ? c.id === focus : c.data.active));
  if (!active || !host.clientWidth) return;
  const xs = cards.map((n) => n.position.x);
  const ys = cards.map((n) => n.position.y);
  const w = Math.max(...xs) - Math.min(...xs) + width;
  const h = Math.max(...ys) - Math.min(...ys) + (active.height ?? height);
  const minScale = active.data.status ? 0.48 : 0.76;
  if (w * minScale < host.clientWidth && h * minScale < host.clientHeight) {
    void flow.fitView(fit);
  } else {
    const zoom = 0.9;
    // At either end keep the free space on the side with more steps.
    const half = (host.clientWidth / 2 - 24) / zoom;
    const min = Math.min(...xs) + half;
    const max = Math.max(...xs) + width - half;
    const x = min > max ? (min + max) / 2 : Math.min(max, Math.max(min, active.position.x + width / 2));
    void flow.setCenter(x, active.position.y + height / 2, { zoom });
  }
}

function useGraphFrame() {
  const host = useRef<HTMLDivElement>(null);
  const flow = useRef<ReactFlowInstance<Card, LinkEdge> | null>(null);
  useEffect(() => {
    const element = host.current;
    if (!element) return;
    let frame = 0;
    let previousWidth = element.clientWidth;
    const observer = new ResizeObserver(() => {
      if (previousWidth === element.clientWidth) return;
      previousWidth = element.clientWidth;
      cancelAnimationFrame(frame);
      frame = requestAnimationFrame(() => {
        if (flow.current) framePath(flow.current, element);
      });
    });
    observer.observe(element);
    return () => {
      observer.disconnect();
      cancelAnimationFrame(frame);
    };
  }, []);
  const onInit = (instance: ReactFlowInstance<Card, LinkEdge>) => {
    flow.current = instance;
    if (host.current) framePath(instance, host.current);
  };
  return { host, flow, onInit };
}

export function Canvas({ editor, labels, errors }: { editor: Designer; labels: Labels; errors: Map<string, string> }) {
  const { steps, selected, select, update, ordered, detached, undo, redo } = editor;
  const startTitle = labels.trigger ? 'Start' : 'Manual start';
  const appearance = useContext(AppearanceContext);
  const { host, flow, onInit } = useGraphFrame();
  const [drag, setDrag] = useState<{ id: string; position: Point }>();
  const [adding, setAdding] = useState(false);
  const [branching, setBranching] = useState(false);
  const [jumping, setJumping] = useState(false);
  const last = ordered[ordered.length - 1];
  function fitAll() {
    requestAnimationFrame(() => void flow.current?.fitView(fit));
  }
  const previous = useRef({ size: steps.length, id: selected.id });
  useEffect(() => {
    const added = steps.length > previous.current.size;
    const changed = selected.id !== previous.current.id;
    previous.current = { size: steps.length, id: selected.id };
    if (!added && !changed) return;
    // Let React Flow commit its controlled nodes before measuring the new card.
    const frame = requestAnimationFrame(() => {
      const instance = flow.current;
      const element = host.current;
      if (!instance || !element) return;
      const card = instance.getNode(selected.id);
      if (!card || card.dragging) return;
      const { x, y, zoom } = instance.getViewport();
      const left = card.position.x * zoom + x;
      const top = card.position.y * zoom + y;
      if (
        (added && !card.data.detached) ||
        left < 0 ||
        top < 0 ||
        left + width * zoom > element.clientWidth ||
        top + height * zoom > element.clientHeight
      )
        framePath(instance, element, selected.id);
    });
    return () => cancelAnimationFrame(frame);
  }, [steps.length, selected.id, flow, host]);
  const cards: Card[] = steps.map((step) => ({
    id: step.id,
    type: 'action',
    selected: step === selected,
    position: drag?.id === step.id ? drag.position : step.position,
    width,
    height,
    measured: { width, height },
    ariaLabel: step.node
      ? ['Configure ' + registry[step.node.kind].title, errors.get(step.id)].filter(Boolean).join(' · ')
      : [startTitle, labels.trigger].filter(Boolean).join(' · '),
    data: {
      step,
      error: errors.get(step.id),
      active: step === selected,
      detached: detached.includes(step),
      startTitle,
      label: step.node ? describe(step.node, labels) : (labels.trigger ?? 'Run on demand'),
    },
  }));
  const edges = graphEdges(steps, editor);
  function drop(event: DragEvent) {
    const type = event.dataTransfer.getData(mime) as Kind;
    if (!kinds.includes(type) || !flow.current) return;
    event.preventDefault();
    const target = (event.target as Element).closest<HTMLElement>('[data-after],.react-flow__edge,.react-flow__node');
    const edge = edges.find((e) => e.id === target?.dataset.id);
    const after = target?.dataset.after ?? edge?.source ?? target?.dataset.id;
    const before = target?.dataset.before ?? edge?.target ?? null;
    const { x, y } = flow.current.screenToFlowPosition({ x: event.clientX, y: event.clientY });
    editor.add(registry[type].initial, after, { x: x - width / 2, y: y - height / 2 }, before);
  }
  function shortcut(e: KeyboardEvent) {
    const el = e.target as HTMLElement;
    if (el.closest('input,textarea,[contenteditable=true],[role=dialog]')) return;
    if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === 'z') {
      e.preventDefault();
      if (e.shiftKey) redo?.();
      else undo?.();
    } else if (
      (e.key === 'Backspace' || e.key === 'Delete') &&
      selected.node &&
      el.closest<HTMLElement>('.react-flow__node')?.dataset.id === selected.id
    ) {
      e.preventDefault();
      update(remove(steps, selected.id));
      select(startId);
    }
  }
  return (
    <div className="workflow-designer flex min-w-0 flex-1 flex-col md:flex-row" onKeyDown={shortcut}>
      <aside className="hidden w-52 shrink-0 space-y-3 border-r p-3 md:block">
        <h3 className="font-medium">Nodes</h3>
        <Palette editor={editor} after={last.id} />
        <p className="text-xs leading-relaxed text-muted-foreground">
          Click to append. Drop on a connection to insert, or on a step to branch. Connect multiple steps to one input
          to join them.
        </p>
      </aside>
      <div
        ref={host}
        className="relative h-[52vh] min-h-96 min-w-0 flex-none md:h-auto md:flex-1"
        onDrop={drop}
        onDragOver={(e) => {
          if (e.dataTransfer.types.includes(mime)) {
            e.preventDefault();
            e.dataTransfer.dropEffect = 'copy';
          }
        }}>
        <div className="absolute inset-0">
          <ReactFlow<Card, LinkEdge>
            colorMode={appearance?.effectiveMode ?? 'light'}
            nodes={cards}
            edges={edges}
            nodeTypes={nodeTypes}
            edgeTypes={edgeTypes}
            onInit={onInit}
            onNodeClick={(_, n) => select(n.id)}
            onNodeDragStart={(_, n) => select(n.id)}
            onNodeDrag={(_, n) => setDrag({ id: n.id, position: n.position })}
            onNodeDragStop={(_, n) => {
              setDrag(undefined);
              update(steps.map((s) => (s.id === n.id ? { ...s, position: canvasPoint(n.position) } : s)));
            }}
            onNodesChange={(changes) => {
              for (const c of changes) {
                if (c.type === 'select' && c.selected) select(c.id);
                if (c.type === 'position' && c.position && c.dragging === undefined) {
                  const pos = canvasPoint(c.position);
                  update(steps.map((s) => (s.id === c.id ? { ...s, position: pos } : s)));
                }
              }
            }}
            isValidConnection={({ source, target }) => canConnect(steps, source, target)}
            onConnect={({ source, target }) => {
              update(connect(steps, source, target));
              select(target);
            }}
            onPaneClick={() => select(startId)}
            edgesReconnectable={false}
            deleteKeyCode={null}
            multiSelectionKeyCode={null}
            selectionKeyCode={null}
            nodeExtent={[
              [-coordinateLimit, -coordinateLimit],
              [coordinateLimit + width, coordinateLimit + height],
            ]}
            minZoom={0.04}
            maxZoom={1.6}
            attributionPosition="bottom-left"
            aria-label="Workflow designer">
            <Background gap={20} size={1} color="var(--border)" />
            <Controls position="bottom-right" orientation="horizontal" showInteractive={false} fitViewOptions={fit} />
          </ReactFlow>
        </div>
        <div className="absolute left-3 top-3 flex max-w-[calc(100%-1.5rem)] flex-wrap items-center gap-1 rounded-lg border bg-card p-1 shadow-xs">
          <Popover open={adding} onOpenChange={setAdding}>
            <PopoverTrigger asChild>
              <Button type="button" size="sm" variant="ghost" disabled={steps.length >= 33}>
                <Plus />
                Add step
              </Button>
            </PopoverTrigger>
            <PopoverContent align="start" className="w-52 p-2">
              <Palette compact editor={editor} after={last.id} done={() => setAdding(false)} />
            </PopoverContent>
          </Popover>
          <Popover open={branching} onOpenChange={setBranching}>
            <PopoverTrigger asChild>
              <Button
                type="button"
                size="icon"
                className="size-8"
                variant="ghost"
                aria-label="Add branch"
                title="Add branch from selected step"
                disabled={steps.length >= 33}>
                <GitBranchPlus />
              </Button>
            </PopoverTrigger>
            <PopoverContent align="start" className="w-56 space-y-2 p-2">
              <p className="truncate px-2 text-xs text-muted-foreground">
                Branch from {selected.node ? registry[selected.node.kind].title : startTitle}
              </p>
              <Palette compact editor={editor} after={selected.id} before={null} done={() => setBranching(false)} />
            </PopoverContent>
          </Popover>
          <Popover open={jumping} onOpenChange={setJumping}>
            <PopoverTrigger asChild>
              <Button
                type="button"
                size="icon"
                className="size-8"
                variant="ghost"
                title="Go to step"
                aria-label="Go to step">
                <ListOrdered />
              </Button>
            </PopoverTrigger>
            <PopoverContent align="start" className="w-64 max-h-80 overflow-y-auto p-1">
              {[...ordered, ...detached].map((s, i) => (
                <Button
                  key={s.id}
                  type="button"
                  variant="ghost"
                  className="h-auto w-full justify-start py-2 text-left"
                  onClick={() => {
                    select(s.id);
                    setJumping(false);
                    void flow.current?.setCenter(s.position.x + width / 2, s.position.y + height / 2, {
                      zoom: 1,
                      duration: 150,
                    });
                  }}>
                  <span className="w-5 text-xs text-muted-foreground">{detached.includes(s) ? '–' : i || ''}</span>
                  {errors.has(s.id) && <CircleAlert className="size-4 text-destructive" aria-label="Needs attention" />}
                  <span className="min-w-0">
                    <span className="block truncate">{s.node ? registry[s.node.kind].title : startTitle}</span>
                    {s.node && (
                      <span className="block truncate text-xs font-normal text-muted-foreground">
                        {describe(s.node, labels)}
                      </span>
                    )}
                  </span>
                </Button>
              ))}
            </PopoverContent>
          </Popover>
          <span className="h-4 border-l" />
          <Button
            type="button"
            variant="ghost"
            size="icon"
            className="size-8"
            aria-label="Undo"
            title="Undo"
            disabled={!undo}
            onClick={undo}>
            <Undo2 />
          </Button>
          <Button
            type="button"
            variant="ghost"
            size="icon"
            className="size-8"
            aria-label="Redo"
            title="Redo"
            disabled={!redo}
            onClick={redo}>
            <Redo2 />
          </Button>
          <Button
            type="button"
            variant="ghost"
            size="icon"
            className="size-8"
            aria-label="Auto layout"
            title="Auto layout"
            onClick={() => {
              update(arrange(steps));
              fitAll();
            }}>
            <LayoutPanelLeft />
          </Button>
        </div>
        {!!detached.length && (
          <Button
            type="button"
            size="sm"
            variant="outline"
            className="absolute bottom-14 left-3"
            onClick={() => select(detached.find((s) => !s.inputs.length)!.id)}>
            Connect detached steps ({detached.length})
          </Button>
        )}
      </div>
    </div>
  );
}

export function RunCanvas({
  run,
  labels,
  selected,
  onSelect,
}: {
  run: WorkflowRunView;
  labels: Labels;
  selected: number;
  onSelect: (index: number) => void;
}) {
  const appearance = useContext(AppearanceContext);
  const { host, flow, onInit } = useGraphFrame();
  const definition = run.definition;
  useEffect(() => {
    const frame = requestAnimationFrame(() => {
      const instance = flow.current;
      const element = host.current;
      const card = instance?.getNodes()[selected + 1];
      if (!instance || !element || !card) return;
      const { x, y, zoom } = instance.getViewport();
      const left = card.position.x * zoom + x;
      const top = card.position.y * zoom + y;
      if (
        left < 0 ||
        top < 0 ||
        left + width * zoom > element.clientWidth ||
        top + (height + 18) * zoom > element.clientHeight
      )
        framePath(instance, element, card.id);
    });
    return () => cancelAnimationFrame(frame);
  }, [selected, flow, host]);
  if (!definition) return null;
  const steps = initialGraph(definition.nodes, definition.positions, undefined, definition.graph);
  const cards: Card[] = steps.map((step, i) => {
    const status = i === 0 ? 'Succeeded' : progress(i - 1, run);
    const startTitle = run.trigger && run.trigger !== 'Manual' ? run.trigger : 'Manual start';
    const title = step.node ? registry[step.node.kind].title : startTitle;
    const label = step.node ? describe(step.node, labels) : '';
    return {
      id: step.id,
      type: 'action',
      position: step.position,
      width,
      height: height + 18,
      focusable: !!step.node,
      selectable: !!step.node,
      ariaLabel: [title, label, status].filter(Boolean).join(' · '),
      data: { step, startTitle, active: selected === i - 1 && !!step.node, detached: false, label, status },
    };
  });
  const choose = (card: Card) => {
    const index = cards.findIndex((c) => c.id === card.id) - 1;
    if (index >= 0) onSelect(index);
  };
  return (
    <div ref={host} className="workflow-designer h-64 min-w-0">
      <ReactFlow<Card, LinkEdge>
        key={run.id}
        colorMode={appearance?.effectiveMode ?? 'light'}
        nodes={cards}
        nodeTypes={nodeTypes}
        edges={graphEdges(steps)}
        onInit={onInit}
        nodesDraggable={false}
        nodesConnectable={false}
        edgesFocusable={false}
        edgesReconnectable={false}
        deleteKeyCode={null}
        selectionKeyCode={null}
        minZoom={0.04}
        maxZoom={1.6}
        onNodeClick={(_, card) => choose(card)}
        onNodesChange={(changes) => {
          for (const change of changes) {
            if (change.type !== 'select' || !change.selected) continue;
            const card = cards.find((c) => c.id === change.id);
            if (card) choose(card);
          }
        }}
        attributionPosition="bottom-left"
        aria-label="Workflow run graph">
        <Background gap={20} size={1} color="var(--border)" />
        <Controls position="bottom-right" orientation="horizontal" showInteractive={false} fitViewOptions={fit} />
      </ReactFlow>
    </div>
  );
}
