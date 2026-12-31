import type { ComponentProps, ComponentType } from 'react';
import { Activity, SlidersHorizontal } from 'lucide-react';
import { HistoryIcon } from '@/lib/icons';
import { ActivityResourceType } from '@/api/generated/api.types';
import { ActivitiesTab, HistoryTabs } from '@/features/activities';
import { ResourceHeaderTagsEditor } from '@/features/tags/components';
import { hasCapability } from '@/lib/resource-capabilities';
import type { ButtonActionComponent, ResourceTabElement } from '@/pages/types';
import { GenericActionBarButtons } from './action-bar';

type EditProps<T> = {
  mode: 'edit';
  resource: T;
  disabled: boolean;
  metadataChanged?: boolean;
};

export function configTab<T>(Form: ComponentType<EditProps<T>>): ResourceTabElement<T> {
  return {
    label: 'Config',
    Icon: SlidersHorizontal,
    Content: ({ resource, metadataChanged }) => (
      <Form
        mode="edit"
        resource={resource}
        disabled={!hasCapability(resource, 'canWrite')}
        metadataChanged={metadataChanged}
      />
    ),
  };
}

export function historyTab(
  resourceType: 'Stack' | 'Deployment' | 'SwarmService' | 'Platform' | 'Script',
): ResourceTabElement<{ id: string }> {
  return {
    label: 'History',
    Icon: HistoryIcon,
    alternateHashes: resourceType === 'Platform' ? ['activity'] : ['activities'],
    Content: ({ resource }) => (
      <HistoryTabs scope={{ resourceType: ActivityResourceType[resourceType], resourceId: resource.id }} />
    ),
  };
}

export function activitiesTab(
  resourceType: ComponentProps<typeof ActivitiesTab>['resourceType'],
): ResourceTabElement<{ id: string }> {
  return {
    label: 'Activities',
    Icon: Activity,
    Content: ({ resource }) => <ActivitiesTab resourceId={resource.id} resourceType={resourceType} />,
  };
}

type TagProps = ComponentProps<typeof ResourceHeaderTagsEditor>;

export function resourceTags(resourceType: TagProps['resourceType']) {
  return function HeaderTags({ resource }: { resource: { id: string; tags?: TagProps['tags'] } }) {
    return (
      <ResourceHeaderTagsEditor
        resourceType={resourceType}
        resourceId={resource.id}
        tags={resource.tags}
        disabled={!hasCapability(resource, 'canWrite')}
      />
    );
  };
}

export function resourceActions<T>(actions: Record<string, ButtonActionComponent<T>>, omit: string[] = []) {
  const buttons = Object.entries(actions)
    .filter(([key]) => !omit.includes(key))
    .map(([, button]) => button);
  return function HeaderActions({ resource }: { resource: T }) {
    return <GenericActionBarButtons resource={resource} actions={buttons} />;
  };
}
