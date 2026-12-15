import { PlatformType, VolumeView } from '@/api/generated/api.types';
import { useAppContext } from '@/lib/context/app-context';
import { SearchCode, Trash } from 'lucide-react';
import { useNavigate, useParams } from 'react-router';
import { actionTargetName } from '@/lib/action-feedback';
import { useActionMutation } from '@/lib/hooks';
import { createActionsBuilder } from '@/components/custom/actions-builder';
import { VolumeBrowseDropdownAction, VolumeBrowseGroupAction } from './volume-browser-sheet';
import { volumeUsage } from './volume-usage';

function deletionUnavailableReason(selected: VolumeView[], type?: PlatformType) {
  if (type !== PlatformType.Docker || selected.some((volume) => volume.dockerNodeId))
    return 'Volume deletion is only available on Docker Standalone.';
  if (!selected.length || selected.some((volume) => volume.isStale || volume.contentAccessAllowed == null))
    return 'Refresh the volume inventory before deleting.';
  if (selected.some((volume) => volume.isSystem)) return 'Citadel system volumes cannot be deleted.';
  if (selected.some((volume) => volumeUsage(volume) === 'unknown'))
    return 'Volume usage is unknown. Inspect the volume to verify its attachments.';
  if (selected.some((volume) => volumeUsage(volume) === true))
    return 'A volume is in use. Stopped containers can still reference it.';
}

const volumeActions = createActionsBuilder<VolumeView>()
  .addAction({
    key: 'inspect',
    type: 'command',
    icon: SearchCode,
    requiredCapabilities: ['canInspect'],
    useHandler: ({ resources }) => {
      const navigate = useNavigate();
      const { currentPlatform } = useAppContext();
      const selected = Array.isArray(resources) ? resources[0] : resources;
      let canExecute = !!selected;
      if (Array.isArray(resources)) {
        canExecute &&= resources.length === 1;
      }
      return {
        canExecute,
        isPending: false,
        run: () => {
          if (!canExecute || !selected) return;
          const nodeQuery = selected.dockerNodeId ? `?dockerNodeId=${encodeURIComponent(selected.dockerNodeId)}` : '';
          navigate(`/platforms/${currentPlatform?.id}/volumes/${selected.id}/${nodeQuery}`);
        },
      };
    },
  })
  .addAction({
    key: 'delete',
    type: 'command',
    icon: Trash,
    separatorBefore: true,
    confirm: true,
    destructive: true,
    resourceType: 'Volume',
    useHandler: ({ resources, title }) => {
      const { currentPlatform } = useAppContext();
      const { resourceId } = useParams();
      const navigate = useNavigate();
      const selected = Array.isArray(resources) ? resources : [resources];
      const disabledReason = deletionUnavailableReason(selected, currentPlatform?.type);
      const deletion = useActionMutation('deleteVolumes', {
        title,
        resources,
        successMessage: `${title} requested for ${actionTargetName(resources)}`,
      });
      return {
        canExecute: !!currentPlatform && !disabledReason,
        disabledReason,
        isPending: deletion.isPending,
        run: async () => {
          if (!currentPlatform || disabledReason) return;
          await deletion.mutateAsync({
            data: { platformId: currentPlatform.id, names: selected.map((volume) => volume.id), force: true },
          });
          if (resourceId) navigate(`/platforms/${currentPlatform.id}/volumes`);
        },
      };
    },
  })
  .build();

export const VolumeDeleteInfoAction = volumeActions.info.delete;

export const VolumeDropdownActions = {
  browse: VolumeBrowseDropdownAction,
  ...volumeActions.dropdown,
};

export const VolumeGroupActions: typeof volumeActions.group = {
  browse: VolumeBrowseGroupAction,
  ...volumeActions.group,
};
