import { Activity, ArrowDown, Play } from 'lucide-react';
import { Link } from 'react-router';
import type { WorkflowRunView } from '@/api/generated/api.types';
import { StateBadge } from '@/components/custom/state-badge';
import { CitadelIcons } from '@/lib/icons';
import { cn } from '@/lib/utils';

const nodes = [
  { kind: 'Start', title: 'Manual start', Icon: Play },
  { kind: 'Backup', title: 'Back up', Icon: CitadelIcons.BackupPolicy },
  { kind: 'Deploy', title: 'Deploy Stack', Icon: CitadelIcons.Stack },
  { kind: 'Health', title: 'Check health', Icon: Activity },
] as const;
type Kind = (typeof nodes)[number]['kind'];

export function nodeState(kind: Kind, run: WorkflowRunView) {
  if (kind === 'Start') return 'Succeeded';
  if (kind === run.failedStep) return run.status === 'Unconfirmed' ? 'Unconfirmed' : 'Failed';
  const position = (step: string) => nodes.findIndex((n) => n.kind === step);
  if (run.failedStep && position(run.failedStep) >= 0 && position(kind) > position(run.failedStep)) return 'Skipped';
  const active = run.step;
  if (position(active) < 0 && run.healthyAt) return 'Succeeded';
  if (position(kind) < position(active)) return 'Succeeded';
  if (kind === active) return run.cancelRequested && run.status === 'Running' ? 'Cancelling' : run.status;
  return run.status === 'Running' ? 'Waiting' : 'Skipped';
}

export function WorkflowGraph({ run, labels }: { run?: WorkflowRunView; labels: Record<Kind, string> }) {
  return (
    <ol aria-label="Workflow steps" className="mx-auto w-full max-w-md">
      {nodes.map(({ kind, title, Icon }, i) => {
        const state = run && nodeState(kind, run);
        const log = kind === 'Backup' ? run?.backupRunId : kind === 'Deploy' ? run?.operationId : null;
        return (
          <li key={kind}>
            {i > 0 && <ArrowDown className="ml-6 size-5 text-muted-foreground" aria-hidden />}
            <div
              className={cn(
                'flex items-center gap-3 rounded-lg border bg-background p-3 shadow-xs',
                state === 'Running' && 'border-primary',
                state === 'Failed' && 'border-destructive',
              )}>
              <div className="flex size-8 shrink-0 items-center justify-center rounded-md bg-primary/10 text-primary">
                <Icon className="size-4" />
              </div>
              <div className="min-w-0 flex-1 text-sm">
                <div className="font-medium">{title}</div>
                <div className="break-words text-xs text-muted-foreground">{labels[kind]}</div>
                {log && (
                  <Link
                    className="text-xs text-primary hover:underline"
                    to={'/activities?view=operations&operation=' + encodeURIComponent(log)}>
                    View {kind === 'Deploy' ? 'deployment' : 'backup'} logs
                  </Link>
                )}
              </div>
              {state && <StateBadge kind="run" value={state} tone={state === 'Unconfirmed' ? 'warning' : undefined} />}
            </div>
          </li>
        );
      })}
    </ol>
  );
}
