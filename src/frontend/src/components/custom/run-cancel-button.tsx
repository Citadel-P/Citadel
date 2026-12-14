import { useState } from 'react';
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

type CancelTarget = { kind: 'backup' | 'restore'; runId: string } | { kind: 'script'; scriptId: string; runId: string };

export function RunCancelButton(target: CancelTarget) {
  const [confirming, setConfirming] = useState(false);
  const cancel = useMutate(
    target.kind === 'script'
      ? 'cancelScriptRun'
      : target.kind === 'restore'
        ? 'cancelBackupRestoreRun'
        : 'cancelBackupRun',
  );
  const request = () => {
    setConfirming(false);
    cancel.mutate(target.kind === 'script' ? { id: target.scriptId, runId: target.runId } : { id: target.runId });
  };
  return (
    <>
      <Button
        type="button"
        size="sm"
        variant="outline"
        disabled={cancel.isPending || cancel.isSuccess}
        onClick={target.kind === 'restore' ? () => setConfirming(true) : request}>
        {cancel.isSuccess ? 'Cancellation requested' : cancel.isPending ? 'Requesting cancellation…' : 'Cancel'}
      </Button>
      {confirming && (
        <Dialog open onOpenChange={setConfirming}>
          <DialogContent>
            <DialogHeader>
              <DialogTitle>Cancel restore?</DialogTitle>
              <DialogDescription>
                Files already written may remain on the target. Cancelling won’t undo those changes.
              </DialogDescription>
            </DialogHeader>
            <DialogFooter>
              <Button type="button" variant="outline" onClick={() => setConfirming(false)}>
                Keep restoring
              </Button>
              <Button type="button" variant="destructive" onClick={request}>
                Cancel restore
              </Button>
            </DialogFooter>
          </DialogContent>
        </Dialog>
      )}
    </>
  );
}
