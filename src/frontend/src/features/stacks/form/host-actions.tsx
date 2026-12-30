import { useState, useLayoutEffect, useEffectEvent } from 'react';
import { toast } from 'sonner';
import { useAtomValue } from 'jotai';
import { useBlocker } from 'react-router';
import { FileDiff, ListChecks, Rocket } from 'lucide-react';
import { PlatformStatus, StackReleaseStatus, type StackView, type HostFilesView } from '@/api/generated/api.types';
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
import { WorkloadFileTabs } from '@/components/custom/workload-file-editor';
import { useStackReconciliation } from '@/hooks/useWorkloadReconciliation';
import { useTaskSheet } from '@/lib/atoms';
import { useFormDraftKey } from '@/lib/form-drafts';
import { useMutate, useRead } from '@/lib/hooks';
import { requestErrorMessage } from '@/lib/request-error';
import { hasCapabilities, hasCapability } from '@/lib/resource-capabilities';
import { stackRedeployHint } from './actions';
import { dirtyHostStack } from './host-state';
import { HostFileDiff } from './host-editor';
import type { StackSnapshot } from './hooks/useStackGroup';
import { firstStackDeployHint, isFirstStackDeploy, isProcessing } from '../actions';
import { hasStackUpdateAvailable } from '../update-status';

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

const newInputProblem = 'New input requires administrator review.';

function HostChangesAction({ stack, paths }: { stack: StackView; paths: string[] }) {
  const [selected, setSelected] = useState<string>();
  const { id, platformId, spec } = stack;
  const scope = useFormDraftKey(id);
  const { data, dataUpdatedAt } = useRead<'getStack', StackSnapshot>('getStack', { stackId: id }, { enabled: false });
  if (!platformId || spec?.$type !== 'Host') return null;
  const path = selected && paths.includes(selected) ? selected : paths[0];
  return (
    <>
      <Button
        type="button"
        variant="link"
        size="sm"
        className="h-6 gap-1 has-[>svg]:px-0"
        onClick={() => setSelected(paths[0])}>
        <FileDiff className="size-3.5" />
        View changes
      </Button>
      <Dialog open={!!selected} onOpenChange={(open) => !open && setSelected(undefined)}>
        <DialogContent scrollBody className="max-h-[90dvh] sm:max-w-[1200px]">
          <DialogHeader>
            <DialogTitle icon={FileDiff}>Pending host changes</DialogTitle>
            <DialogDescription>{stack.name} · Original files may contain credentials.</DialogDescription>
          </DialogHeader>
          {selected && (
            <div className="flex min-h-0 min-w-0 flex-col">
              <WorkloadFileTabs
                tabs={paths.map((name) => ({ name, icon: FileDiff, selected: name === path }))}
                onSelect={(index) => setSelected(paths[index])}
              />
              <div className="min-h-36 overflow-auto p-3 text-sm">
                <HostFileDiff
                  key={JSON.stringify([scope, id, platformId, path, data?.hostFilesUpdatedAt ?? dataUpdatedAt])}
                  stackId={id}
                  platformId={platformId}
                  path={path}
                  applied={!!spec.applied}
                />
              </div>
            </div>
          )}
        </DialogContent>
      </Dialog>
    </>
  );
}

function hostApplyHint(stack: StackView, dirty: boolean) {
  if (
    dirty ||
    stack.needsSopsCredential ||
    isProcessing(stack) ||
    stack.status === StackReleaseStatus.Applying ||
    !hasCapabilities(stack, ['canRead', 'canApply']) ||
    (stack.spec?.$type === 'Host' && (stack.spec.sourceProblem || stack.spec.needsContainerReview))
  )
    return;
  return isFirstStackDeploy(stack) ? firstStackDeployHint(stack) : stackRedeployHint(stack);
}

