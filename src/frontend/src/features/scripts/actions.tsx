import { duplicateAction, editAction, removeEachAction, singleSelection } from '@/components/custom/resource-actions';
import { useReconcileScript } from './cache';
import { ScriptSummaryView, ResourceControlState } from '@/api/generated/api.types';
import { createActionsBuilder } from '@/components/custom/actions-builder';
import { useTaskSheet } from '@/lib/atoms';
import { useRead } from '@/lib/hooks';
import { Play } from 'lucide-react';

const useScriptRunTaskSheet = () => useTaskSheet('Script');

const { dropdown, group, info } = createActionsBuilder<ScriptSummaryView>()
  .addAction({ ...editAction((id) => `/scripts/edit/${id}`), requiredCapabilities: ['canWrite'] })
  .addAction(
    duplicateAction({
      path: '/scripts/add',
      useCanCreate: () => useRead('listScripts').data?.data.capabilities.canWrite === true,
    }),
  )
  .addAction({
    key: 'run',
    type: 'command',
    emphasized: true,
    icon: Play,
    requiredCapabilities: ['canExecute'],
    useHandler: ({ resources }) => {
      const { selected, multiSelect } = singleSelection(resources);
      const { open: openSheet } = useScriptRunTaskSheet();
      const blocked = selected?.controlState === ResourceControlState.Processing;

      return {
        canExecute: !!selected && !multiSelect && selected.enabled && !blocked,
        run: () => {
          if (!selected || multiSelect) return;
          openSheet({
            kind: 'scriptRun',
            payload: {
              id: selected.id,
              name: selected.name,
              mode: 'run',
              argsJson: null,
              timeoutSeconds: null,
            },
          });
        },
      };
    },
  })
  .addAction(
    removeEachAction({
      type: 'Script',
      listPath: '/scripts',
      mutateKey: 'deleteScript',
      variables: (item) => ({ id: item.id }),
      useOnRemoved: useReconcileScript,
      message: (count, total) => `${count} of ${total} ${total === 1 ? 'script' : 'scripts'} deleted`,
    }),
  )
  .build();

export const ScriptDropdownActions = dropdown;
export const ScriptGroupActions = group;
export const ScriptInfoActions = info;
