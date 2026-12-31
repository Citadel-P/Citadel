import { useContext, type ReactNode } from 'react';
import { Activity, Check, Link2 } from 'lucide-react';
import { Button } from '@/components/ui/button';
import { Tooltip, TooltipContent, TooltipTrigger } from '@/components/ui/tooltip';
import { useCopyToClipboard } from '@/hooks/useCopyToClipboard';
import { OperationScope } from '@/lib/operations';

export function SheetLinkActions({
  label,
  path,
  children,
}: {
  label: 'alert' | 'activity' | 'operation';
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
