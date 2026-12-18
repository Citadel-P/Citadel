import { useState } from 'react';
import { RunRecoveryConfirmation, type RecoveryConfirmation } from '@/components/custom/run-recovery-confirmation';
import { toast } from 'sonner';
import type { ScriptRunView } from '@/api/generated/api.types';
import { useMutate, useRead } from '@/lib/hooks';
import { AlertMessage } from '@/components/custom/alert-message';
import { Button } from '@/components/ui/button';
import { Dialog, DialogContent, DialogDescription, DialogHeader, DialogTitle } from '@/components/ui/dialog';

export function ScriptRunRecovery({ run }: { run: ScriptRunView }) {
  const profile = useRead('getCurrentProfile');
  const resolve = useMutate('resolveScriptRunCleanup');
  const [open, setOpen] = useState(false);
  async function submit(confirmation: RecoveryConfirmation) {
    if (!administrator || !run.attemptId) return;
    try {
      await resolve.mutateAsync({
        id: run.scriptId,
        runId: run.id,
        data: { ...confirmation, attemptId: run.attemptId },
      });
      setOpen(false);
      toast.success('Retained capacity released. The run result is unchanged.');
    } catch {
      // Keep the operator's input and display the request error below.
    }
  }
  if (!run.cleanupPending || !run.finishedAt) return null;
  const administrator = profile.data?.data.authorization.isAdministrator === true;
  return (
    <>
      <AlertMessage
        type="warning"
        title="Cleanup pending"
        action={
          administrator && (
            <Button
              size="sm"
              variant="outline"
              onClick={() => {
                resolve.reset();
                setOpen(true);
              }}>
              Resolve cleanup
            </Button>
          )
        }>
        This attempt still holds execution capacity while Citadel verifies that the script stopped.
      </AlertMessage>
      <Dialog
        open={administrator && open}
        onOpenChange={(value) => {
          if (!resolve.isPending) setOpen(value);
        }}>
        <DialogContent>
          <DialogHeader>
            <DialogTitle>Resolve scripts cleanup</DialogTitle>
            <DialogDescription>
              Check the original host and stop any remaining script for this attempt. Once other operations finish,
              restart the original Agent. Citadel verifies that its identity changed and it still uses the same Docker
              host.
            </DialogDescription>
          </DialogHeader>
          <p className="break-all font-mono text-xs">Attempt: {run.attemptId}</p>
          <RunRecoveryConfirmation
            key={run.attemptId}
            pending={resolve.isPending}
            acknowledgment="I verified that this attempt’s script has stopped and restarted the original Agent."
            onCancel={() => setOpen(false)}
            onConfirm={submit}>
            <p className="text-sm text-muted-foreground">
              Releases this reservation and records your acknowledgment in Activities. The run result is unchanged.
            </p>
            {resolve.isError && (
              <AlertMessage type="error">
                {resolve.validationErrors ?? 'Could not resolve cleanup. Refresh the run and try again.'}
              </AlertMessage>
            )}
          </RunRecoveryConfirmation>
        </DialogContent>
      </Dialog>
    </>
  );
}
