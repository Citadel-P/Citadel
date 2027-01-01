import { Link } from 'react-router';
import { useContext, type ComponentProps, type ReactNode } from 'react';
import { Activity, Check, Link2 } from 'lucide-react';
import { Button } from '@/components/ui/button';
import { Tooltip, TooltipContent, TooltipTrigger } from '@/components/ui/tooltip';
import { useCopyToClipboard } from '@/hooks/useCopyToClipboard';
import { OperationScope, Operations } from '@/lib/operations';

export function SheetLinkActions({
  label,
  path,
  children,
}: {
  label: 'alert' | 'activity' | 'operation' | 'run' | 'step';
  path?: string;
  children?: ReactNode;
}) {
  const [copiedLink, copyLink] = useCopyToClipboard(3000);
  const url = path && window.location.origin + path;
  const copied = copiedLink === url;
  if (!url && !children) return null;
  return (
    <div className="flex items-center gap-3">
      {url && (
        <Tooltip>
          <TooltipTrigger asChild>
            <Button
              type="button"
              variant="outline"
              size="icon-xs"
              aria-label={copied ? `${label} link copied` : `Copy ${label} link`}
              onClick={() => copyLink(url)}>
              {copied ? <Check className="text-status-success" /> : <Link2 />}
            </Button>
          </TooltipTrigger>
          <TooltipContent>{copied ? 'Link copied' : `Copy ${label} link`}</TooltipContent>
        </Tooltip>
      )}
      {children}
    </div>
  );
}

export function OperationHeaderActions() {
  const operation = useContext(OperationScope);
  if (!operation) return null;
  const { operationId, viewActivity } = operation;
  return (
    <SheetLinkActions
      label="operation"
      path={operationId && '/activities?view=operations&operation=' + encodeURIComponent(operationId)}>
      {viewActivity && (
        <Button type="button" className="has-[>svg]:px-0" variant="link" size="xs" onClick={viewActivity}>
          <Activity aria-hidden className="size-3.5" />
          View activity
        </Button>
      )}
    </SheetLinkActions>
  );
}

// Keep a real URL for sharing and opening in another tab. A normal click
// inspects the run in place, preserving the current form and its draft.
export function WorkflowRunAnchor({
  runId,
  onClick,
  ...props
}: Omit<ComponentProps<typeof Link>, 'to'> & { runId: string }) {
  const inspect = useContext(Operations)?.inspectWorkflow;
  return (
    <Link
      {...props}
      to={'/workflows?run=' + encodeURIComponent(runId)}
      onClick={(event) => {
        onClick?.(event);
        if (
          !inspect ||
          event.defaultPrevented ||
          event.button !== 0 ||
          event.metaKey ||
          event.ctrlKey ||
          event.altKey ||
          event.shiftKey
        )
          return;
        event.preventDefault();
        inspect(runId);
      }}
    />
  );
}
