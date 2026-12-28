import { useState, useLayoutEffect, useEffectEvent } from 'react';
import { toast } from 'sonner';
import { useAtomValue } from 'jotai';
import { useBlocker } from 'react-router';
import { ListChecks, Rocket } from 'lucide-react';
import { StackReleaseStatus, type StackView, type HostFilesView } from '@/api/generated/api.types';
import { ActionWithDialog } from '@/components/custom/action-with-dialog';
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogHeader,
  DialogTitle,
  DialogFooter,
} from '@/components/ui/dialog';
import { Button } from '@/components/ui/button';
import { AlertMessage } from '@/components/custom/alert-message';
import { useStackReconciliation } from '@/hooks/useWorkloadReconciliation';
import { useTaskSheet } from '@/lib/atoms';
import { useMutate, useRead } from '@/lib/hooks';
import { requestErrorMessage } from '@/lib/request-error';
import { hasCapabilities, hasCapability } from '@/lib/resource-capabilities';
import { firstDeployHint } from '@/lib/workload-apply';
import { stackRedeployHint } from './actions';
import { dirtyHostStack } from './host-state';
import { isFirstStackDeploy, isProcessing } from '../actions';

function DraftGuard() {
  const blocker = useBlocker(true);
  if (blocker.state !== 'blocked') return null;
  return (
    <Dialog
      open
      onOpenChange={(open) => {
        if (!open) blocker.reset();
      }}>
      <DialogContent>
        <DialogHeader>
          <DialogTitle>Leave the file editor?</DialogTitle>
          <DialogDescription>Unsaved file changes will be lost.</DialogDescription>
        </DialogHeader>
        <DialogFooter>
          <Button type="button" variant="outline" onClick={blocker.reset}>
            Keep editing
          </Button>
          <Button type="button" variant="destructive" onClick={blocker.proceed}>
            Discard
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}

function hostApplyHint(stack: StackView, dirty: boolean) {
  if (
    dirty ||
    isProcessing(stack) ||
    stack.status === StackReleaseStatus.Applying ||
    !hasCapabilities(stack, ['canRead', 'canApply']) ||
    (stack.spec?.$type === 'Host' && stack.spec.sourceProblem)
  )
    return;
  return isFirstStackDeploy(stack) ? firstDeployHint(stack) : stackRedeployHint(stack);
}

export function HostStatus({ stack }: { stack: StackView }) {
  const dirty = useAtomValue(dirtyHostStack) === stack.id;
  const spec = stack.spec;
  if (spec?.$type !== 'Host') return null;
  const changed = spec.changedFiles ?? [];
  const hint = hostApplyHint(stack, dirty);
  return (
    <>
      {dirty && <DraftGuard />}
      {spec.sourceProblem ? (
        <AlertMessage type="warning" defaultExpanded title="Host files need attention">
          {spec.sourceProblem}
        </AlertMessage>
      ) : (
        changed.length > 0 && (
          <AlertMessage type="warning" defaultExpanded title="Pending host changes">
            <code className="break-all">{changed.join(', ')}</code> {changed.length === 1 ? 'differs' : 'differ'} from{' '}
            {spec.applied ? 'the last deployment' : 'the initial files'}.{hint && ' ' + hint}
          </AlertMessage>
        )
      )}
    </>
  );
}

// Use the normal confirmation and Apply task. Capture the revision while the
// confirmation is open so a later SSH edit can never join the deployment.
export function HostAction({ stack, action }: { stack: StackView; action: 'Read' | 'Members' }) {
  const { id: stackId, rowVersion, platformId } = stack;
  const { savePrivate } = useMutate('hostStackFiles', {
    meta: { suppressErrorToast: true },
  });
  const reconcile = useStackReconciliation();
  const { open: openSheet } = useTaskSheet('Stack');
  const [open, setOpen] = useState(false);
  const [preview, setPreview] = useState(false);
  const { data: profile } = useRead('getCurrentProfile', undefined, { enabled: false });
  const admin = profile?.data?.authorization?.isAdministrator === true;
  const [review, setReview] = useState<HostFilesView>();
  const [error, setError] = useState('');
  const dirty = useAtomValue(dirtyHostStack) === stackId;
  const deploy = action === 'Read';
  const project = stack.spec?.projectName;
  const permitted = deploy
    ? hasCapabilities(stack, ['canRead', 'canApply'])
    : admin && hasCapability(stack, 'canWrite');
  const load = useEffectEvent((signal: AbortSignal) => {
    if (!platformId || !permitted || !open) return;
    return savePrivate({
      platformId,
      data: {
        action: preview ? 'Preview' : action,
        stackId,
        rowVersion,
        ...(preview && stack.spec?.$type === 'Host' && { host: stack.spec.host, project }),
      },
      params: { signal },
    })
      .then(({ data }) => {
        if (!signal.aborted) setReview(data);
      })
      .catch((e) => {
        if (!signal.aborted) setError(requestErrorMessage(e));
      });
  });
  useLayoutEffect(() => {
    const controller = new AbortController();
    void load(controller.signal);
    return () => controller.abort();
  }, [open, stackId, rowVersion, action, platformId, permitted, preview]);

  function changeOpen(next: boolean) {
    setOpen(next);
    if (!next) {
      setPreview(false);
      setError('');
      setReview(undefined);
    }
  }
  // Losing permission must discard the confirmation, even if a later
  // refresh restores the same capabilities without changing rowVersion.
  if (open && (!permitted || (preview && !admin))) changeOpen(false);
  if (!platformId || !permitted) return null;
  const first = isFirstStackDeploy(stack);
  const title = deploy ? (first ? 'Deploy' : 'Redeploy') : 'Review changes';
  const reason = dirty
    ? 'Save or reset your file edits first.'
    : isProcessing(stack) || stack.status === StackReleaseStatus.Applying
      ? 'Wait for the current operation to finish.'
      : undefined;
  function description() {
    if (error || review?.problem) return error || review?.problem;
    if (!review) return 'Checking the Docker host…';
    if (!deploy)
      return (
        'Associate the verified Compose containers with this Stack without deploying. ' + review.containers.join(', ')
      );
    if (preview) return 'Review inputs · ' + review.files.map((f) => f.path).join(', ');
    if (review.changedFiles.length) return 'Changed files · ' + review.changedFiles.join(', ');
  }
  return (
    <ActionWithDialog
      title={title}
      pendingHint={deploy ? hostApplyHint(stack, dirty) : undefined}
      icon={deploy ? <Rocket /> : <ListChecks />}
      iconPosition="left"
      name={stack.name}
      variant={deploy ? 'default' : 'outline'}
      open={open}
      onOpenChange={changeOpen}
      additional={
        admin && !preview && review?.problem === 'New input requires administrator review.' ? (
          <Button
            type="button"
            variant="outline"
            onClick={() => {
              setReview(undefined);
              setPreview(true);
            }}>
            Review new inputs
          </Button>
        ) : undefined
      }
      disabled={!!reason || (open && (!review?.revision || !!review.problem))}
      disabledReason={reason}
      description={description()}
      onClick={async () => {
        if (deploy) {
          if (!review?.revision) return;
          openSheet({
            kind: 'stack',
            payload: { id: stackId, name: stack.name, recreate: !first, hostRevision: review.revision },
          });
          return;
        }
        await savePrivate({ platformId, data: { action, stackId, rowVersion, revision: review?.revision } });
        toast.success('Stack containers updated');
        reconcile([stackId]);
      }}
    />
  );
}
