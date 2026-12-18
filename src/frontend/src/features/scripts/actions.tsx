import { editAction, singleSelection } from '@/components/custom/resource-actions';
import { useReconcileScript } from './cache';
import { useRemoveResourceAction } from '@/components/custom/useSettledResourceAction';
import { ScriptSummaryView, ResourceControlState } from '@/api/generated/api.types';
import { createActionsBuilder } from '@/components/custom/actions-builder';
import { useTaskSheet } from '@/lib/atoms';
import { useRead } from '@/lib/hooks';
import { Copy, Play, Trash2 } from 'lucide-react';
import { useNavigate } from 'react-router';

const useScriptRunTaskSheet = () => useTaskSheet('Script');

const { dropdown, group, info } = createActionsBuilder<ScriptSummaryView>()
  .addAction({ ...editAction((id) => `/scripts/edit/${id}`), requiredCapabilities: ['canWrite'] })
  .addAction({
    key: 'duplicate',
    title: 'Duplicate',
    type: 'command',
    icon: Copy,
    requiredCapabilities: ['canRead'],
    useHandler: ({ resources }) => {
      const { selected, multiSelect } = singleSelection(resources);
      const navigate = useNavigate();
      const { data } = useRead('listScripts');
      const canCreate = data?.data.capabilities.canWrite === true;
      return {
        canExecute: !!selected && !multiSelect && canCreate,
        disabledReason: !canCreate ? 'Create permission is required to duplicate this resource.' : undefined,
        run: () => {
          if (selected && !multiSelect && canCreate) navigate(`/scripts/add?duplicateFrom=${selected.id}`);
        },
      };
    },
  })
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
  .addAction({
    key: 'delete',
    type: 'command',
    icon: Trash2,
    confirm: true,
    destructive: true,
    resourceType: 'Script',
    requiredCapabilities: ['canWrite'],
    useHandler: ({ resources, title }) => {
      const selected = Array.isArray(resources) ? resources : [resources];
      const reconcile = useReconcileScript();
      return useRemoveResourceAction(selected, {
        type: 'Script',
        listPath: '/scripts',
        title,
        mutateKey: 'deleteScript',
        variables: (item) => ({ id: item.id }),
        onRemoved: () => reconcile(),
        message: (count, total) => `${count} of ${total} ${total === 1 ? 'script' : 'scripts'} deleted`,
      });
    },
  })
  .build();

export const ScriptDropdownActions = dropdown;
export const ScriptGroupActions = group;
export const ScriptInfoActions = info;