export function HostStatus({ stack }: { stack: StackView }) {
  const dirty = useAtomValue(dirtyHostStack) === stack.id;
  const spec = stack.spec;
  if (spec?.$type !== 'Host') return null;
  const changed = spec.changedFiles ?? [];
  const hint = hostApplyHint(stack, dirty);
  const reviewInputs = spec.sourceProblem === newInputProblem;
  const showReview =
    spec.needsContainerReview &&
    (!spec.sourceProblem || reviewInputs) &&
    stack.platformStatus !== PlatformStatus.Offline &&
    !isProcessing(stack);
  return (
    <>
      {dirty && <DraftGuard />}
      {showReview && (
        <AlertMessage
          type="warning"
          defaultExpanded
          title="Compose containers changed"
          action={<HostAction key={stack.id + stack.rowVersion} stack={stack} action="Members" />}>
          {reviewInputs
            ? 'An administrator must review the new file references and containers before deployment.'
            : 'Citadel found containers it couldn’t verify for this project. An administrator must review them before deployment.'}
        </AlertMessage>
      )}
      {spec.sourceProblem && !showReview ? (
        <AlertMessage
          type={reviewInputs ? 'warning' : 'error'}
          defaultExpanded
          title={reviewInputs ? 'Host files need review' : 'Host file error'}>
          {spec.sourceProblem}
        </AlertMessage>
      ) : (
        changed.length > 0 && (
          <AlertMessage type="warning" defaultExpanded title="Pending host changes">
            <div className="flex flex-wrap items-center gap-x-3 gap-y-1">
              <span>
                <code className="break-all">{changed.join(', ')}</code> {changed.length === 1 ? 'differs' : 'differ'}{' '}
                from {spec.applied ? 'the last deployment' : 'the initial files'}.{hint && ' ' + hint}
              </span>
              {stack.capabilities?.canRevealPrivateEnvFiles &&
                hasCapabilities(stack, ['canWrite', 'canViewResourceBindings']) && (
                  <HostChangesAction stack={stack} paths={changed} />
                )}
            </div>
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
  const requestAction = preview ? (deploy ? 'Preview' : 'PreviewMembers') : action;
  const permitted = deploy
    ? hasCapabilities(stack, ['canRead', 'canApply'])
    : admin && hasCapability(stack, 'canWrite');
  const load = useEffectEvent((signal: AbortSignal) => {
    if (!platformId || !permitted || !open) return;
    return savePrivate({
      platformId,
      data: {
        action: requestAction,
        stackId,
        rowVersion,
        ...(deploy && preview && stack.spec?.$type === 'Host' && { host: stack.spec.host, project }),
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
  if (!platformId || (!deploy && !permitted)) return null;
  const first = isFirstStackDeploy(stack);
  const title = deploy ? (first ? 'Deploy' : 'Redeploy') : 'Review containers';
  const reason = !permitted
    ? 'Requires Stack Execute and Apply.'
    : deploy && stack.needsSopsCredential
      ? 'Connect a SOPS credential in Bindings first.'
      : dirty
        ? 'Save or reset your file edits first.'
        : isProcessing(stack) || stack.status === StackReleaseStatus.Applying
          ? 'Wait for the current operation to finish.'
          : deploy && stack.spec?.$type === 'Host' && stack.spec.needsContainerReview
            ? 'Review the Compose containers before deploying.'
            : undefined;
  const pendingHint = deploy ? hostApplyHint(stack, dirty) : undefined;
  const emphasized = pendingHint || (deploy && (!first || stack.imported) && !reason && hasStackUpdateAvailable(stack));
  function description() {
    if (error || review?.problem) return error || review?.problem;
    if (!review) return 'Checking the Docker host…';
    if (!deploy)
      return (
        <>
          Confirm that these containers belong to this Stack. No containers will be restarted or recreated.
          <span className="mt-2 block font-mono break-all">{review.containers.join(', ')}</span>
          {preview && (
            <span className="mt-2 block break-all">
              Referenced files · {review.files.map((file) => file.path).join(', ')}
            </span>
          )}
        </>
      );
    if (preview) return 'Review inputs · ' + review.files.map((f) => f.path).join(', ');
    if (review.changedFiles.length) return 'Changed files · ' + review.changedFiles.join(', ');
  }
  return (
    <ActionWithDialog
      title={title}
      pendingHint={pendingHint}
      icon={deploy ? <Rocket /> : <ListChecks />}
      iconPosition="left"
      name={stack.name}
      variant={emphasized ? 'default' : 'outline'}
      open={open}
      onOpenChange={changeOpen}
      additional={
        admin && !preview && review?.problem === newInputProblem ? (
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
        if (!review?.revision || review.problem) return;
        if (deploy) {
          openSheet({
            kind: 'stack',
            payload: {
              id: stackId,
              name: stack.name,
              platformName: stack.platformName,
              recreate: !first,
              hostRevision: review.revision,
            },
          });
          return;
        }
        await savePrivate({
          platformId,
          data: { action: requestAction, stackId, rowVersion, revision: review.revision },
        });
        toast.success('Stack containers updated');
        reconcile([stackId]);
      }}
    />
  );
}
