import { editAction, removeEachAction, singleSelection } from '@/components/custom/resource-actions';
import { useReconcileBackupRepository } from './cache';
import { BackupRepositoryView } from '@/api/generated/api.types';
import { createActionsBuilder } from '@/components/custom/actions-builder';
import { CheckCircle2, DatabaseZap, Eye, RefreshCw, Scissors } from 'lucide-react';
import { useRepositoryOperations, type RepositoryOperation } from './operations';

const useRepositoryOperation = (
  resources: BackupRepositoryView | BackupRepositoryView[],
  operation: RepositoryOperation,
) => {
  const { selected, multiSelect } = singleSelection(resources);
  const { canRun, run, pending } = useRepositoryOperations(selected);
  return {
    canExecute: canRun(operation, multiSelect),
    isPending: pending === operation,
    run: () => run(operation, multiSelect),
  };
};

const { dropdown, group, info } = createActionsBuilder<BackupRepositoryView>()
  .addAction({ ...editAction((id) => `/backup-repositories/edit/${id}`), icon: Eye, requiredCapabilities: ['canRead'] })
  .addAction({
    key: 'validate',
    type: 'command',
    icon: CheckCircle2,
    requiredCapabilities: ['canExecute'],
    useHandler: ({ resources }) => useRepositoryOperation(resources, 'validate'),
  })
  .addAction({
    key: 'initialize',
    type: 'command',
    icon: DatabaseZap,
    requiredCapabilities: ['canExecute'],
    useHandler: ({ resources }) => useRepositoryOperation(resources, 'initialize'),
  })
  .addAction({
    key: 'check',
    type: 'command',
    icon: RefreshCw,
    requiredCapabilities: ['canExecute'],
    useHandler: ({ resources }) => useRepositoryOperation(resources, 'check'),
  })
  .addAction({
    key: 'prune',
    type: 'command',
    icon: Scissors,
    requiredCapabilities: ['canExecute'],
    useHandler: ({ resources }) => useRepositoryOperation(resources, 'prune'),
  })
  .addAction(
    removeEachAction({
      separatorBefore: true,
      type: 'BackupRepository',
      listPath: '/backup-repositories',
      mutateKey: 'archiveBackupRepository',
      variables: (item) => ({ id: item.id }),
      useOnRemoved: useReconcileBackupRepository,
      message: (count, total) => `${count} of ${total} ${total === 1 ? 'repository' : 'repositories'} archived`,
    }),
  )
  .build();

export const BackupRepositoryDropdownActions = dropdown;
export const BackupRepositoryGroupActions = group;
export const BackupRepositoryInfoActions = info;
