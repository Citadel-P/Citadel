import { filterByNameAndId } from '@/lib/resource-search';
import { useMemo } from 'react';
import { sortByName } from '@/lib/utils';
import { CitadelIcons } from '@/lib/icons';
import { VolumesTable } from './table';
import { RegularResourceComponents, RequiredFormComponents, ResourceDataHookResult } from '@/pages/types';
import { resourceGroupActions } from '@/components/custom/action-bar';
import { VolumeDropdownActions, VolumeGroupActions } from './actions';
import { useVolumesGroup } from './hooks/useVolumesGroup';
import VolumeForm from './form';
import { BackupStatusFilter, useBackupStatusFilter } from '@/features/backup-policies/table-coverage';

const EMPTY_VOLUMES: never[] = [];

export const VolumeComponents: RegularResourceComponents = {
  Icon: CitadelIcons.Volume,
  Content: VolumesTable,
  header: {
    subtitle: 'Persistent data stored on this platform and its backup coverage.',
    activeFilterParams: ['backupStatus'],
    Extra: BackupStatusFilter,
  },
  DropdownActions: VolumeDropdownActions,
  GroupActions: resourceGroupActions('Volume', VolumeGroupActions),

  useData: function (platformId: string): ResourceDataHookResult<any> {
    const { volumes, capabilities, isLoading, error, refetch, isFetching } = useVolumesGroup(platformId);
    const sorted = useMemo(() => sortByName(volumes?.volumes ?? EMPTY_VOLUMES), [volumes?.volumes]);
    const items = useBackupStatusFilter(sorted);
    return { error, refetch, isFetching, items, isLoading, capabilities };
  },
  filterItems: filterByNameAndId,
};

export const VolumeFormComponents: RequiredFormComponents = {
  AddForm: {
    Content: () => <VolumeForm mode="add" />,
  },
  EditForm: undefined,
};
