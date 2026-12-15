import { type ReactNode, useCallback, useEffect, useRef, useState } from 'react';
import { AlertMessage } from '@/components/custom/alert-message';
import { Button } from '@/components/ui/button';
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from '@/components/ui/dialog';

/** Review the final form payload without executing or persisting the source. */
export function useConfigurationCopyReview<T>({
  title,
  sourceName,
  describe,
}: {
  title: string;
  sourceName: string;
  describe: (payload: T) => {
    name: string | null | undefined;
    activation?: string;
    warning: string;
    details?: ReactNode;
    exclusions?: string;
  };
}) {
  const [payload, setPayload] = useState<T | null>(null);
  const resolver = useRef<((confirmed: boolean) => void) | null>(null);
  useEffect(() => () => resolver.current?.(false), []);
  const finish = useCallback((confirmed: boolean) => {
    resolver.current?.(confirmed);
    resolver.current = null;
    setPayload(null);
  }, []);
  const confirmSave = useCallback(
    (next: T) =>
      new Promise<boolean>((resolve) => {
        resolver.current?.(false);
        resolver.current = resolve;
        setPayload(next);
      }),
    [],
  );

  const copy = payload === null ? null : describe(payload);
  return {
    confirmSave,
    review: (
      <Dialog open={payload !== null} onOpenChange={(open) => !open && finish(false)}>
        <DialogContent className="grid-cols-1">
          <DialogHeader>
            <DialogTitle>{title}</DialogTitle>
            <DialogDescription className="wrap-anywhere">
              Create <strong className="text-foreground">{copy?.name}</strong>
              {sourceName && (
                <>
                  {' '}
                  from <strong className="text-foreground">{sourceName}</strong>
                </>
              )}
              .
            </DialogDescription>
          </DialogHeader>
          {copy && (
            <div className="grid max-h-[60vh] grid-cols-1 gap-3 overflow-y-auto text-sm wrap-anywhere">
              <p>{copy.activation ?? 'The copy won’t run until you deploy it.'} The original stays unchanged.</p>
              <AlertMessage type="warning" title="Shared resources" defaultExpanded className="my-0">
                {copy.warning}
              </AlertMessage>
              {copy.details}
              <p className="text-xs text-muted-foreground">
                {copy.exclusions ?? 'Excludes volume data, runtime state, history and access grants.'}
              </p>
            </div>
          )}
          <DialogFooter>
            <Button type="button" variant="outline" onClick={() => finish(false)}>
              Cancel
            </Button>
            <Button type="button" onClick={() => finish(true)}>
              Create copy
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>
    ),
  };
}
