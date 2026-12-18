import { CitadelIcons } from '@/lib/icons';
import { StateIndicator } from '@/components/custom/state-indicator';
import type { ButtonActionComponent, RequiredSwarmInfoComponents } from '@/pages/types';
import type { SwarmConfigView, SwarmSecretView } from '@/api/generated/api.types';
import { resourceActions } from '@/components/custom/resource-form-parts';
import { Braces } from 'lucide-react';
import { StaleBadge, StaleWarning } from './shared';
import { ConfigSecretInspect } from './config-secret-table';

export function configSecretInfo<T extends (SwarmConfigView | SwarmSecretView) & { platformId: string }>(
  type: 'Config' | 'Secret',
  useData: RequiredSwarmInfoComponents<T>['useData'],
  actions: Record<string, ButtonActionComponent<NoInfer<T>>>,
): RequiredSwarmInfoComponents<T> {
  return {
    Header: {
      Icon: CitadelIcons[type],
      Indicator: ({ resource }) => <StateIndicator variant="badge" value={resource.inUse} />,
      NameSuffix: StaleBadge,
      ActionButtons: resourceActions(actions),
    },
    SubHeader: StaleWarning,
    Tabs: [{ label: 'Inspect', Icon: Braces, Content: ConfigSecretInspect }],
    useData,
  };
}
