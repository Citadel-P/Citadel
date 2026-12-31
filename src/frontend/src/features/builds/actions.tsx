import { duplicateAction, editAction, removeEachAction, singleSelection } from '@/components/custom/resource-actions';
import { useReconcileBuildProject, useReconcileBuildRun } from './cache';
import { AuthorizedProject, QueueBuildTrigger } from '@/api/generated/api.types';
import { createActionsBuilder } from '@/components/custom/actions-builder';
import { useActionMutation, useRead } from '@/lib/hooks';
import { Play } from 'lucide-react';
import { Operations } from '@/lib/operations';
import { useContext, useRef } from 'react';
import { useNavigate } from 'react-router';
import { toast } from 'sonner';
import { isBuildProjectActive } from './build-run-state';

const { dropdown, group, info } = createActionsBuilder<AuthorizedProject>()
  .addAction({ ...editAction((id) => `/builds/edit/${id}`), requiredCapabilities: ['canRead'] })
  .addAction(
    duplicateAction({
      path: '/builds/add',
      useCanCreate: () => useRead('listBuildProjects').data?.data.capabilities.canWrite === true,
    }),
  )
  .addAction({
    key: 'build',
    type: 'command',
    emphasized: true,
    icon: Play,
    requiredCapabilities: ['canExecute'],
    useHandler: ({ resources, title }) => {
      const { selected, multiSelect } = singleSelection(resources);
      const operations = useContext(Operations);
      const reconcile = useReconcileBuildRun();
      const queueRun = useActionMutation(
        'queueBuildRun',
        { title, resources },
        {
          onSuccess: (run, { id }) => {
            operations?.track('build', run.data.id, id);
            return reconcile(id, run.data.id);
          },
        },
      );
      const navigate = useNavigate();
      const startPendingRef = useRef(false);
      const blocked = selected ? isBuildProjectActive(selected) : false;

      return {
        canExecute: !!selected && !multiSelect && selected.enabled && !blocked,
        isPending: queueRun.isPending,
        run: async () => {
          if (!selected || multiSelect) return;
          if (startPendingRef.current) return;

          try {
            startPendingRef.current = true;
            const queuedRun = await queueRun.mutateAsync({
              id: selected.id,
              data: { trigger: QueueBuildTrigger.Manual },
            } as any);
            if (!operations) navigate(`/builds/edit/${selected.id}?runId=${queuedRun.data.id}#runs`);
            toast.success(`Build run queued for "${selected.name}"`);
          } finally {
            startPendingRef.current = false;
          }
        },
      };
    },
  })
  .addAction(
    removeEachAction({
      type: 'Build',
      listPath: '/builds',
      mutateKey: 'archiveBuildProject',
      variables: (item) => ({ id: item.id }),
      useOnRemoved: useReconcileBuildProject,
      message: (count, total) => `${count} of ${total} ${total === 1 ? 'build' : 'builds'} archived`,
    }),
  )
  .build();

export const BuildDropdownActions = dropdown;
export const BuildGroupActions = group;
export const BuildInfoActions = info;
