import { useQueryClient } from '@tanstack/react-query';
import { updateCopyProgress } from './resource-copies/useResourceCopyGroup';
import { OperationScope, CopyCancellations } from '@/lib/operations';
import { requestErrorStatus } from '@/lib/request-error';
import { useContext, useState } from 'react';
import { Button } from '@/components/ui/button';
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from '@/components/ui/dialog';
import { useMutate } from '@/lib/hooks';

type CancelTarget =
  | { kind: 'backup' | 'restore' | 'copy' | 'build'; runId: string }
  | { kind: 'script'; scriptId: string; runId: string };

export function RunCancelButton(target: CancelTarget & { disabled?: boolean; label?: string }) {
  const client = useQueryClient();
  const copy = useContext(CopyCancellations).get(target.runId);
  const scope = useContext(OperationScope);
  const operation = scope ?? (target.kind === 'copy' ? copy : undefined);
  const [confirming, setConfirming] = useState(false);
  const cancel = useMutate(
    target.kind === 'copy'
      ? 'cancelResourceCopy'
      : target.kind === 'build'
        ? 'cancelBuildRun'
        : target.kind === 'script'
          ? 'cancelScriptRun'
          : target.kind === 'restore'
            ? 'cancelBackupRestoreRun'
            : 'cancelBackupRun',
    { retry: false, networkMode: 'always' },
  );
  const requested = cancel.isSuccess || operation?.cancellation === 'requested';
  const pending = cancel.isPending || operation?.cancellation === 'pending';
  const request = async () => {
    setConfirming(false);
    operation?.report({ cancellation: 'pending' });
    try {
      const response = await cancel.mutateAsync(
        target.kind === 'script' ? { id: target.scriptId, runId: target.runId } : { id: target.runId },
      );
      if (
        target.kind === 'copy' &&
        response.data &&
        typeof response.data === 'object' &&
        'restores' in response.data &&
        response.data.id === target.runId
      ) {
        updateCopyProgress(client, response.data);
      }
      operation?.report({ cancellation: 'requested' });
    } catch (error) {
      const status = requestErrorStatus(error);
      operation?.report({ cancellation: status && status >= 400 && status < 500 ? 'denied' : 'unknown' });
    }
  };
  return (
    <>
      <Button
        type="button"
        size="sm"
        variant="outline"
        disabled={
          target.disabled ||
          pending ||
          requested ||
          operation?.cancellation === 'denied' ||
          operation?.cancellation === 'unknown'
        }
        onClick={target.kind === 'restore' || target.kind === 'copy' ? () => setConfirming(true) : request}>
        {requested ? 'Cancellation requested' : pending ? 'Requesting cancellation…' : (target.label ?? 'Cancel')}
      </Button>
      {operation?.cancellation === 'unknown' && (
        <span role="status">No response. Check the run before requesting cancellation again.</span>
      )}
      {operation?.cancellation === 'denied' && (
        <span role="status">Cancellation was declined. Check the latest run status.</span>
      )}
      {confirming && (
        <Dialog open onOpenChange={setConfirming}>
          <DialogContent>
            <DialogHeader>
              <DialogTitle>Cancel {target.kind}?</DialogTitle>
              <DialogDescription>
                {target.kind === 'copy'
                  ? 'Restored data and destination volumes may remain after cancellation.'
                  : 'Files already written may remain on the target. Cancelling won’t undo those changes.'}
              </DialogDescription>
            </DialogHeader>
            <DialogFooter>
              <Button type="button" variant="outline" onClick={() => setConfirming(false)}>
                {target.kind === 'copy' ? 'Keep copying' : 'Keep restoring'}
              </Button>
              <Button type="button" variant="destructive" onClick={request}>
                Cancel {target.kind}
              </Button>
            </DialogFooter>
          </DialogContent>
        </Dialog>
      )}
    </>
  );
}
