import type { SwarmConfigView, SwarmSecretView } from '@/api/generated/api.types';
import { createActionsBuilder } from '@/components/custom/actions-builder';
import { deleteAction, selectedIds } from '@/components/custom/resource-actions';
import { usePlatformContext } from '@/lib/context/app-context';
import type { ButtonActionComponent, DropdownActionComponent } from '@/pages/types';
import { SwarmResourceEditDropdownAction, SwarmResourceEditInfoAction } from './resource-edit-dialog';

type DataResource = SwarmConfigView | SwarmSecretView;

export const canDelete = (item: DataResource) => !item.inUse && !item.isStale;

export function configSecretActions<T extends DataResource>(type: 'Config' | 'Secret') {
  const actions = createActionsBuilder<T>()
    .addAction({
      ...deleteAction(type),
      mutateKey: type === 'Config' ? 'deleteSwarmConfigs' : 'deleteSwarmSecrets',
      canExecute: (resources) => (Array.isArray(resources) ? resources.every(canDelete) : canDelete(resources)),
      requiredCapabilities: ['canWrite'],
      separatorBefore: true,
      useVariables: (resources) => {
        const { currentPlatform } = usePlatformContext();
        return { platformId: currentPlatform?.id ?? '', data: { ids: selectedIds(resources) } };
      },
    })
    .build();
  const edit: DropdownActionComponent<T> = SwarmResourceEditDropdownAction;
  const EditInfo: ButtonActionComponent<T> = ({ resource }) => (
    <SwarmResourceEditInfoAction resource={resource} kind={type === 'Config' ? 'config' : 'secret'} />
  );
  return { dropdown: { edit, ...actions.dropdown }, group: actions.group, info: { edit: EditInfo, ...actions.info } };
}
