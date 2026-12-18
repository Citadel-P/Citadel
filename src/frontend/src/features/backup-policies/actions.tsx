import { editAction, removeEachAction, singleSelection } from '@/components/custom/resource-actions';
import { useReconcileBackupPolicy } from './cache';
import { invalidatePolicyCoverage } from './coverage';
import { useQueryClient } from '@tanstack/react-query';
import { BackupPolicyView, BackupQueueTrigger, ResourceControlState } from '@/api/generated/api.types';
import { createActionsBuilder } from '@/components/custom/actions-builder';
import { useTaskSheet } from '@/lib/atoms';
import { Play } from 'lucide-react';

const { dropdown, group, info } = createActionsBuilder<BackupPolicyView>()
  .addAction({ ...editAction((id) => `/backup-policies/edit/${id}`), requiredCapabilities: ['canRead'] })
  .addAction({
    key: 'run',
    type: 'command',
    emphasized: true,
    icon: Play,
    requiredCapabilities: ['canExecute'],
    useHandler: ({ resources }) => {
      const { selected, multiSelect } = singleSelection(resources);
      const { open: openSheet } = useTaskSheet('BackupPolicy');
      const blocked = selected?.controlState === ResourceControlState.Processing;

      return {
        canExecute: !!selected && !multiSelect && selected.enabled && !blocked,
        run: () => {
          if (!selected || multiSelect) return;

          openSheet({
            kind: 'backupRun',
            payload: {
              id: selected.id,
              name: selected.name,
              trigger: BackupQueueTrigger.Manual,
            },
          });
        },
      };
    },
  })
  .addAction(
    removeEachAction({
      type: 'BackupPolicy',
      listPath: '/backup-policies',
      mutateKey: 'archiveBackupPolicy',
      variables: (item) => ({ id: item.id }),
      useOnRemoved: () => {
        const client = useQueryClient();
        const reconcile = useReconcileBackupPolicy();
        return () => Promise.all([reconcile(), invalidatePolicyCoverage(client)]);
      },
      message: (count, total) => `${count} of ${total} ${total === 1 ? 'policy' : 'policies'} archived`,
    }),
  )
  .build();

export const BackupPolicyDropdownActions = dropdown;
export const BackupPolicyGroupActions = group;
export const BackupPolicyInfoActions = info;
