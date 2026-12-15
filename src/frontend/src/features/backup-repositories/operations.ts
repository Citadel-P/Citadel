import { useActionMutation } from '@/lib/hooks';
import {
  BackupRepositoryValidationStatus,
  BackupRepositoryStatus,
  ResourceControlState,
  type BackupRepositoryView,
} from '@/api/generated/api.types';
import { useMutationState, useQueryClient } from '@tanstack/react-query';
import { useReconcileBackupRepository } from './cache';
import { toast } from 'sonner';
import { getRepositoryOperationContext } from './input';

const operationKeys = {
  validate: 'validateBackupRepository',
  initialize: 'initializeBackupRepository',
  check: 'checkBackupRepository',
  prune: 'pruneBackupRepository',
} as const;
export type RepositoryOperation = keyof typeof operationKeys;
const messages = {
  validate: 'Repository validated',
  initialize: 'Repository initialized',
  check: 'Repository checked',
  prune: 'Repository pruned',
};

export function canOperateRepository(
  repository: BackupRepositoryView | null | undefined,
  operation: RepositoryOperation,
  locked = false,
) {
  if (
    !repository ||
    locked ||
    repository.capabilities?.canExecute !== true ||
    repository.controlState === ResourceControlState.Processing
  )
    return false;
  const ready = repository.status === BackupRepositoryStatus.Ready;
  return operation === 'validate' || (operation === 'initialize' ? !ready : ready);
}

export function useRepositoryOperations(repository: BackupRepositoryView | null | undefined) {
  const client = useQueryClient();
  const reconcile = useReconcileBackupRepository();
  const key = ['backup-repository-maintenance', repository?.id];
  const pending = useMutationState({
    filters: { mutationKey: key, status: 'pending' },
    select: (mutation) => mutation.options.mutationKey?.[2] as RepositoryOperation,
  })[0];
  const options = (operation: RepositoryOperation) => ({
    mutationKey: [...key, operation],
    onSuccess: (_: unknown, { id }: { id: string }) => reconcile(id),
  });
  const validate = useActionMutation(
    operationKeys.validate,
    { title: 'Validate', resources: repository },
    options('validate'),
  );
  const initialize = useActionMutation(
    operationKeys.initialize,
    { title: 'Initialize', resources: repository },
    options('initialize'),
  );
  const check = useActionMutation(operationKeys.check, { title: 'Check', resources: repository }, options('check'));
  const prune = useActionMutation(operationKeys.prune, { title: 'Prune', resources: repository }, options('prune'));
  const canRun = (operation: RepositoryOperation, locked = false) =>
    canOperateRepository(repository, operation, locked || !!pending);
  const run = async (operation: RepositoryOperation, locked = false) => {
    if (!repository || !canRun(operation, locked) || client.isMutating({ mutationKey: key })) return;
    try {
      const request = {
        id: repository.id,
        data: getRepositoryOperationContext(repository),
      };
      if (operation === 'validate') {
        const response = await validate.mutateAsync(request);
        const status = response?.data?.status;
        if (status === BackupRepositoryValidationStatus.Ready) toast.success(messages.validate);
        else if (status === BackupRepositoryValidationStatus.Unavailable) {
          // The API uses the same error code for missing repositories and connection failures.
          const missingConfig = response.data.lastErrorMessage?.includes(
            'Fatal: repository does not exist: unable to open config file',
          );
          const destination = repository.spec.$type === 'S3Compatible' ? 'bucket and prefix' : 'repository path';
          toast.error(
            missingConfig
              ? `No Restic repository found. Check the ${destination}. Use Initialize only for a new, empty destination.`
              : 'Citadel couldn’t validate this repository. Check the endpoint, region and credentials.',
          );
        } else toast.warning('Citadel couldn’t confirm repository readiness.');
        return;
      }
      await { initialize, check, prune }[operation].mutateAsync(request);
      toast.success(messages[operation]);
    } catch {
      return;
    }
  };
  return { canRun, run, pending };
}
